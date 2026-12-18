//! P1b-B11 on the memory backend: the episode generator's lexical search by a scan with FTS5's
//! BM25 over the episode messages (the SQLite backend's `episode_fts`), and the message authors as
//! `kv` entries (`ema:<episode>:<seq>`).

use std::collections::HashMap;

use agent_memory_core::storage::*;
use agent_memory_core::text::fts;

use crate::state::State;

const AUTHOR_BOOST: f64 = 1.5;
const K1: f64 = 1.2;
const B: f64 = 0.75;

pub fn author_key(episode: EpisodeRid, seq: u32) -> String {
    format!("ema:{:020}:{seq:010}", episode.0)
}

/// The authors of an episode's messages, by seq.
pub fn message_authors(st: &State, episode: EpisodeRid) -> Vec<(u32, NodeRid)> {
    let Some((_, msgs)) = st.episodes.get(&episode) else {
        return Vec::new();
    };
    let mut out: Vec<(u32, NodeRid)> = msgs
        .iter()
        .filter_map(|m| {
            let v = st.kv.get(&author_key(episode, m.seq))?;
            Some((m.seq, NodeRid(v.parse().ok()?)))
        })
        .collect();
    out.sort();
    out
}

pub fn lexical_episodes(st: &State, q: &LexQuery, authors: &[NodeRid], limit: u32, scope: Option<EpisodeEvidenceScope>) -> Vec<EpisodeHit> {
    if q.terms.is_empty() || limit == 0 {
        return vec![];
    }
    let terms: Vec<String> = q.terms.iter().map(|t| fts::stem(t)).collect();
    // One document per eligible message.
    type Doc<'a> = (EpisodeRid, &'a Episode, u32, &'a str, HashMap<String, f64>, f64);
    let mut docs: Vec<Doc> = Vec::new();
    for (rid, (e, msgs)) in &st.episodes {
        if scope.is_some_and(|s| !st.episode_revisions.get(rid).is_some_and(|&k| s.admits_episode(e, k))) {
            continue;
        }
        for m in msgs.iter().filter(|m| {
            scope.is_none_or(|s| {
                s.admits_message(m)
                    && st
                        .episode_message_revisions
                        .get(&(*rid, m.seq))
                        .is_none_or(|k| *k <= s.knowledge_revision)
            })
        }) {
            let mut freq: HashMap<String, f64> = HashMap::new();
            let mut len = 0.0;
            for t in fts::tokenize(&m.text) {
                len += 1.0;
                *freq.entry(t.text).or_default() += 1.0;
            }
            docs.push((*rid, e, m.seq, m.text.as_str(), freq, len));
        }
    }
    let n = docs.len() as f64;
    let avg = docs.iter().map(|d| d.5).sum::<f64>() / n.max(1.0);
    let df: HashMap<&String, f64> = terms
        .iter()
        .map(|t| (t, docs.iter().filter(|d| d.4.contains_key(t)).count() as f64))
        .collect();
    let mut hits: Vec<EpisodeHit> = docs
        .iter()
        .filter_map(|(rid, e, seq, text, freq, len)| {
            let mut score = 0.0;
            for t in &terms {
                let f = freq.get(t).copied().unwrap_or(0.0);
                if f > 0.0 {
                    let d = df[t];
                    let idf = ((n - d + 0.5) / (d + 0.5)).ln().max(1e-6);
                    score += idf * f * (K1 + 1.0) / (f + K1 * (1.0 - B + B * len / avg.max(1.0)));
                }
            }
            if score <= 0.0 {
                return None;
            }
            let author = st.kv.get(&author_key(*rid, *seq)).and_then(|v| v.parse().ok()).map(NodeRid);
            if author.is_some_and(|a| authors.contains(&a)) {
                score *= AUTHOR_BOOST;
            }
            Some(EpisodeHit {
                episode: *rid,
                episode_ref: e.r#ref.clone(),
                seq: *seq,
                author,
                score,
                at: e.occurred_at,
                text: (*text).to_string(),
            })
        })
        .collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.episode.cmp(&b.episode)).then(a.seq.cmp(&b.seq)));
    hits.truncate(limit as usize);
    hits
}
