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
    let (stems, docs): (Vec<String>, Vec<u64>) = common.into_iter().unzip();
    // What the common words can add to a score at most, and the boost.
    let most: f64 = docs.iter().map(|d| idf(stats.rows, *d) * (K1 + 1.0)).sum();
    let boost = if authors.is_empty() { 1.0 } else { AUTHOR_BOOST };
    let mut hits: Vec<EpisodeHit> = Vec::new();
    let mut add = |found: &[(i64, f64)]| -> Result<(usize, f64), StoreError> {
        for mut hit in eligible(r.0, found, scope)? {
            if !stems.is_empty() {
                let (freq, len) = row_frequencies(&[hit.text.as_str()], &[1.0], &stems);
                hit.score += bm25(&stats, &docs, &freq, len);
            }
            if hit.author.is_some_and(|a| authors.contains(&a)) {
                hit.score *= AUTHOR_BOOST;
            }
            hits.push(hit);
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.episode.cmp(&b.episode)).then(a.seq.cmp(&b.seq)));
        let used = hits.len();
        Ok((used, hits.get(limit as usize - 1).map_or(f64::NEG_INFINITY, |h| h.score)))
    };
    if ranked.is_empty() {
        if !stems.is_empty() {
            add(&r.newest_matches(EPISODES, &stems, NEWEST)?)?;
        }
    } else {
        // The best messages by the rarer words leave room for the boost, and more of them where
        // common words reorder them. Each step reads only what can still enter the answer.
        let n = limit.saturating_mul(if stems.is_empty() { 4 } else { 16 }).max(16) as usize;
        let mut want = n;
        let mut seen = 0;
        'search: loop {
            let found = r.best_matches(EPISODES, &COLUMNS, &ranked, want)?;
            let mut used = 0;
            for step in found[seen..].chunks(limit as usize) {
                let last;
                (used, last) = add(step)?;
                seen += step.len();
                if found.get(seen).is_some_and(|next| (next.1 + most) * boost < last) {
                    break 'search;
                }
            }
            // Many matches may not be used here (tool results, other revisions): then more are read.
            if found.len() < want || used >= n {
                break;
            }
            want = want.saturating_mul(8);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lengths::Lengths;
    use crate::lexical::create_vocab;

    /// A search for a few messages reads only some of the matches, and finds what a ranking of all of them does:
    /// with common words, with the boost, and when most messages that match were removed.
    #[test]
    fn a_short_answer_is_the_start_of_the_full_ranking() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE store_meta (key TEXT, value TEXT);
             CREATE TABLE episodes (rid INTEGER PRIMARY KEY, ref TEXT, occurred_at INTEGER, purged_at INTEGER);
             CREATE TABLE episode_messages (rid INTEGER PRIMARY KEY, episode_rid INTEGER, seq INTEGER, author_rid INTEGER, text TEXT);
             CREATE VIRTUAL TABLE memory_fts USING fts5(text, content = '', contentless_delete = 1);
             CREATE VIRTUAL TABLE detail_fts USING fts5(text, content = '', contentless_delete = 1);
             CREATE VIRTUAL TABLE episode_fts USING fts5(text, content = '', contentless_delete = 1,
                                                         tokenize = 'porter unicode61 remove_diacritics 2');
             WITH n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 9000)
             INSERT INTO episode_messages SELECT i, i, 0, i / 7 % 3,
                 iif(i % 30 = 0, 'heron ', '') || iif(i % 41 = 0, 'heron lagoon ', '') || iif(i % 3 = 0, 'boat ', '')
                 || iif(i % 7 < 3, 'river boat ', '') || replace(hex(zeroblob(i * 7919 % 60)), '00', 'and ') FROM n;
             INSERT INTO episodes SELECT rid, 'e-' || rid, rid, NULL FROM episode_messages;
             INSERT INTO episode_fts(rowid, text) SELECT rid, text FROM episode_messages;",
        )
        .unwrap();
        create_vocab(&c).unwrap();
        let lengths = Lengths::default();
        let r = Reads(&c, Some(&lengths));
        for purged in [false, true] {
            if purged {
                c.execute("UPDATE episodes SET purged_at = 1 WHERE rid % 20 > 0", []).unwrap();
            }
            for terms in ["heron", "heron lagoon", "heron boat", "lagoon river boat"] {
                let q = LexQuery {
                    terms: terms.split(' ').map(String::from).collect(),
                    index: LexIndex::Memories,
                    shape: LexShape::Ranked,
                    exclude_rules: false,
                };
                for authors in [vec![], vec![NodeRid(1)]] {
                    let search = |limit| {
                        let hits = lexical_episodes(&r, &q, &authors, limit, None).unwrap();
                        hits.iter().map(|h| (h.episode, h.score)).collect::<Vec<_>>()
                    };
                    let all = search(9_000);
                    assert!(all.len() >= 10, "{terms}: {}", all.len());
                    for limit in [1, 5, 10] {
                        assert_eq!(
                            search(limit),
                            all[..limit as usize],
                            "{terms}, {limit} best, {authors:?}, purged: {purged}"
                        );
                    }
                }
            }
        }
    }
}
