//! Lexical search of the memory backend (storage §9, §10.3): an in-process BM25 with the core's
//! port of FTS5's tokenizer and formula, over the same rows FTS5 indexes in the SQLite backend
//! (every non-retired memory's gist and `search_extra`, rules included; every detail), so both
//! backends find and rank alike. The index is built lazily per state version and dropped by any
//! change (`State::lex`).

use std::collections::HashMap;
use std::sync::Arc;

use agent_memory_core::model::enums::Status;
use agent_memory_core::storage::*;
use agent_memory_core::text::fts;

use crate::state::State;

/// One indexed row: its weighted term frequencies and its token count.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub rid: MemRid,
    pub freq: HashMap<String, f64>,
    pub len: u64,
}

/// One index: rows in rid order and document counts per term.
#[derive(Debug, Clone, Default)]
pub struct Index {
    pub rows: Vec<Row>,
    pub docs: HashMap<String, u64>,
    pub stats: LexStats,
}

/// Both indexes of a state version.
#[derive(Debug, Clone, Default)]
pub struct LexCache {
    pub memories: Index,
    pub details: Index,
}

fn build_index<'a>(rows: impl Iterator<Item = (MemRid, Vec<&'a str>)>, weights: &[f64]) -> Index {
    let mut ix = Index::default();
    for (rid, cols) in rows {
        let mut row = Row { rid, ..Default::default() };
        for (i, col) in cols.iter().enumerate() {
            let w = weights.get(i).copied().unwrap_or(1.0);
            for t in fts::tokenize(col) {
                row.len += 1;
                *row.freq.entry(t.text).or_default() += w;
            }
        }
        for term in row.freq.keys() {
            *ix.docs.entry(term.clone()).or_default() += 1;
        }
        ix.stats.rows += 1;
        ix.stats.tokens += row.len;
        ix.rows.push(row);
    }
    ix
}

fn cache(st: &State) -> Arc<LexCache> {
    st.lex
        .get_or_init(|| {
            let memories = build_index(
                st.memories
                    .values()
                    .filter(|m| m.status != Status::Retired)
                    .map(|m| (m.rid, vec![m.text.as_str(), m.search_extra.as_str()])),
                LexIndex::Memories.weights(),
            );
            let mut details: Vec<(&MemRid, &String)> = st.details.iter().collect();
            details.sort();
            let details = build_index(
                details.into_iter().map(|(r, d)| (*r, vec![d.as_str()])),
                LexIndex::Details.weights(),
            );
            Arc::new(LexCache { memories, details })
        })
        .clone()
}

fn index(c: &LexCache, which: LexIndex) -> &Index {
    match which {
        LexIndex::Memories => &c.memories,
        LexIndex::Details => &c.details,
    }
}

pub fn stats(st: &State, which: LexIndex) -> LexStats {
    index(&cache(st), which).stats
}

pub fn term_docs(st: &State, which: LexIndex, stems: &[String]) -> Vec<u64> {
    let c = cache(st);
    let ix = index(&c, which);
    stems.iter().map(|s| ix.docs.get(s).copied().unwrap_or(0)).collect()
}

/// The candidates of an OR-ed `MATCH` (see `ReadTxn::lexical`), as the SQLite backend takes them.
pub fn lexical(st: &State, f: &MemoryFilter, q: &LexQuery, limit: u32) -> Vec<LexHit> {
    let c = cache(st);
    let ix = index(&c, q.index);
    let mut stems: Vec<String> = q.terms.iter().map(|t| fts::stem(t)).collect();
    stems.dedup();
    let docs: Vec<u64> = stems.iter().map(|s| ix.docs.get(s).copied().unwrap_or(0)).collect();
    let avgdl = ix.stats.avgdl();
    let mut matched: Vec<(MemRid, f64)> = ix
        .rows
        .iter()
        .filter_map(|r| {
            let mut any = false;
            let mut score = 0.0;
            for (s, d) in stems.iter().zip(&docs) {
                if let Some(fr) = r.freq.get(s) {
                    any = true;
                    score += bm25_term(idf(ix.stats.rows, *d), *fr, r.len as f64, avgdl);
                }
            }
            any.then_some((r.rid, score))
        })
        .collect();
    let window = match q.shape {
        LexShape::Ranked => {
            matched.sort_by(|a, b| score_key(b.1).cmp(&score_key(a.1)).then(a.0.cmp(&b.0)));
            None
        }
        LexShape::Newest(n) => {
            matched.sort_by_key(|m| std::cmp::Reverse(m.0));
            matched.iter_mut().for_each(|m| m.1 = 0.0);
            Some(n as usize)
        }
    };
    let admit = |rid: MemRid| -> Option<Vec<String>> {
        let m = st.memories.get(&rid)?;
        if !f.admits(m) || (q.exclude_rules && m.is_rule()) {
            return None;
        }
        Some(match q.index {
            LexIndex::Memories => vec![m.text.clone(), m.search_extra.clone()],
            LexIndex::Details => vec![st.details.get(&rid).cloned().unwrap_or_default()],
        })
    };
    let mut out = Vec::new();
    for mult in [4usize, 16, 64] {
        let n = window.unwrap_or(mult * limit as usize);
        out = matched
            .iter()
            .take(n)
            .filter_map(|(rid, score)| {
                admit(*rid).map(|columns| LexHit {
                    rid: *rid,
                    score: *score,
                    columns,
                })
            })
            .collect();
        if window.is_some() || out.len() >= limit as usize || n >= matched.len() {
            break;
        }
    }
    out
}

/// An entity's mentions whose memories pass the filter, in the given order (H8, H9).
pub fn mentions_of(st: &State, node: NodeRid, order: MentionOrder, f: &MemoryFilter, limit: u32) -> Page<Mention> {
    // C6b: the node and the nodes merged into it, answering as the node.
    let group = st.group(node);
    let mut all: Vec<(&Mention, &Memory)> = st
        .mentions
        .values()
        .flatten()
        .filter(|x| group.contains(&x.node))
        .filter_map(|x| st.memories.get(&x.memory).filter(|m| f.admits(m)).map(|m| (x, m)))
        .collect();
    all.sort_by(|a, b| match order {
        MentionOrder::Recent => b.0.at.cmp(&a.0.at).then(b.0.memory.cmp(&a.0.memory)).then(a.0.role.cmp(&b.0.role)),
        MentionOrder::Salient => {
            b.1.appraisal
                .salience
                .total_cmp(&a.1.appraisal.salience)
                .then(b.0.at.cmp(&a.0.at))
                .then(b.0.memory.cmp(&a.0.memory))
                .then(a.0.role.cmp(&b.0.role))
        }
    });
    // A memory that mentioned two merged nodes counts once per role.
    let mut seen = std::collections::HashSet::new();
    all.retain(|(x, _)| seen.insert((x.memory, x.role)));
    let total = all.len() as u64;
    let items: Vec<Mention> = all
        .iter()
        .take(limit as usize)
        .map(|(x, _)| Mention { node, ..(*x).clone() })
        .collect();
    let next_offset = (items.len() < all.len()).then_some(items.len() as u32);
    Page { items, total, next_offset }
}

/// H11: memories recorded at or after `since`, newest first.
pub fn recent(st: &State, f: &MemoryFilter, since: Millis, limit: u32) -> Vec<MemRid> {
    let mut v: Vec<&Memory> = st.memories.values().filter(|m| m.recorded_at >= since && f.admits(m)).collect();
    v.sort_by(|a, b| b.recorded_at.cmp(&a.recorded_at).then(b.rid.cmp(&a.rid)));
    v.into_iter().take(limit as usize).map(|m| m.rid).collect()
}

/// H13: memories of salience at least `min`, most salient first, then newest.
pub fn salient(st: &State, f: &MemoryFilter, min: f32, limit: u32) -> Vec<MemRid> {
    let mut v: Vec<&Memory> = st
        .memories
        .values()
        .filter(|m| m.appraisal.salience >= min && f.admits(m))
        .collect();
    v.sort_by(|a, b| {
        b.appraisal
            .salience
            .total_cmp(&a.appraisal.salience)
            .then(b.recorded_at.cmp(&a.recorded_at))
            .then(b.rid.cmp(&a.rid))
    });
    v.into_iter().take(limit as usize).map(|m| m.rid).collect()
}
