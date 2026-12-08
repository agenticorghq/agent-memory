//! The lexical generator L of `recall` (recall §3.1, storage §10.3, H16).
//!
//! Query terms are the query's `unicode61` tokens, unique by stem, at most 24. Terms that occur in
//! no memory (document count 0 in every index searched) are dropped first and reported as
//! `unmatched_terms`. A term is frequent when its document count exceeds
//! `max(2 % of the index's rows, 500)`: frequent terms are left out of the `MATCH` while a rarer
//! term remains and scored in the core on the candidates with FTS5's formula and tokenizer; a
//! query of frequent terms only takes the newest 2,000 matches without `bm25()`. Below the floor
//! every query is plain BM25 over all its terms. Details are searched by default (hot details),
//! and a memory's lexical score is the better of its gist's and its detail's.

use std::collections::HashMap;

use crate::model::lexical::*;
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
        if out.len() == MAX_TERMS {
            break;
        }
    }
    out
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

/// Searches one index with the frequent-term shape; returns `(memory, score)` candidates.
fn search_index(
    txn: &dyn ReadTxn,
    f: &MemoryFilter,
    index: LexIndex,
    terms: &[&Term],
    docs: &[u64],
    limit: u32,
    cfg: &LexConfig,
) -> Result<(Vec<(MemRid, f64)>, bool), StoreError> {
    let stats = txn.lexical_stats(index)?;
    let present: Vec<(usize, &Term)> = terms
        .iter()
        .enumerate()
        .filter(|(i, _)| docs[*i] > 0)
        .map(|(i, t)| (i, *t))
        .collect();
    if present.is_empty() {
        return Ok((vec![], false));
    }
    let threshold = ((cfg.frequent_docs * stats.rows as f64) as u64).max(cfg.floor);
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
    if scored.is_empty() {
        return Ok((hits.into_iter().map(|h| (h.rid, h.score)).collect(), windowed));
    }
    // The core's contributions of the terms left out of the `MATCH` (FTS5's formula).
    let stems: Vec<String> = scored.iter().map(|(_, t)| t.stem.clone()).collect();
    let sdocs: Vec<u64> = scored.iter().map(|(i, _)| docs[*i]).collect();
    let mut out = Vec::with_capacity(hits.len());
    for h in hits {
        let cols: Vec<&str> = h.columns.iter().map(String::as_str).collect();
        let (freq, len) = row_frequencies(&cols, index.weights(), &stems);
        out.push((h.rid, h.score + bm25(&stats, &sdocs, &freq, len)));
    }
    Ok((out, windowed))
}

/// Runs L: up to `limit` memories (never rules) best first.
pub fn search(txn: &dyn ReadTxn, f: &MemoryFilter, query: &str, limit: u32, cfg: &LexConfig) -> Result<LexResult, StoreError> {
    let terms = query_terms(query);
    if terms.is_empty() {
        return Ok(LexResult::default());
    }
    let stems: Vec<String> = terms.iter().map(|t| t.stem.clone()).collect();
    let mem_docs = txn.term_docs(LexIndex::Memories, &stems)?;
    let det_docs = txn.term_docs(LexIndex::Details, &stems)?;
    let (terms, mem_docs, det_docs, unmatched_all) = if terms.len() > cfg.max_terms {
        // Keep the `max_terms` terms in the fewest memories; the terms no memory has stay reported.
        let unmatched_all: Vec<String> = terms
            .iter()
            .enumerate()
            .filter(|(i, _)| mem_docs[*i] == 0 && det_docs[*i] == 0)
            .map(|(_, t)| t.written.clone())
            .collect();
        let mut idx: Vec<usize> = (0..terms.len()).filter(|i| mem_docs[*i] + det_docs[*i] > 0).collect();
        idx.sort_by_key(|i| (mem_docs[*i] + det_docs[*i], *i));
        idx.truncate(cfg.max_terms);
        idx.sort();
        (
            idx.iter().map(|i| terms[*i].clone()).collect::<Vec<_>>(),
            idx.iter().map(|i| mem_docs[*i]).collect::<Vec<_>>(),
            idx.iter().map(|i| det_docs[*i]).collect::<Vec<_>>(),
            Some(unmatched_all),
        )
    } else {
        (terms, mem_docs, det_docs, None)
    };
    let unmatched: Vec<String> = unmatched_all.unwrap_or_else(|| {
        terms
            .iter()
            .enumerate()
            .filter(|(i, _)| mem_docs[*i] == 0 && det_docs[*i] == 0)
            .map(|(_, t)| t.written.clone())
            .collect()
    });
    let refs: Vec<&Term> = terms.iter().collect();
    let (gist, w1) = search_index(txn, f, LexIndex::Memories, &refs, &mem_docs, limit, cfg)?;
    let (detail, w2) = search_index(txn, f, LexIndex::Details, &refs, &det_docs, limit, cfg)?;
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
}
