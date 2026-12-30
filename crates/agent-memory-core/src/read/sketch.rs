//! Zero-LLM deterministic episode and session sketch (T-A965):
//!
//! Selects the most vector-distinctive passages from already-stored embedding vectors (always
//! keeping the opening ask and closing turn), falls back deterministically to normalized sparse
//! token vectors when stored dense vectors are not yet available, clamps the digest to a character
//! budget, and caches results per immutable episode/session version and privacy epoch.
#![forbid(unsafe_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, Weak};

use crate::model::memory::{EpisodeRid, MemRid};
use crate::model::thread::SessionInfo;
use crate::read::privacy::Privacy;
use crate::read::recall::episodes::preview_chars;
use crate::sanitize::for_render;
use crate::storage::*;
use crate::text::fts;

/// Default character budget for a sketch.
pub const DEFAULT_SKETCH_CHARS: usize = 1_200;
/// Minimum allowed character budget.
pub const MIN_SKETCH_CHARS: usize = 160;
/// Maximum allowed character budget.
pub const MAX_SKETCH_CHARS: usize = 8_000;
/// Maximum cached sketches across stores.
const MAX_CACHE_ENTRIES: usize = 256;
/// Maximum per-passage preview characters inside a sketch.
const PASSAGE_MAX_CHARS: usize = 220;

/// Clamps an optional user-provided character budget to valid bounds.
pub fn budget_chars(requested: Option<u32>) -> usize {
    requested
        .map(|n| (n as usize).clamp(MIN_SKETCH_CHARS, MAX_SKETCH_CHARS))
        .unwrap_or(DEFAULT_SKETCH_CHARS)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum SketchKeyKind {
    Episode(EpisodeRid),
    Session(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    agent: String,
    kind: SketchKeyKind,
    privacy_scope: (Option<u64>, bool),
    knowledge_revision: u64,
    fingerprint: (u64, u64, i64),
    budget: usize,
}

struct CacheEntry {
    store: Weak<dyn Store>,
    key: CacheKey,
    sketch: String,
}

/// Bounded in-memory cache for immutable episode/session sketches, keyed by privacy epoch so
/// `forget` / privacy updates invalidate immediately.
#[derive(Default)]
pub(crate) struct SketchCache(Mutex<VecDeque<CacheEntry>>);

impl SketchCache {
    pub(crate) fn forget(&self, agent: &str) {
        if let Ok(mut q) = self.0.lock() {
            q.retain(|e| e.key.agent != agent && e.store.strong_count() > 0);
        }
    }

    fn get(&self, store: &Weak<dyn Store>, key: &CacheKey) -> Option<String> {
        let q = self.0.lock().ok()?;
        q.iter().find(|e| e.store.ptr_eq(store) && e.key == *key).map(|e| e.sketch.clone())
    }

    fn put(&self, store: Weak<dyn Store>, key: CacheKey, sketch: String) {
        if let Ok(mut q) = self.0.lock() {
            q.retain(|e| e.store.strong_count() > 0 && !(e.store.ptr_eq(&store) && e.key == key));
            if q.len() >= MAX_CACHE_ENTRIES {
                q.pop_front();
            }
            q.push_back(CacheEntry { store, key, sketch });
        }
    }
}

/// One candidate passage for sketch selection.
#[derive(Debug, Clone)]
pub struct Passage {
    /// Coordinate shown in the sketch (e.g. `e-abc123 #0` or `m-abc123`).
    pub coord: String,
    /// Ordering key so selected passages render chronologically.
    pub order: (i64, u32),
    /// Role or kind label (`user`, `assistant`, `fact`, etc.).
    pub role: String,
    /// Raw passage text (already privacy-filtered).
    pub text: String,
    /// Optional already-stored dense embedding vector.
    pub dense: Option<Vec<f32>>,
}

/// Computes a deterministic, zero-LLM sketch for an episode, using the engine's cache.
#[allow(clippy::too_many_arguments)]
pub(crate) fn episode_sketch(
    cache: &SketchCache,
    agent: &str,
    store: &Arc<dyn Store>,
    txn: &dyn ReadTxn,
    ep: &Episode,
    messages: &[EpisodeMessage],
    privacy: &Privacy,
    budget: usize,
) -> Result<String, StoreError> {
    let weak = Arc::downgrade(store);
    let key = CacheKey {
        agent: agent.to_string(),
        kind: SketchKeyKind::Episode(ep.rid),
        privacy_scope: privacy.cache_key(),
        knowledge_revision: 0,
        fingerprint: (ep.bytes, messages.len() as u64, ep.recorded_at),
        budget,
    };
    if let Some(hit) = cache.get(&weak, &key) {
        return Ok(hit);
    }

    // Collect any already-stored vectors linked to this episode's messages via `m.memories` or
    // `memory_evidence` (zero LLM / zero embedder calls).
    let mut seq_mems: HashMap<u32, Vec<MemRid>> = HashMap::new();
    for m in messages {
        if !m.memories.is_empty() {
            seq_mems.entry(m.seq).or_default().extend_from_slice(&m.memories);
        }
    }
    for ev in txn.evidence_in(ep.rid)? {
        seq_mems.entry(ev.seq).or_default().push(ev.memory);
    }
    let all_mems: Vec<MemRid> = seq_mems.values().flat_map(|v| v.iter().copied()).collect();
    let mem_vecs = load_stored_vectors(txn, &all_mems)?;

    let passages: Vec<Passage> = messages
        .iter()
        .map(|m| {
            let dense = seq_mems
                .get(&m.seq)
                .and_then(|rids| average_vectors(rids.iter().filter_map(|r| mem_vecs.get(r))));
            Passage {
                coord: format!("{} #{}", ep.r#ref, m.seq),
                order: (ep.occurred_at, m.seq),
                role: m.role.clone(),
                text: m.text.clone(),
                dense,
            }
        })
        .collect();

    let sketch = build_sketch(&passages, budget);
    cache.put(weak, key, sketch.clone());
    Ok(sketch)
}

/// Computes a deterministic, zero-LLM sketch for a session from its memories (and stored vectors),
/// using the engine's cache.
pub(crate) fn session_sketch(
    cache: &SketchCache,
    agent: &str,
    store: &Arc<dyn Store>,
    txn: &dyn ReadTxn,
    session: &SessionInfo,
    privacy: &Privacy,
    budget: usize,
) -> Result<String, StoreError> {
    let weak = Arc::downgrade(store);
    let key = CacheKey {
        agent: agent.to_string(),
        kind: SketchKeyKind::Session(session.id.clone()),
        privacy_scope: privacy.cache_key(),
        knowledge_revision: txn.knowledge_revision()?.0,
        fingerprint: (session.memories, session.episodes, session.last_seen_at),
        budget,
    };
    if let Some(hit) = cache.get(&weak, &key) {
        return Ok(hit);
    }

    let mut q = MemoryQuery::new(MemoryFilter::current(i64::MAX));
    q.session = Some(session.id.clone());
    q.order = Order::Newest;
    q.limit = 500;
    let mut mems = txn.query(&q)?.items;
    if !privacy.is_empty() {
        let rids: Vec<MemRid> = mems.iter().map(|m| m.rid).collect();
        let hidden = privacy.hidden_memories(txn, &rids)?;
        mems.retain(|m| !hidden.contains(&m.rid) && !privacy.hides_text(&m.text));
    }
    mems.sort_by_key(|m| (m.recorded_at, m.rid));

    let passages: Vec<Passage> = if !mems.is_empty() {
        let rids: Vec<MemRid> = mems.iter().map(|m| m.rid).collect();
        let mem_vecs = load_stored_vectors(txn, &rids)?;
        mems.iter()
            .enumerate()
            .map(|(idx, m)| Passage {
                coord: m.r#ref.clone(),
                order: (m.recorded_at, idx as u32),
                role: m.kind().word().to_string(),
                text: m.text.clone(),
                dense: mem_vecs.get(&m.rid).cloned(),
            })
            .collect()
    } else if session.episodes > 0 {
        let ep_rids = txn.session_episodes(&session.id, 16)?;
        let mut ep_msgs: Vec<(Episode, Vec<EpisodeMessage>)> = Vec::new();
        let mut seq_mems: HashMap<(EpisodeRid, u32), Vec<MemRid>> = HashMap::new();
        for rid in ep_rids {
            let Some((ep, mut messages)) = txn.episode(rid)? else {
                continue;
            };
            let hidden = privacy.hidden_episode_messages(txn, rid, &messages)?;
            messages.retain(|m| !hidden.contains(&m.seq) && !privacy.hides_text(&m.text));
            if messages.is_empty() {
                continue;
            }
            for m in &messages {
                if !m.memories.is_empty() {
                    seq_mems.entry((rid, m.seq)).or_default().extend_from_slice(&m.memories);
                }
            }
            for ev in txn.evidence_in(rid)? {
                seq_mems.entry((rid, ev.seq)).or_default().push(ev.memory);
            }
            ep_msgs.push((ep, messages));
        }
        ep_msgs.sort_by_key(|(ep, _)| (ep.occurred_at, ep.rid));
        let all_mems: Vec<MemRid> = seq_mems.values().flat_map(|v| v.iter().copied()).collect();
        let mem_vecs = load_stored_vectors(txn, &all_mems)?;
        let mut ep_passages = Vec::new();
        for (ep, messages) in ep_msgs {
            for m in messages {
                let dense = seq_mems
                    .get(&(ep.rid, m.seq))
                    .and_then(|rids| average_vectors(rids.iter().filter_map(|r| mem_vecs.get(r))));
                ep_passages.push(Passage {
                    coord: format!("{} #{}", ep.r#ref, m.seq),
                    order: (ep.occurred_at, m.seq),
                    role: m.role,
                    text: m.text,
                    dense,
                });
            }
        }
        ep_passages
    } else {
        Vec::new()
    };

    let sketch = build_sketch(&passages, budget);
    cache.put(weak, key, sketch.clone());
    Ok(sketch)
}

/// Loads already-stored primary vectors for `rids` from the first active main vector space (if any),
/// using direct `MemRid`-keyed `codes_of` + `vectors` lookups (no bounded table scan).
fn load_stored_vectors(txn: &dyn ReadTxn, rids: &[MemRid]) -> Result<HashMap<MemRid, Vec<f32>>, StoreError> {
    if rids.is_empty() {
        return Ok(HashMap::new());
    }
    let Some(space) = txn.spaces()?.into_iter().find(|s| s.is_main()) else {
        return Ok(HashMap::new());
    };
    let mut uniq: Vec<MemRid> = rids.to_vec();
    uniq.sort();
    uniq.dedup();
    let codes = txn.codes_of(space.id, &uniq)?;
    let mut vec_rids: Vec<VecRid> = codes.into_iter().map(|(_, c)| c.rid).collect();
    if vec_rids.is_empty() {
        return Ok(HashMap::new());
    }
    vec_rids.sort();
    vec_rids.dedup();
    let rows = txn.vectors(space.id, &vec_rids)?;
    let mut out = HashMap::with_capacity(rows.len());
    for row in rows {
        out.entry(row.memory).or_insert_with(|| normalize_dense(row.vec));
    }
    Ok(out)
}

fn normalize_dense(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| (*x as f64) * (*x as f64)).sum::<f64>().sqrt();
    if norm > 1e-12 {
        let inv = (1.0 / norm) as f32;
        for x in &mut v {
            *x *= inv;
        }
    }
    v
}

fn average_vectors<'a>(mut it: impl Iterator<Item = &'a Vec<f32>>) -> Option<Vec<f32>> {
    let first = it.next()?;
    let mut sum = first.clone();
    let mut count = 1usize;
    for v in it {
        if v.len() == sum.len() {
            for (a, b) in sum.iter_mut().zip(v.iter()) {
                *a += *b;
            }
            count += 1;
        }
    }
    if count > 1 {
        let inv = 1.0 / count as f32;
        for x in &mut sum {
            *x *= inv;
        }
    }
    Some(normalize_dense(sum))
}

fn cosine_dense(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| (*x as f64) * (*y as f64))
        .sum::<f64>()
        .clamp(-1.0, 1.0)
}

/// Sparse normalized token-frequency vector fallback when dense vectors are unavailable.
fn sparse_vec(text: &str) -> HashMap<String, f64> {
    let mut tf: HashMap<String, f64> = HashMap::new();
    for tok in fts::tokenize(text) {
        *tf.entry(tok.text).or_default() += 1.0;
    }
    let norm = tf.values().map(|v| v * v).sum::<f64>().sqrt();
    if norm > 1e-12 {
        for v in tf.values_mut() {
            *v /= norm;
        }
    }
    tf
}

fn cosine_sparse(a: &HashMap<String, f64>, b: &HashMap<String, f64>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let (small, large) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    small
        .iter()
        .filter_map(|(k, v)| large.get(k).map(|u| v * u))
        .sum::<f64>()
        .clamp(-1.0, 1.0)
}

fn passage_distance(i: usize, j: usize, passages: &[Passage], sparse: &[HashMap<String, f64>]) -> f64 {
    let sim = match (&passages[i].dense, &passages[j].dense) {
        (Some(a), Some(b)) if a.len() == b.len() => cosine_dense(a, b),
        _ => cosine_sparse(&sparse[i], &sparse[j]),
    };
    1.0 - sim
}

fn format_line(p: &Passage, max_chars: usize) -> String {
    let body = preview_chars(&p.text, max_chars);
    format!("- {} {}: \"{}\"", p.coord, for_render(&p.role), for_render(&body).replace('"', "'"))
}

/// Deterministic zero-LLM digest builder:
/// 1. Always selects the opening ask (first `user` turn, else index 0) and closing turn (last
///    index if distinct).
/// 2. Greedily adds the most vector-distinctive remaining passages (farthest-first minimum cosine
///    distance to already-selected passages; deterministic tie-break by index) while within
///    `budget_chars`.
/// 3. Renders selected passages in chronological order, clamped to `budget_chars`.
pub fn build_sketch(passages: &[Passage], budget_chars: usize) -> String {
    if passages.is_empty() || budget_chars == 0 {
        return String::new();
    }
    let sparse: Vec<HashMap<String, f64>> = passages.iter().map(|p| sparse_vec(&p.text)).collect();
    let opening = passages.iter().position(|p| p.role == "user").unwrap_or(0);
    let closing = passages.len() - 1;

    let mut selected: Vec<usize> = vec![opening];
    if closing != opening {
        selected.push(closing);
    }

    let formatted: Vec<String> = passages.iter().map(|p| format_line(p, PASSAGE_MAX_CHARS)).collect();
    let line_lens: Vec<usize> = formatted.iter().map(|s| s.chars().count()).collect();
    let mut used: usize = selected.iter().map(|&i| line_lens[i]).sum::<usize>() + selected.len().saturating_sub(1);

    let mut remaining: Vec<usize> = (0..passages.len()).filter(|i| !selected.contains(i)).collect();
    while !remaining.is_empty() && used < budget_chars {
        let mut best_pos = None;
        let mut best_dist = -1.0f64;
        for (pos, &cand) in remaining.iter().enumerate() {
            let cost = line_lens[cand] + 1;
            if used + cost > budget_chars {
                continue;
            }
            let min_dist = selected
                .iter()
                .map(|&s| passage_distance(cand, s, passages, &sparse))
                .fold(f64::INFINITY, f64::min);
            if min_dist > best_dist + 1e-12 {
                best_dist = min_dist;
                best_pos = Some(pos);
            }
        }
        let Some(pos) = best_pos else {
            break;
        };
        let chosen = remaining.remove(pos);
        used += line_lens[chosen] + 1;
        selected.push(chosen);
    }

    selected.sort_by_key(|&i| (passages[i].order, i));
    let lines: Vec<String> = selected.iter().map(|&i| formatted[i].clone()).collect();
    let joined = lines.join("\n");
    if joined.chars().count() <= budget_chars {
        return joined;
    }
    // If opening + closing alone exceeded a tight budget, clamp each line proportionally so both
    // opening ask and closing turn remain on separate lines within budget.
    let newlines = selected.len().saturating_sub(1);
    let per_line_total = budget_chars.saturating_sub(newlines) / selected.len().max(1);
    let mut clamped_lines: Vec<String> = selected
        .iter()
        .map(|&i| {
            let p = &passages[i];
            let overhead = format!("- {} {}: \"\"", p.coord, for_render(&p.role)).chars().count();
            let body_max = per_line_total.saturating_sub(overhead + 3).max(8);
            let line = format_line(p, body_max);
            if line.chars().count() <= per_line_total {
                line
            } else {
                clamp_single_line(&line, per_line_total)
            }
        })
        .collect();
    clamped_lines.retain(|l| !l.is_empty());
    let clamped = clamped_lines.join("\n");
    if clamped.chars().count() <= budget_chars {
        clamped
    } else {
        clamp_single_line(&clamped, budget_chars)
    }
}

fn clamp_single_line(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return s.chars().take(max_chars).collect();
    }
    let taken: String = s.chars().take(max_chars - 3).collect();
    format!("{taken}...")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(seq: u32, role: &str, text: &str, dense: Option<Vec<f32>>) -> Passage {
        Passage {
            coord: format!("e-test #{seq}"),
            order: (1_000 + i64::from(seq), seq),
            role: role.into(),
            text: text.into(),
            dense: dense.map(normalize_dense),
        }
    }

    #[test]
    fn sketch_always_keeps_opening_ask_and_closing_turn_and_picks_most_distinctive_vectors() {
        let passages = vec![
            p(0, "user", "Opening ask: investigate the billing timeout", Some(vec![1.0, 0.0, 0.0])),
            p(
                1,
                "assistant",
                "Duplicate of opening ask about billing timeout",
                Some(vec![0.99, 0.05, 0.0]),
            ),
            p(
                2,
                "assistant",
                "Root cause: database connection pool exhausted at 64",
                Some(vec![0.0, 1.0, 0.0]),
            ),
            p(
                3,
                "assistant",
                "Another near-duplicate about billing timeout",
                Some(vec![0.98, 0.06, 0.0]),
            ),
            p(
                4,
                "assistant",
                "Closing turn: raised pool to 128 and tests pass",
                Some(vec![0.0, 0.0, 1.0]),
            ),
        ];
        // Budget fits 3 lines (~180-240 chars): must pick opening (0), orthogonal root cause (2), and closing (4).
        let sketch = build_sketch(&passages, 260);
        assert!(sketch.chars().count() <= 260, "{sketch}");
        assert!(sketch.contains("#0"), "opening ask missing: {sketch}");
        assert!(sketch.contains("#2"), "distinctive vector passage missing: {sketch}");
        assert!(sketch.contains("#4"), "closing turn missing: {sketch}");
        assert!(
            !sketch.contains("#1"),
            "redundant passage should not beat orthogonal vector: {sketch}"
        );
        assert!(
            !sketch.contains("#3"),
            "redundant passage should not beat orthogonal vector: {sketch}"
        );
    }

    #[test]
    fn sketch_is_deterministic_without_dense_vectors_and_respects_tight_budget() {
        let passages = vec![
            p(0, "user", "How do we rotate TLS certificates on EU Office 02?", None),
            p(1, "assistant", "How do we rotate TLS certificates on EU Office 02? Checking.", None),
            p(2, "assistant", "Found rustls reload hook in mcp_http/tls.rs with SIGHUP.", None),
            p(3, "assistant", "Done: verified live rotation with zero dropped connections.", None),
        ];
        let a = build_sketch(&passages, 280);
        let b = build_sketch(&passages, 280);
        assert_eq!(a, b);
        assert!(a.chars().count() <= 280, "{a}");
        assert!(a.contains("#0") && a.contains("#3"), "{a}");
    }

    #[test]
    fn tight_budget_preserves_newlines_and_tiny_budget_never_overflows() {
        let passages = vec![p(0, "user", &"a".repeat(200), None), p(1, "assistant", &"b".repeat(200), None)];
        // Tight budget where opening + closing alone exceed budget at full length:
        // must remain within budget and keep both turns on separate lines.
        let tight = build_sketch(&passages, 80);
        assert!(tight.chars().count() <= 80, "{tight}");
        assert_eq!(tight.lines().count(), 2, "expected two lines: {tight}");
        assert!(tight.contains("#0") && tight.contains("#1"), "{tight}");

        // Tiny budgets < 3 must never return "..." (3 chars).
        for b in [0, 1, 2, 3, 5] {
            let s = build_sketch(&passages, b);
            assert!(s.chars().count() <= b, "budget={b} got len={} ({s:?})", s.chars().count());
        }
    }
}
