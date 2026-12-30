//! The lexical generator L of `recall` (recall §3.1, storage §10.3, H16).
//!
//! Query terms are the query's `unicode61` tokens, unique by stem. Terms that occur in
//! no memory (document count 0 in every index searched) are dropped first and reported as
//! `unmatched_terms`, without question and filler words ([`crate::read::missing`]). Keep up to 24
//! remaining terms by rarity. A term is frequent when its document count exceeds
//! `max(2 % of the index's rows, 500)`: frequent terms are left out of the `MATCH` while a rarer
//! term remains and scored in the core on the candidates with FTS5's formula and tokenizer; a
//! query of frequent terms only takes the newest 2,000 matches without `bm25()`. Below the floor
//! every query is plain BM25 over all its terms. Details are searched by default (hot details),
//! and a memory's lexical score is the better of its gist's and its detail's.

use std::collections::{HashMap, HashSet};

use crate::model::lexical::*;
use crate::read::missing;
use crate::storage::*;
use crate::text::fts;

/// The lexical shape's settings (architecture §12 `search.*`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LexConfig {
    /// `search.frequent_term_docs`: 2 % of the indexed rows.
    pub frequent_docs: f64,
    /// `search.frequent_term_floor`: 500 rows.
    pub floor: u64,
    /// `search.frequent_term_window`: 2,000 matches.
    pub window: u32,
    /// Bench only: plain BM25 over every term, whatever the store's size (the "unwindowed" shape
    /// the frequent-term shape is gated against, evaluation §4 S3).
    pub unwindowed: bool,
    /// Experiment: keep only this many query terms, those in the fewest memories (the highest
    /// IDF); `MAX_TERMS` is the rule.
    pub max_terms: usize,
}

impl Default for LexConfig {
    fn default() -> Self {
        Self {
            frequent_docs: 0.02,
            floor: 500,
            window: 2_000,
            unwindowed: false,
            max_terms: MAX_TERMS,
        }
    }
}

/// Query terms at most (recall §3.1).
pub const MAX_TERMS: usize = 24;

/// One query term: the token as `MATCH` takes it, its stem, and the caller's words.
#[derive(Debug, Clone)]
pub struct Term {
    pub token: String,
    pub stem: String,
    pub written: String,
}

// SPEC: recall §3.1 says terms are "lower-cased, quoted, OR-ed"; E1b takes the query's `unicode61`
// tokens (so `half-even` is two terms and FTS syntax never survives), unique by stem, and reports
// unmatched terms in the caller's own spelling.
/// The query's terms, unique by stem, at most 24.
pub fn query_terms(query: &str) -> Vec<Term> {
    collect_terms(query, MAX_TERMS)
}

pub(crate) fn collect_terms(query: &str, limit: usize) -> Vec<Term> {
    let mut out: Vec<Term> = Vec::new();
    for t in fts::unicode61(query) {
        if t.text.is_empty() {
            continue;
        }
        let stem = fts::stem(&t.text);
        if out.iter().any(|x| x.stem == stem) {
            continue;
        }
        out.push(Term {
            written: query[t.start..t.end].to_string(),
            token: t.text,
            stem,
        });
        if out.len() == limit {
            break;
        }
    }
    out
}

/// How many of the newest memories with a word are read to find one that may be shown, a few first: that
/// nearly always suffices, and to know whether one may be shown takes its whole conversation.
const MAYBE_SHOWN: [u32; 3] = [4, 32, 200];
/// Memories asked about at once.
const AT_ONCE: usize = 64;

/// The words of `query` that none of the memories has that may be shown. A word that only `hidden` ones have
/// is as missing as one that nobody ever told, or the text would hint at them. `kept` are hits that may be shown.
pub(crate) fn unmatched_in_shown(
    txn: &dyn ReadTxn,
    f: &MemoryFilter,
    query: &str,
    kept: &[(Memory, f64)],
    now: Millis,
    hidden: impl Fn(&[MemRid]) -> Result<HashSet<MemRid>, StoreError>,
) -> Result<Vec<String>, StoreError> {
    let terms = collect_terms(query, super::recall::MAX_QUERY / 2);
    let worth_naming = missing::words(query, &terms);
    let mut missing: Vec<Term> = terms.into_iter().filter(|t| worth_naming.contains(&t.written)).collect();
    let stems = |missing: &[Term]| missing.iter().map(|t| t.stem.clone()).collect::<Vec<_>>();
    for (m, _) in kept {
        let found = row_frequencies(&[&m.text, &m.search_extra], LexIndex::Memories.weights(), &stems(&missing)).0;
        let mut found = found.into_iter();
        missing.retain(|_| found.next() == Some(0.0));
    }
    // What was saved a moment ago is not in the index yet.
    let queued = queued(txn, f, &stems(&missing), &mut vec![0; missing.len()])?.rows;
    let private = hidden(&queued.iter().map(|q| q.rid).collect::<Vec<_>>())?;
    let mut word = 0..;
    missing.retain(|_| {
        let word = word.next().unwrap_or_default();
        !queued.iter().any(|q| q.freq[word] > 0.0 && !private.contains(&q.rid))
    });
    // The index knows neither status nor time, and neither does the count that `search` takes from it.
    let every = crate::write::forget::any_status(now);
    let mut is_hidden: HashMap<MemRid, bool> = HashMap::new();
    let mut open: Vec<usize> = (0..missing.len()).collect();
    let mut shown = HashSet::new();
    for newest in MAYBE_SHOWN {
        let mut having: Vec<(usize, Vec<MemRid>)> = Vec::new();
        for &word in &open {
            for index in [LexIndex::Memories, LexIndex::Details] {
                let q = LexQuery {
                    index,
                    terms: vec![missing[word].token.clone()],
                    shape: LexShape::Newest(newest),
                    exclude_rules: false,
                };
                having.push((word, txn.lexical(&every, &q, newest)?.into_iter().map(|h| h.rid).collect()));
            }
        }
        let mut unread: Vec<MemRid> = having.iter().flat_map(|(_, rids)| rids).copied().collect();
        unread.retain(|rid| !is_hidden.contains_key(rid) && is_hidden.insert(*rid, false).is_none());
        for rids in unread.chunks(AT_ONCE) {
            is_hidden.extend(hidden(rids)?.into_iter().map(|rid| (rid, true)));
        }
        shown.extend(
            having
                .iter()
                .filter(|(_, rids)| rids.iter().any(|rid| !is_hidden[rid]))
                .map(|(word, _)| *word),
        );
        let more: HashSet<usize> = having
            .iter()
            .filter(|(_, rids)| rids.len() as u32 == newest)
            .map(|(word, _)| *word)
            .collect();
        open.retain(|word| more.contains(word) && !shown.contains(word));
    }
    Ok(missing
        .into_iter()
        .enumerate()
        .filter(|(word, _)| !shown.contains(word))
        .map(|(_, term)| term.written)
        .collect())
}

/// The generator's answer: candidates best first, the terms no memory has, and whether the
/// newest-matches window cut a frequent-only query.
#[derive(Debug, Default)]
pub struct LexResult {
    pub hits: Vec<(Memory, f64)>,
    pub unmatched: Vec<String>,
    pub windowed: bool,
}

/// Terms picked for the `MATCH` or for core scoring, with their positions.
type Picked<'a> = Vec<&'a (usize, &'a Term)>;

/// The index searched, its terms' document counts and the queued memories scored with it.
struct Searched<'a> {
    index: LexIndex,
    docs: &'a [u64],
    pending: &'a Pending,
}

/// Searches one index with the frequent-term shape; returns `(memory, score)` candidates.
fn search_index(
    txn: &dyn ReadTxn,
    f: &MemoryFilter,
    target: Searched,
    terms: &[&Term],
    limit: u32,
    cfg: &LexConfig,
) -> Result<(Vec<(MemRid, f64)>, bool), StoreError> {
    let Searched { index, docs, pending } = target;
    let stats = txn.lexical_stats(index)?;
    // The statistics the index will have once the queue is in it: the document counts include the
    // queue, so the threshold and every core score use them (a count above the rows would be NaN).
    let all = LexStats {
        rows: stats.rows + pending.extra.rows,
        tokens: stats.tokens + pending.extra.tokens,
    };
    let present: Vec<(usize, &Term)> = terms
        .iter()
        .enumerate()
        .filter(|(i, _)| docs[*i] > 0)
        .map(|(i, t)| (i, *t))
        .collect();
    if present.is_empty() {
        return Ok((vec![], false));
    }
    let threshold = ((cfg.frequent_docs * all.rows as f64) as u64).max(cfg.floor);
    let frequent = |i: usize| !cfg.unwindowed && docs[i] > threshold;
    let rare: Vec<&(usize, &Term)> = present.iter().filter(|(i, _)| !frequent(*i)).collect();
    let freq: Vec<&(usize, &Term)> = present.iter().filter(|(i, _)| frequent(*i)).collect();
    let (match_terms, shape, scored): (Picked, LexShape, Picked) = if !rare.is_empty() {
        (rare, LexShape::Ranked, freq)
    } else {
        (freq.clone(), LexShape::Newest(cfg.window), freq)
    };
    let q = LexQuery {
        index,
        terms: match_terms.iter().map(|(_, t)| t.token.clone()).collect(),
        shape,
        exclude_rules: true,
    };
    let hits = txn.lexical(f, &q, limit)?;
    let windowed = matches!(shape, LexShape::Newest(n) if hits.len() >= n as usize);
    // P2 C7a: queued memories are scored in the core on every present term (FTS5's formula), the
    // `MATCH` terms as FTS5 would and the frequent ones as below; newest-only shapes score 0 on
    // the `MATCH` terms like the window does.
    let ranked = matches!(shape, LexShape::Ranked);
    let queued = pending
        .rows
        .iter()
        .filter(|p| match_terms.iter().any(|(i, _)| p.freq[*i] > 0.0))
        .map(|p| {
            let pick = |set: &Picked| {
                let d: Vec<u64> = set.iter().map(|(i, _)| docs[*i]).collect();
                let fr: Vec<f64> = set.iter().map(|(i, _)| p.freq[*i]).collect();
                bm25(&all, &d, &fr, p.len)
            };
            (
                p.rid,
                if ranked { pick(&match_terms) } else { 0.0 } + if scored.is_empty() { 0.0 } else { pick(&scored) },
            )
        });
    let queued: Vec<(MemRid, f64)> = queued.collect();
    if scored.is_empty() {
        return Ok((hits.into_iter().map(|h| (h.rid, h.score)).chain(queued).collect(), windowed));
    }
    // The core's contributions of the terms left out of the `MATCH` (FTS5's formula).
    let stems: Vec<String> = scored.iter().map(|(_, t)| t.stem.clone()).collect();
    let sdocs: Vec<u64> = scored.iter().map(|(i, _)| docs[*i]).collect();
    let mut out = Vec::with_capacity(hits.len());
    for h in hits {
        let cols: Vec<&str> = h.columns.iter().map(String::as_str).collect();
        let (freq, len) = row_frequencies(&cols, index.weights(), &stems);
        out.push((h.rid, h.score + bm25(&all, &sdocs, &freq, len)));
    }
    out.extend(queued);
    Ok((out, windowed))
}

/// Queued memories scanned per search at most (P2 C7a): the pipeline indexes the queue every
/// round, so it holds the memories of the last moments; beyond this many, the older ones are found
/// by vector until their round.
pub const PENDING_SCAN: u32 = 1_000;

/// The queued memories that hold a query term, and the rows and tokens of all those scanned.
#[derive(Default)]
struct Pending {
    rows: Vec<Queued>,
    extra: LexStats,
}

/// A queued memory's weighted frequency of each query term and its length.
struct Queued {
    rid: MemRid,
    freq: Vec<f64>,
    len: u64,
}

/// The queued memories that hold a query term; each term's document count gains them.
fn queued(txn: &dyn ReadTxn, f: &MemoryFilter, stems: &[String], docs: &mut [u64]) -> Result<Pending, StoreError> {
    let mut out = Pending::default();
    for h in txn.lexical_pending(f, true, PENDING_SCAN)? {
        let cols: Vec<&str> = h.columns.iter().map(String::as_str).collect();
        let (freq, len) = row_frequencies(&cols, LexIndex::Memories.weights(), stems);
        out.extra.rows += 1;
        out.extra.tokens += len;
        if freq.iter().all(|x| *x == 0.0) {
            continue;
        }
        for (d, x) in docs.iter_mut().zip(&freq) {
            *d += u64::from(*x > 0.0);
        }
        out.rows.push(Queued { rid: h.rid, freq, len });
    }
    Ok(out)
}

// SQLite's shared vocabulary cache admits counts of at least 5,000, accepts at most 2% row
// drift relative to that count, and clamps cached counts to the current row total. A count
// below 4,900 therefore came from the snapshot's vocabulary. Larger counts still go through
// the store on every search, so the batch never extends the lifetime of an approximate count.
const EXACT_DOCS_BELOW: u64 = 4_900;
const MEMO_TERMS_PER_INDEX: usize = 4_096;

/// Document counts reused across a batch of searches on this snapshot. Pending rows are filtered
/// and counted afresh by each search.
pub(crate) struct SnapshotSearch<'a> {
    txn: &'a dyn ReadTxn,
    memories: HashMap<String, u64>,
    details: HashMap<String, u64>,
}

impl<'a> SnapshotSearch<'a> {
    pub(crate) fn new(txn: &'a dyn ReadTxn) -> Self {
        Self {
            txn,
            memories: HashMap::new(),
            details: HashMap::new(),
        }
    }

    pub(crate) fn search(&mut self, f: &MemoryFilter, query: &str, limit: u32, cfg: &LexConfig) -> Result<LexResult, StoreError> {
        let txn = self.txn;
        search_inner(txn, f, query, limit, cfg, |index, stems| {
            let memo = match index {
                LexIndex::Memories => &mut self.memories,
                LexIndex::Details => &mut self.details,
            };
            memoized_docs(memo, stems, |misses| txn.term_docs(index, misses))
        })
    }
}

fn memoized_docs(
    memo: &mut HashMap<String, u64>,
    stems: &[String],
    fetch: impl FnOnce(&[String]) -> Result<Vec<u64>, StoreError>,
) -> Result<Vec<u64>, StoreError> {
    let mut misses = Vec::new();
    let mut missing_at = Vec::new();
    let mut docs: Vec<u64> = stems
        .iter()
        .enumerate()
        .map(|(i, stem)| {
            memo.get(stem).copied().unwrap_or_else(|| {
                misses.push(stem.clone());
                missing_at.push(i);
                0
            })
        })
        .collect();
    if !misses.is_empty() {
        let found = fetch(&misses)?;
        if found.len() != misses.len() {
            return Err(StoreError::new(StoreErrorKind::Integrity, "expected one document count per stem"));
        }
        for ((i, stem), count) in missing_at.into_iter().zip(misses).zip(found) {
            docs[i] = count;
            if count < EXACT_DOCS_BELOW && memo.len() < MEMO_TERMS_PER_INDEX {
                memo.insert(stem, count);
            }
        }
    }
    Ok(docs)
}

/// Runs L: up to `limit` memories (never rules) best first.
pub fn search(txn: &dyn ReadTxn, f: &MemoryFilter, query: &str, limit: u32, cfg: &LexConfig) -> Result<LexResult, StoreError> {
    search_inner(txn, f, query, limit, cfg, |index, stems| txn.term_docs(index, stems))
}

fn search_inner(
    txn: &dyn ReadTxn,
    f: &MemoryFilter,
    query: &str,
    limit: u32,
    cfg: &LexConfig,
    mut term_docs: impl FnMut(LexIndex, &[String]) -> Result<Vec<u64>, StoreError>,
) -> Result<LexResult, StoreError> {
    // Recall caps the input at 2,000 bytes. Look up frequencies before applying
    // the MATCH term budget, so a long prefix of absent terms cannot evict a hit.
    let terms = collect_terms(query, super::recall::MAX_QUERY / 2);
    if terms.is_empty() {
        return Ok(LexResult::default());
    }
    let stems: Vec<String> = terms.iter().map(|t| t.stem.clone()).collect();
    let mut mem_docs = term_docs(LexIndex::Memories, &stems)?;
    let mut pending = queued(txn, f, &stems, &mut mem_docs)?;
    let det_docs = term_docs(LexIndex::Details, &stems)?;
    let unmatched = missing::words(
        query,
        terms
            .iter()
            .enumerate()
            .filter(|(i, _)| mem_docs[*i] == 0 && det_docs[*i] == 0)
            .map(|(_, t)| t),
    );
    let (terms, mem_docs, det_docs) = if terms.len() > cfg.max_terms {
        // Keep the `max_terms` terms in the fewest memories.
        let mut idx: Vec<usize> = (0..terms.len()).filter(|i| mem_docs[*i] + det_docs[*i] > 0).collect();
        idx.sort_by_key(|i| (mem_docs[*i] + det_docs[*i], *i));
        idx.truncate(cfg.max_terms);
        idx.sort();
        for p in pending.rows.iter_mut() {
            p.freq = idx.iter().map(|i| p.freq[*i]).collect();
        }
        (
            idx.iter().map(|i| terms[*i].clone()).collect::<Vec<_>>(),
            idx.iter().map(|i| mem_docs[*i]).collect::<Vec<_>>(),
            idx.iter().map(|i| det_docs[*i]).collect::<Vec<_>>(),
        )
    } else {
        (terms, mem_docs, det_docs)
    };
    let refs: Vec<&Term> = terms.iter().collect();
    let (gist, w1) = search_index(
        txn,
        f,
        Searched {
            index: LexIndex::Memories,
            docs: &mem_docs,
            pending: &pending,
        },
        &refs,
        limit,
        cfg,
    )?;
    let (detail, w2) = search_index(
        txn,
        f,
        Searched {
            index: LexIndex::Details,
            docs: &det_docs,
            pending: &Pending::default(),
        },
        &refs,
        limit,
        cfg,
    )?;
    // SPEC: recall §3.1 searches details "while they are in the hot set" without saying how the
    // two lists merge; E1b scores a memory by the better of its gist's and its detail's BM25.
    let mut best: HashMap<MemRid, f64> = HashMap::new();
    for (rid, s) in gist.into_iter().chain(detail) {
        let e = best.entry(rid).or_insert(s);
        *e = e.max(s);
    }
    let mut ranked: Vec<(MemRid, f64)> = best.into_iter().collect();
    ranked.sort_by(|a, b| score_key(b.1).cmp(&score_key(a.1)).then(a.0.cmp(&b.0)));
    ranked.truncate(limit as usize);
    // Full rows only for the candidates kept.
    let rows = txn.memories(&ranked.iter().map(|r| r.0).collect::<Vec<_>>())?;
    let hits: Vec<(Memory, f64)> = ranked
        .iter()
        .filter_map(|(rid, s)| rows.iter().find(|m| m.rid == *rid).map(|m| (m.clone(), *s)))
        .collect();
    Ok(LexResult {
        hits,
        unmatched,
        windowed: w1 || w2,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_unique_by_stem_with_written_words() {
        let t = query_terms("Deploys, deploy and DEPLOYING the deploy-tool? Ça marche.");
        let stems: Vec<&str> = t.iter().map(|x| x.stem.as_str()).collect();
        assert_eq!(stems, ["deploi", "and", "the", "tool", "ca", "march"]);
        assert_eq!(t[0].written, "Deploys");
        assert_eq!(t[4].written, "Ça");
    }

    #[test]
    fn memo_reuses_exact_counts_and_refetches_possible_approximations() {
        let mut memo = HashMap::new();
        let stems = ["absent".into(), "exact".into(), "frequent".into()];
        let expected = vec![0, EXACT_DOCS_BELOW - 1, EXACT_DOCS_BELOW];
        let first = memoized_docs(&mut memo, &stems, |misses| {
            assert_eq!(misses, stems);
            Ok(expected.clone())
        })
        .unwrap();
        assert_eq!(first, expected);

        let second = memoized_docs(&mut memo, &stems, |misses| {
            assert_eq!(misses, ["frequent"]);
            Ok(vec![EXACT_DOCS_BELOW + 1])
        })
        .unwrap();
        assert_eq!(second, [0, EXACT_DOCS_BELOW - 1, EXACT_DOCS_BELOW + 1]);
    }

    #[test]
    fn cached_and_fresh_document_counts_score_rows_identically() {
        let stats = LexStats { rows: 80, tokens: 600 };
        let mut memo = HashMap::new();
        let first = query_terms("quartz giraffe").into_iter().map(|t| t.stem).collect::<Vec<_>>();
        let second = query_terms("raven quartz hyena").into_iter().map(|t| t.stem).collect::<Vec<_>>();
        memoized_docs(&mut memo, &first, |_| Ok(vec![27, 4])).unwrap();
        let cached = memoized_docs(&mut memo, &second, |misses| {
            assert_eq!(misses, [second[0].clone(), second[2].clone()]);
            Ok(vec![11, 0])
        })
        .unwrap();
        let fresh = [11, 27, 0];
        for cols in [["Quartz and raven drift.", "sensor"], ["Quartz calibrates the sensor.", "raven"]] {
            let (freq, len) = row_frequencies(&cols, &MEMORY_WEIGHTS, &second);
            let score = bm25(&stats, &fresh, &freq, len);
            assert!(score > 0.0);
            assert_eq!(bm25(&stats, &cached, &freq, len), score);
        }
    }
}
