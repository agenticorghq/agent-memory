//! Hybrid retrieval for System-2 Curator context (`pipeline::distill` and `write::reconcile`).
//!
//! Replaces naive recency-only `MemoryQuery` scans with a 4-channel Reciprocal Rank Fusion (RRF)
//! candidate selector so the Curator still finds relevant older facts, playbooks, and
//! relationships once an agent bank grows past `MAX_EXISTING_CONTEXT`:
//! 1. **Semantic vector KNN** (`engine.codes.search_keys`, embedded off-transaction per storage §5 rule 4)
//! 2. **Entity-mention graph spotting** (`read::entities::spot_matches` -> `mentions_of`)
//! 3. **IDF-prioritized BM25 FTS + unindexed pending lexical** (language-agnostic via `term_docs`)
//! 4. **Bounded recency tail** (for anaphoric follow-ups like "revert that last change")
//!
//! Strictly excludes `Kind::Rule`, non-active records, `Trust::External` rows, and every memory
//! fenced by [`Privacy`].

use std::collections::{HashMap, HashSet};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::{Status, Trust};
use crate::ports::{EmbedderState, ExistingMemoryView, Purpose};
use crate::read::entities::spot_matches;
use crate::read::privacy::Privacy;
use crate::read::said_by::SaidBy;
use crate::runtime::codes::{VectorQuery, CODE_CANDIDATES};
use crate::storage::*;
use crate::text::fts;

const RRF_K: f64 = 16.0;
const WEIGHT_VECTOR: f64 = 1.4;
const WEIGHT_ENTITY: f64 = 1.2;
const WEIGHT_LEXICAL: f64 = 1.0;
const MIN_VECTOR_COSINE: f32 = 0.25;
const MAX_ENTITY_SEEDS: usize = 8;
const MAX_FTS_TERMS: usize = 24;
const MAX_UNIQUE_TERMS: usize = 128;

/// Strips generic speaker prefixes (`[user]`, `[assistant]`, `[system]`) so transcript labels do
/// not consume FTS or entity-spotting slots, while preserving named speaker tags (e.g. `[Alice]`).
fn strip_generic_speaker_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let trimmed = line.trim_start();
        let rest = if let Some(after) = trimmed.strip_prefix('[') {
            if let Some(end) = after.find(']') {
                let tag = after[..end].trim();
                if tag.eq_ignore_ascii_case("user") || tag.eq_ignore_ascii_case("assistant") || tag.eq_ignore_ascii_case("system") {
                    after[end + 1..].trim_start()
                } else {
                    trimmed
                }
            } else {
                trimmed
            }
        } else {
            trimmed
        };
        if !rest.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(rest);
        }
    }
    out
}

/// Computes a best-effort query embedding **outside** any read or write transaction.
fn embed_query_off_txn(engine: &Engine, query_text: &str) -> Option<(crate::ports::EmbeddingSpaceSpec, Vec<f32>)> {
    let embedder = engine.embedder.as_ref().filter(|e| e.state() == EmbedderState::Ready)?;
    let trimmed = query_text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cap = engine.recall_config().query_embed_max_tokens;
    let cut = embedder.query_cut(trimmed, cap);
    let vec = embedder.embed(Purpose::Query, &[cut.text.as_str()]).ok()?.into_iter().next()?;
    Some((embedder.space().clone(), vec))
}

/// Extracts up to `MAX_UNIQUE_TERMS` unique stemmed tokens (`len >= 2`) from `text`.
fn extract_unique_terms(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for term in fts::terms(text) {
        if term.len() >= 2 && seen.insert(term.clone()) {
            out.push(term);
            if out.len() >= MAX_UNIQUE_TERMS {
                break;
            }
        }
    }
    out
}

/// Picks up to `MAX_FTS_TERMS` highest-IDF stems using `term_docs` (language-agnostic stopword
/// suppression across EN, ES, PT, and any other script).
fn select_idf_terms(txn: &dyn ReadTxn, unique: &[String]) -> Result<Vec<String>, StoreError> {
    if unique.is_empty() {
        return Ok(Vec::new());
    }
    let stats = txn.lexical_stats(LexIndex::Memories)?;
    let dfs = txn.term_docs(LexIndex::Memories, unique)?;
    let mut present: Vec<(&str, u64)> = unique
        .iter()
        .zip(dfs)
        .filter(|(_, df)| *df > 0)
        .map(|(t, df)| (t.as_str(), df))
        .collect();
    if present.is_empty() {
        return Ok(Vec::new());
    }
    // Drop ultra-common stopwords (> 50% of corpus when corpus >= 20 docs) if rarer terms exist.
    if stats.rows >= 20 {
        let filtered: Vec<(&str, u64)> = present
            .iter()
            .copied()
            .filter(|&(_, df)| df.saturating_mul(2) <= stats.rows)
            .collect();
        if !filtered.is_empty() {
            present = filtered;
        }
    }
    present.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.len().cmp(&a.0.len())).then_with(|| a.0.cmp(b.0)));
    Ok(present.into_iter().take(MAX_FTS_TERMS).map(|(t, _)| t.to_string()).collect())
}

/// Gathers up to `limit` relevant active existing memories for System-2 curation of `query_text`.
///
/// Embeds `query_text` off-transaction when an embedder is ready, then opens a single short
/// read-only snapshot, fuses semantic + entity + IDF-lexical + recency candidates, applies
/// strict rule/trust/privacy exclusions, and drops the snapshot before returning.
pub(crate) fn gather(
    engine: &Engine,
    agent: &AgentId,
    store: &dyn Store,
    now: Millis,
    query_text: &str,
    limit: usize,
) -> Result<Vec<ExistingMemoryView>, ApiError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let clean_query = strip_generic_speaker_tags(query_text);
    let query_vec = embed_query_off_txn(engine, if clean_query.is_empty() { query_text } else { &clean_query });

    let txn = store.read()?;
    let privacy = Privacy::load(txn.as_ref())?;
    let filter = MemoryFilter::current(now);
    let fetch_k = limit.saturating_mul(2).clamp(16, 64);
    let mut scores: HashMap<MemRid, f64> = HashMap::new();

    // Channel 1: Semantic vector KNN (deep=true so older warm/archival facts can be updated).
    if let Some((ref spec, ref vec)) = query_vec {
        let spaces = txn.spaces()?;
        if let Some(space) = spec.resolve_space_name(&spaces) {
            let vq = VectorQuery {
                space: &space,
                vector: vec,
                k: fetch_k,
                filter: &filter,
                deep: true,
                max_candidates: fetch_k.saturating_mul(CODE_CANDIDATES),
            };
            if let Some(hits) = engine.codes.search_keys(agent, txn.as_ref(), &vq)? {
                for (rank, hit) in hits.into_iter().enumerate() {
                    if hit.cosine >= MIN_VECTOR_COSINE {
                        let rrf = WEIGHT_VECTOR / (RRF_K + rank as f64 + 1.0) + 0.05 * f64::from(hit.cosine);
                        *scores.entry(hit.memory).or_insert(0.0) += rrf;
                    }
                }
            }
        }
    }

    // Channel 2: Entity-mention graph spotting.
    let mut spotted_nodes = HashSet::new();
    let per_entity = limit.clamp(4, 12) as u32;
    for matches in spot_matches(txn.as_ref(), &clean_query)? {
        let visible: Vec<Node> = matches.into_iter().filter(|n| !privacy.hides_node(n.rid)).collect();
        for node in visible.into_iter().take(2) {
            if spotted_nodes.len() >= MAX_ENTITY_SEEDS {
                break;
            }
            if spotted_nodes.insert(node.rid) {
                let page = txn.mentions_of(node.rid, MentionOrder::Recent, &filter, per_entity)?;
                for (rank, mention) in page.items.into_iter().enumerate() {
                    let rrf = WEIGHT_ENTITY / (RRF_K + rank as f64 + 1.0);
                    *scores.entry(mention.memory).or_insert(0.0) += rrf;
                }
            }
        }
        if spotted_nodes.len() >= MAX_ENTITY_SEEDS {
            break;
        }
    }

    // Channel 3: IDF-prioritized BM25 lexical search + pending unindexed memories.
    let unique_terms = extract_unique_terms(&clean_query);
    if !unique_terms.is_empty() {
        let fts_terms = select_idf_terms(txn.as_ref(), &unique_terms)?;
        if !fts_terms.is_empty() {
            let hits = txn.lexical(
                &filter,
                &LexQuery {
                    index: LexIndex::Memories,
                    terms: fts_terms,
                    shape: LexShape::Ranked,
                    exclude_rules: true,
                },
                fetch_k as u32,
            )?;
            for (rank, hit) in hits.into_iter().enumerate() {
                let rrf = WEIGHT_LEXICAL / (RRF_K + rank as f64 + 1.0);
                *scores.entry(hit.rid).or_insert(0.0) += rrf;
            }
        }
        let term_set: HashSet<&str> = unique_terms.iter().map(String::as_str).collect();
        let pending = txn.lexical_pending(&filter, true, 64)?;
        let mut pending_hits: Vec<(MemRid, usize)> = pending
            .into_iter()
            .filter_map(|hit| {
                let overlap = hit
                    .columns
                    .iter()
                    .flat_map(|col| fts::terms(col))
                    .filter(|t| term_set.contains(t.as_str()))
                    .collect::<HashSet<_>>()
                    .len();
                (overlap >= 1).then_some((hit.rid, overlap))
            })
            .collect();
        pending_hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
        for (rank, (rid, _)) in pending_hits.into_iter().take(fetch_k).enumerate() {
            let rrf = WEIGHT_LEXICAL / (RRF_K + rank as f64 + 1.0);
            *scores.entry(rid).or_insert(0.0) += rrf;
        }
    }

    // Channel 4: Bounded recency tail (newest active memories first).
    let recent_fetch = limit.saturating_mul(2).clamp(12, 64) as u32;
    let recent_rids = txn.recent(&filter, 0, recent_fetch)?;

    // Batch-load all candidate rows once and enforce rule/status/trust/privacy exclusions.
    let mut all_rids: Vec<MemRid> = scores.keys().copied().collect();
    let seen_scored: HashSet<MemRid> = all_rids.iter().copied().collect();
    for rid in &recent_rids {
        if !seen_scored.contains(rid) {
            all_rids.push(*rid);
        }
    }
    if all_rids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = txn.memories(&all_rids)?;
    let mut eligible: HashMap<MemRid, Memory> = rows
        .into_iter()
        .filter(|m| !m.is_rule() && m.status == Status::Active && m.trust != Trust::External)
        .map(|m| (m.rid, m))
        .collect();
    if eligible.is_empty() {
        return Ok(Vec::new());
    }
    if !privacy.is_empty() {
        let rids: Vec<MemRid> = eligible.keys().copied().collect();
        let hidden = privacy.hidden_memories(txn.as_ref(), &rids)?;
        eligible.retain(|rid, m| !hidden.contains(rid) && !privacy.hides_text(&m.text));
    }

    // Rank retrieval candidates by descending fused RRF score, tie-breaking newer memories first.
    let mut ranked: Vec<(MemRid, f64, Millis)> = scores
        .into_iter()
        .filter_map(|(rid, score)| eligible.get(&rid).map(|m| (rid, score, m.recorded_at)))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.2.cmp(&a.2)).then_with(|| b.0.cmp(&a.0)));

    let recent_eligible: Vec<MemRid> = recent_rids.into_iter().filter(|rid| eligible.contains_key(rid)).collect();

    // Reserve up to `recent_cap` slots for newest memories not already covered by top relevance,
    // while giving all `limit` slots to relevance if recent items already overlap.
    let recent_cap = (limit / 4).clamp(4, 8).min(limit);
    let primary_relevance_slots = limit.saturating_sub(recent_cap);

    let mut chosen: Vec<MemRid> = Vec::with_capacity(limit);
    let mut chosen_set: HashSet<MemRid> = HashSet::with_capacity(limit);

    for &(rid, _, _) in ranked.iter().take(primary_relevance_slots) {
        if chosen_set.insert(rid) {
            chosen.push(rid);
        }
    }
    let mut tail_added = 0usize;
    for &rid in &recent_eligible {
        if chosen.len() >= limit || tail_added >= recent_cap {
            break;
        }
        if chosen_set.insert(rid) {
            chosen.push(rid);
            tail_added += 1;
        }
    }
    for &(rid, _, _) in ranked.iter().skip(primary_relevance_slots) {
        if chosen.len() >= limit {
            break;
        }
        if chosen_set.insert(rid) {
            chosen.push(rid);
        }
    }
    for &rid in &recent_eligible {
        if chosen.len() >= limit {
            break;
        }
        if chosen_set.insert(rid) {
            chosen.push(rid);
        }
    }

    let said_by = SaidBy::load(txn.as_ref(), &chosen)?;
    let out = chosen
        .into_iter()
        .filter_map(|rid| eligible.remove(&rid))
        .map(|m| {
            let kind = m.kind();
            let text = said_by.voice(&m).into_owned(); // a transcript names its speakers too
            ExistingMemoryView {
                r#ref: m.r#ref,
                kind,
                text,
                valid_from_ms: m.valid_from,
            }
        })
        .collect();
    Ok(out)
}
