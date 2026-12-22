//! P1b-B11: the episode generator's lexical search (recall §3.1 `E`): the query's terms against
//! `episode_fts`, messages of purged episodes left out, the score of a message authored by a seed
//! person or agent multiplied by 1.5.
//!
//! What a search costs is bounded by the terms it matches, not by how much was captured (storage
//! §10.3): common words are scored on the candidates of the rarer ones, and a message's rows are
//! read only when it is a candidate. A store whose query terms are in few messages, which is every
//! small store, gets FTS5's exact ranking.

use std::collections::HashMap;

use agent_memory_core::model::enums::Trust;
use agent_memory_core::storage::*;
use agent_memory_core::text::fts;
use rusqlite::types::Value;
use rusqlite::{params, Connection};

use crate::lexical::EPISODES;
use crate::read::Reads;
use crate::rows::{err, marks};

/// The multiplier of a message authored by a seed (recall §3.1).
pub const AUTHOR_BOOST: f64 = 1.5;

/// The matches one search may rank: the rarest terms are ranked while the messages that hold them
/// add up to at most this many, or this share of all messages.
const MATCH_BUDGET: u64 = 5_000;
const MATCH_SHARE: u64 = 100;
/// Without a rare term, the newest messages that hold a common one are scored.
const NEWEST: u32 = 2_000;

/// The terms the search ranks by, and the common ones scored here on its candidates.
struct Split {
    ranked: Vec<String>,
    common: Vec<(String, u64)>,
    stats: LexStats,
}

fn split(r: &Reads, terms: &[String]) -> Result<Split, StoreError> {
    let stats = r.stats_of(EPISODES)?;
    let budget = (stats.rows / MATCH_SHARE).max(MATCH_BUDGET);
    let mut out = Split {
        ranked: terms.to_vec(),
        common: vec![],
        stats,
    };
    if stats.rows.saturating_mul(terms.len() as u64) <= budget {
        return Ok(out);
    }
    let stems: Vec<String> = terms.iter().map(|t| fts::stem(t)).collect();
    let docs = r.docs_of(EPISODES, &stems)?;
    let mut order: Vec<usize> = (0..terms.len()).filter(|i| docs[*i] > 0).collect();
    order.sort_by_key(|i| (docs[*i], *i));
    let mut spent = 0u64;
    let rare = order
        .iter()
        .take_while(|i| {
            spent = spent.saturating_add(docs[**i]);
            spent <= budget
        })
        .count();
    let (rare, common) = order.split_at(rare);
    let mut rare = rare.to_vec();
    // In the query's order: with every term in budget, the expression is the exact search's.
    rare.sort_unstable();
    out.ranked = rare.iter().map(|i| terms[*i].clone()).collect();
    out.common = common.iter().map(|i| (stems[*i].clone(), docs[*i])).collect();
    Ok(out)
}

/// The one column of the messages' index, and its weight.
const COLUMNS: [(&str, f64); 1] = [("text", 1.0)];

/// The messages among `found` that may be evidence, in its order.
fn eligible(c: &Connection, found: &[(i64, f64)], scope: Option<EpisodeEvidenceScope>) -> Result<Vec<EpisodeHit>, StoreError> {
    let e = |x| err("lexical_episodes", x);
    let mut rows: HashMap<i64, EpisodeHit> = HashMap::with_capacity(found.len());
    for chunk in found.chunks(500) {
        let mut args: Vec<Value> = chunk.iter().map(|x| x.0.into()).collect();
        let (joins, filter) = match scope {
            Some(scope) => {
                let known = (scope.knowledge_revision.0.min(i64::MAX as u64) as i64).into();
                args.extend([
                    scope.effective_at.into(),
                    known,
                    i64::from(scope.include_untrusted).into(),
                    Trust::External.as_int().into(),
                ]);
                (
                    "LEFT JOIN episode_knowledge ek ON ek.episode_rid = e.rid
                     LEFT JOIN episode_message_knowledge mk ON mk.message_rid = m.rid",
                    "AND e.occurred_at <= ? AND max(coalesce(ek.known_from, 0), coalesce(mk.known_from, 0)) <= ?
                     AND m.injected = 0 AND (? OR (m.role != 'tool' AND m.source != ?))",
                )
            }
            None => ("", ""),
        };
        let sql = format!(
            "SELECT m.rid, m.episode_rid, e.ref, m.seq, m.author_rid, e.occurred_at, m.text
             FROM episode_messages m JOIN episodes e ON e.rid = m.episode_rid {joins}
             WHERE m.rid IN ({}) AND e.purged_at IS NULL {filter}",
            marks(chunk.len())
        );
        let mut st = c.prepare_cached(&sql).map_err(e)?;
        let hits = st
            .query_map(rusqlite::params_from_iter(args), |r| {
                let hit = EpisodeHit {
                    episode: EpisodeRid(r.get::<_, i64>(1)? as u64),
                    episode_ref: r.get(2)?,
                    seq: r.get::<_, i64>(3)? as u32,
                    author: r.get::<_, Option<i64>>(4)?.map(|a| NodeRid(a as u64)),
                    score: 0.0,
                    at: r.get(5)?,
                    text: r.get(6)?,
                };
                Ok((r.get::<_, i64>(0)?, hit))
            })
            .map_err(e)?;
        for hit in hits {
            let (rid, hit) = hit.map_err(e)?;
            rows.insert(rid, hit);
        }
    }
    let scored = found
        .iter()
        .filter_map(|(rid, score)| rows.remove(rid).map(|hit| EpisodeHit { score: *score, ..hit }));
    Ok(scored.collect())
}

pub fn lexical_episodes(
    r: &Reads,
    q: &LexQuery,
    authors: &[NodeRid],
    limit: u32,
    scope: Option<EpisodeEvidenceScope>,
) -> Result<Vec<EpisodeHit>, StoreError> {
    if q.terms.is_empty() || limit == 0 {
        return Ok(vec![]);
    }
    let Split { ranked, common, stats } = split(r, &q.terms)?;
    // The top `4 × limit` eligible messages by BM25 leave room for the author boost.
    let n = limit.saturating_mul(4).max(16) as usize;
    let mut hits = if ranked.is_empty() {
        if common.is_empty() {
            return Ok(vec![]);
        }
        let stems: Vec<String> = common.iter().map(|x| x.0.clone()).collect();
        eligible(r.0, &r.newest_matches(EPISODES, &stems, NEWEST)?, scope)?
    } else {
        // Common words reorder the candidates, so more of them are read.
        let want = if common.is_empty() { n } else { 4 * n };
        let found = r.best_matches(EPISODES, &COLUMNS, &ranked, want)?;
        let hits = eligible(r.0, &found, scope)?;
        if hits.len() < want && found.len() == want {
            // Many matches may not be used here (tool results, other revisions): rank them all.
            eligible(r.0, &r.best_matches(EPISODES, &COLUMNS, &ranked, usize::MAX)?, scope)?
        } else {
            hits
        }
    };
    if !common.is_empty() {
        let (stems, docs): (Vec<String>, Vec<u64>) = common.into_iter().unzip();
        for hit in &mut hits {
            let (freq, len) = row_frequencies(&[hit.text.as_str()], &[1.0], &stems);
            hit.score += bm25(&stats, &docs, &freq, len);
        }
    }
    let order = |a: &EpisodeHit, b: &EpisodeHit| b.score.total_cmp(&a.score).then(a.episode.cmp(&b.episode)).then(a.seq.cmp(&b.seq));
    hits.sort_by(order);
    hits.truncate(n);
    for hit in &mut hits {
        if hit.author.is_some_and(|a| authors.contains(&a)) {
            hit.score *= AUTHOR_BOOST;
        }
    }
    hits.sort_by(order);
    hits.truncate(limit as usize);
    Ok(hits)
}

pub fn message_authors(c: &Connection, episode: EpisodeRid) -> Result<Vec<(u32, NodeRid)>, StoreError> {
    let mut st = c
        .prepare_cached("SELECT seq, author_rid FROM episode_messages WHERE episode_rid = ? AND author_rid IS NOT NULL ORDER BY seq")
        .map_err(|e| err("message_authors", e))?;
    let rows = st
        .query_map([episode.0 as i64], |r| {
            Ok((r.get::<_, i64>(0)? as u32, NodeRid(r.get::<_, i64>(1)? as u64)))
        })
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("message_authors", e))?;
    Ok(rows)
}

pub fn set_message_authors(c: &Connection, episode: EpisodeRid, authors: &[(u32, NodeRid)]) -> Result<(), StoreError> {
    let mut st = c
        .prepare_cached("UPDATE episode_messages SET author_rid = ?1 WHERE episode_rid = ?2 AND seq = ?3")
        .map_err(|e| err("set_message_authors", e))?;
    for (seq, node) in authors {
        st.execute(params![node.0 as i64, episode.0 as i64, i64::from(*seq)])
            .map_err(|e| err("set_message_authors", e))?;
    }
    Ok(())
}
