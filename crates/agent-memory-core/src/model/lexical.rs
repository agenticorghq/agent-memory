//! Lexical search records of the storage port (storage §5, §10.3) and FTS5's BM25 (`fts5_aux.c`),
//! which the core uses to score frequent terms on candidates and the memory backend uses for
//! everything, so both backends rank alike.
//!
//! FTS5's BM25 of a row for phrases `i` (here single terms): `Σ idf_i · f_i·(k1 + 1) / (f_i +
//! k1·(1 − b + b·D/avgdl))`, with `f_i` the column-weighted count of the term in the row,
//! `idf_i = ln((N − n_i + 0.5) / (n_i + 0.5))` floored at 1e-6, `N` the indexed rows, `n_i` the
//! rows holding the term, `D` the row's tokens over every column and `avgdl` the mean of `D`.

use crate::model::memory::MemRid;

/// BM25's `k1` and `b` as FTS5 fixes them.
pub const K1: f64 = 1.2;
pub const B: f64 = 0.75;

/// The column weights of `memory_fts` (`text`, `search_extra`; recall §3.1).
pub const MEMORY_WEIGHTS: [f64; 2] = [1.0, 0.6];

/// Which lexical index a call searches (`memory_fts` or `detail_fts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LexIndex {
    /// Gist (`text`) and `search_extra` of every non-retired memory, rules included.
    Memories,
    /// Details (hot details by default, recall §3.1).
    Details,
}

impl LexIndex {
    pub fn weights(self) -> &'static [f64] {
        match self {
            LexIndex::Memories => &MEMORY_WEIGHTS,
            LexIndex::Details => &[1.0],
        }
    }
}

/// An index's BM25 statistics: indexed rows and their tokens over every column (FTS5's
/// averages record).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LexStats {
    pub rows: u64,
    pub tokens: u64,
}

impl LexStats {
    pub fn avgdl(&self) -> f64 {
        if self.rows == 0 {
            1.0
        } else {
            self.tokens as f64 / self.rows as f64
        }
    }
}

/// How the candidates of a `MATCH` are taken (storage §10.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LexShape {
    /// The top `oversample × limit` by FTS5's BM25 over the `MATCH` terms, then filtered; retried
    /// at 16× and 64× while fewer than `limit` survive (H16).
    Ranked,
    /// The newest `n` matches by rowid, without `bm25()` (frequent-only queries).
    Newest(u32),
}

/// A lexical query: `terms` are `unicode61` tokens (FTS5 stems them), quoted and OR-ed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexQuery {
    pub index: LexIndex,
    pub terms: Vec<String>,
    pub shape: LexShape,
    /// Leave rules out (recall never ranks rules, recall §3.2).
    pub exclude_rules: bool,
}

/// A candidate that passed the filter: its row id, FTS5's BM25 over the `MATCH` terms (positive;
/// 0 for the `Newest` window) and the text the index holds for it (`text` and `search_extra`, or
/// the detail), which the core scores frequent terms on; the core reads full rows only for the
/// candidates it keeps.
#[derive(Debug, Clone, PartialEq)]
pub struct LexHit {
    pub rid: MemRid,
    pub score: f64,
    pub columns: Vec<String>,
}

/// The order of an entity's mentions (H8, H9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MentionOrder {
    /// `at` descending (event time for episodic memories, else recording time).
    Recent,
    /// Salience descending, then `at` descending.
    Salient,
}

/// FTS5's IDF of a term in `docs` of `rows` rows (floored at 1e-6).
pub fn idf(rows: u64, docs: u64) -> f64 {
    let (n, d) = (rows as f64, docs as f64);
    let v = ((n - d + 0.5) / (d + 0.5)).ln();
    if v <= 0.0 {
        1e-6
    } else {
        v
    }
}

/// One term's BM25 contribution to a row: `freq` column-weighted, `doc_len` the row's tokens.
pub fn bm25_term(idf: f64, freq: f64, doc_len: f64, avgdl: f64) -> f64 {
    if freq <= 0.0 {
        return 0.0;
    }
    idf * (freq * (K1 + 1.0)) / (freq + K1 * (1.0 - B + B * doc_len / avgdl))
}

/// The weighted frequency of each stem in a row's columns, and the row's token count.
pub fn row_frequencies(columns: &[&str], weights: &[f64], stems: &[String]) -> (Vec<f64>, u64) {
    let mut freq = vec![0.0; stems.len()];
    let mut len = 0u64;
    for (i, col) in columns.iter().enumerate() {
        let w = weights.get(i).copied().unwrap_or(1.0);
        for t in crate::text::fts::unicode61(col) {
            len += 1;
            // Porter only rewrites the last few bytes of a token: a token whose start differs from
            // every stem's start cannot stem to it, so most tokens skip the stemmer.
            let maybe: Vec<usize> = stems
                .iter()
                .enumerate()
                .filter(|(_, s)| t.text.as_bytes().starts_with(&s.as_bytes()[..s.len().saturating_sub(3)]))
                .map(|(j, _)| j)
                .collect();
            if maybe.is_empty() {
                continue;
            }
            let st = crate::text::fts::stem(&t.text);
            for j in maybe {
                if stems[j] == st {
                    freq[j] += w;
                }
            }
        }
    }
    (freq, len)
}

/// BM25 of a row for the given stems and their document counts.
pub fn bm25(stats: &LexStats, docs: &[u64], freq: &[f64], doc_len: u64) -> f64 {
    let avgdl = stats.avgdl();
    docs.iter()
        .zip(freq)
        .map(|(d, f)| bm25_term(idf(stats.rows, *d), *f, doc_len as f64, avgdl))
        .sum()
}

/// Scores are compared after rounding to 1e-9, so the last bits of two backends' arithmetic never
/// reorder equal scores; ties then go to the older row.
pub fn score_key(score: f64) -> i64 {
    (score * 1e9).round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bm25_matches_fts5_on_a_small_table() {
        // Three rows (see the parity test in store-sqlite): FTS5 gives row 1 for `"dog" OR "run"`
        // -0.424082480107615 with weights 1.0 / 0.6.
        let stats = LexStats { rows: 3, tokens: 14 };
        let stems = vec!["dog".to_string(), "run".to_string()];
        let (f, len) = row_frequencies(&["running dogs ran", "Auth_Service Auth Service"], &MEMORY_WEIGHTS, &stems);
        let s = bm25(&stats, &[2, 1], &f, len);
        assert!((s - 0.424_082_480_107_615).abs() < 1e-12, "{s}");
    }
}
