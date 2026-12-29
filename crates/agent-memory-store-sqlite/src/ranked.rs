//! The best matches of an OR query by FTS5's BM25, without `bm25()`.
//!
//! `bm25()` looks up the length of every row that holds any of the terms, one row at a time: at a
//! million memories that was over 90 % of a lexical search. Here the postings give each row's term
//! frequencies, and with what is known of its length ([`crate::lengths`]) the highest score the row
//! could have. Rows are taken in the order of that bound, and lengths that are not known exactly
//! are read, until no row left can enter the answer. The answer is FTS5's own: the same rows, in
//! the same order, with the same scores to the last bit.

use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

use agent_memory_core::storage::*;
use agent_memory_core::text::fts;

use crate::lengths::Length;
use crate::lexical::varints;
use crate::read::Reads;
use crate::rows::err;

/// A row that holds a term: its rowid, the term's place in the query and its weighted frequency.
struct Posting {
    row: i64,
    term: usize,
    freq: f64,
    count: u32,
}

/// A matching row: the bound of its score (or the score) and its postings.
struct Row {
    score: f64,
    exact: bool,
    row: i64,
    postings: std::ops::Range<usize>,
}

/// Better scores are greater, then older rows.
impl Ord for Row {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score.total_cmp(&other.score).then(other.row.cmp(&self.row))
    }
}

impl PartialOrd for Row {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Row {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Row {}

/// FTS5's sum, in its order of operations.
fn score(postings: &[Posting], idf: &[f64], len: u64, avgdl: f64) -> f64 {
    postings.iter().fold(0.0, |sum, p| {
        sum + idf[p.term] * ((p.freq * (K1 + 1.0)) / (p.freq + K1 * (1.0 - B + B * len as f64 / avgdl)))
    })
}

impl Reads<'_> {
    /// The postings of the terms by row, then term, and each term's inverse document frequency.
    fn postings(&self, table: &str, weights: &[(&str, f64)], terms: &[String], rows: u64) -> Result<(Vec<Posting>, Vec<f64>), StoreError> {
        let e = |x| err("postings", x);
        let mut st = self
            .0
            .prepare_cached(&format!("SELECT doc, col FROM temp.{table}_places WHERE term = ?"))
            .map_err(e)?;
        let mut all: Vec<Posting> = Vec::new();
        let mut idfs = Vec::with_capacity(terms.len());
        for (term, token) in terms.iter().enumerate() {
            let start = all.len();
            let mut places = st.query([fts::stem(token)]).map_err(e)?;
            while let Some(place) = places.next().map_err(e)? {
                let row = place.get(0).map_err(e)?;
                let weight = match weights {
                    [(_, only)] => *only,
                    _ => {
                        let column = place.get_ref(1).map_err(e)?.as_bytes().unwrap_or_default();
                        weights.iter().find(|w| w.0.as_bytes() == column).map_or(1.0, |w| w.1)
                    }
                };
                match all[start..].last_mut() {
                    Some(p) if p.row == row => {
                        p.freq += weight;
                        p.count += 1;
                    }
                    _ => all.push(Posting {
                        row,
                        term,
                        freq: weight,
                        count: 1,
                    }),
                }
            }
            idfs.push(idf(rows, (all.len() - start) as u64));
        }
        // Each term's rows are in order already, so this merges runs.
        all.sort_by_key(|p| p.row);
        Ok((all, idfs))
    }

    /// What is known of the lengths of the matching rows. When most of them would have to be read
    /// for `limit` of them, the next stretch of the table is read first.
    fn lengths(&self, table: &str, rows: impl Iterator<Item = i64> + Clone, limit: usize) -> Result<Vec<Length>, StoreError> {
        let Some(lengths) = self.1 else {
            return Ok(rows.map(|_| Length::AtLeast(1)).collect());
        };
        let known = lengths.of(table, rows.clone());
        if known.iter().filter(|l| **l == Length::AtLeast(1)).count() <= limit {
            return Ok(known);
        }
        lengths.read_ahead(self.0, table)?;
        Ok(lengths.of(table, rows))
    }

    /// The `limit` best rows of an FTS5 table for any of the terms (tokens), with their BM25 as
    /// positive numbers, best first and older rows first among equals. `weights` are the table's
    /// columns.
    pub fn best_matches(
        &self,
        table: &'static str,
        weights: &[(&str, f64)],
        terms: &[String],
        limit: usize,
    ) -> Result<Vec<(i64, f64)>, StoreError> {
        let e = |x| err("best_matches", x);
        if limit == 0 {
            return Ok(vec![]);
        }
        let stats = self.stats_of(table)?;
        let avgdl = stats.tokens as f64 / stats.rows as f64;
        let (postings, idf) = self.postings(table, weights, terms, stats.rows)?;
        let rows = || postings.chunk_by(|a, b| a.row == b.row);
        let lengths = self.lengths(table, rows().map(|same| same[0].row), limit)?;
        let mut open: Vec<Row> = Vec::with_capacity(lengths.len());
        let mut start = 0;
        for (same, length) in rows().zip(lengths) {
            let found = same.iter().map(|p| u64::from(p.count)).sum();
            let (len, exact) = match length {
                Length::Exact(len) => (len, true),
                Length::AtLeast(len) => (len.max(found), false),
            };
            open.push(Row {
                score: score(same, &idf, len, avgdl),
                exact,
                row: same[0].row,
                postings: start..start + same.len(),
            });
            start += same.len();
        }
        let mut open = BinaryHeap::from(open);
        let mut best: BinaryHeap<Reverse<Row>> = BinaryHeap::new();
        let mut size = self
            .0
            .prepare_cached(&format!("SELECT sz FROM {table}_docsize WHERE id = ?"))
            .map_err(e)?;
        let mut batch: Vec<Row> = Vec::new();
        let mut read = 0;
        loop {
            // As many again as were read so far, in the order of their pages.
            let more = read.max(limit);
            while batch.len() < more {
                match (open.pop(), best.peek()) {
                    (Some(row), Some(Reverse(last))) if best.len() == limit && row.score < last.score => open.clear(),
                    (Some(row), _) => batch.push(row),
                    (None, _) => break,
                }
            }
            if batch.is_empty() {
                break;
            }
            read += batch.len();
            batch.sort_unstable_by_key(|r| r.row);
            for mut row in batch.drain(..) {
                if !row.exact {
                    let len = size
                        .query_row([row.row], |r| Ok(varints(r.get_ref(0)?.as_blob()?).sum()))
                        .map_err(e)?;
                    row.score = score(&postings[row.postings.clone()], &idf, len, avgdl);
                }
                best.push(Reverse(row));
                if best.len() > limit {
                    best.pop();
                }
            }
        }
        let best = best.into_sorted_vec();
        Ok(best.into_iter().map(|Reverse(r)| (r.row, r.score)).collect())
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::{params, Connection};

    use super::*;
    use crate::lengths::Lengths;
    use crate::lexical::{create_vocab, match_expr};

    /// Words of very different frequency, in rows of 1 to 140 words: the answer is FTS5's own, in
    /// rows, order and bits, also with rows deleted and when all matches are asked for.
    #[test]
    fn the_answer_is_fts5s_ranking() {
        let mut c = Connection::open_in_memory().unwrap();
        let lengths = Lengths::default();
        lengths.follow(&mut c).unwrap();
        c.execute_batch(
            "CREATE VIRTUAL TABLE memory_fts USING fts5(text, search_extra, content = '', contentless_delete = 1,
                                                       tokenize = 'porter unicode61 remove_diacritics 2');
             CREATE VIRTUAL TABLE detail_fts USING fts5(detail, content = '', contentless_delete = 1);
             CREATE VIRTUAL TABLE episode_fts USING fts5(text, content = '', contentless_delete = 1);",
        )
        .unwrap();
        create_vocab(&c).unwrap();
        let mut seed = 7u64;
        let mut below = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        // Word k is about as frequent as 1/k.
        let mut words = |n: u64| {
            let word = |r: u64| format!("w{}ing", 400 / (r + 1));
            (0..n).map(|_| word(below(400))).collect::<Vec<_>>().join(" ")
        };
        let sizes = [1, 3, 8, 8, 12, 20, 140];
        c.execute_batch("BEGIN").unwrap();
        for i in 0..6_000usize {
            let (text, extra) = (words(sizes[i % 7]), words(i as u64 % 3));
            c.execute(
                "INSERT INTO memory_fts(rowid, text, search_extra) VALUES (?, ?, ?)",
                params![i as i64 + 1, text, extra],
            )
            .unwrap();
        }
        c.execute_batch("COMMIT").unwrap();
        let columns = [("text", 1.0), ("search_extra", 0.6)];
        for deleted in [false, true] {
            if deleted {
                c.execute("DELETE FROM memory_fts WHERE rowid % 5 = 0", []).unwrap();
                // Row 5 comes back shorter, row 6 as a longer one.
                c.execute_batch(
                    "DELETE FROM memory_fts WHERE rowid = 6;
                     INSERT INTO memory_fts(rowid, text, search_extra) VALUES (5, 'w57ing', ''), (6, 'w57ing ' || replace(hex(zeroblob(150)), '00', 'and '), '')",
                )
                .unwrap();
            }
            for query in [
                "w1ing",
                "w400ing",
                "w57ing w3ing",
                "w200s w1ing w8ing",
                "w20ing w21ing w22ing w2ing nowhere",
                "nowhere",
            ] {
                let terms: Vec<String> = query.split(' ').map(String::from).collect();
                for limit in [1usize, 16, 200, 100_000] {
                    let mut st = c
                        .prepare(
                            "SELECT rowid, -bm25(memory_fts, 1.0, 0.6) AS s FROM memory_fts WHERE memory_fts MATCH ?
                             ORDER BY s DESC, rowid LIMIT ?",
                        )
                        .unwrap();
                    let fts5: Vec<(i64, f64)> = st
                        .query_map(params![match_expr(&terms), limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))
                        .unwrap()
                        .map(Result::unwrap)
                        .collect();
                    for kept in [None, Some(&lengths)] {
                        let ours = Reads(&c, kept).best_matches("memory_fts", &columns, &terms, limit).unwrap();
                        assert_eq!(
                            ours,
                            fts5,
                            "{query}, {limit} best, deleted: {deleted}, lengths kept: {}",
                            kept.is_some()
                        );
                        assert_eq!(query == "nowhere", ours.is_empty());
                    }
                }
            }
        }
    }

    /// A reader that began before a row was replaced still ranks by the old text, one that begins after it by the
    /// new one, whichever of them reads the lengths.
    #[test]
    fn two_snapshots_each_get_their_own_ranking() {
        let dir = std::env::temp_dir().join(format!("am-ranked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let open = || Connection::open(dir.join("db")).unwrap();
        let mut writer = open();
        writer
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE VIRTUAL TABLE memory_fts USING fts5(text, content = '', contentless_delete = 1);
                 CREATE VIRTUAL TABLE detail_fts USING fts5(text, content = '', contentless_delete = 1);
                 CREATE VIRTUAL TABLE episode_fts USING fts5(text, content = '', contentless_delete = 1);
                 WITH n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 50)
                 INSERT INTO episode_fts(rowid, text) SELECT i, 'heron ' || replace(hex(zeroblob(i)), '00', 'and ') FROM n;",
            )
            .unwrap();
        let same = |c: &Connection, lengths: &Lengths| {
            let mut st = c
                .prepare(
                    "SELECT rowid, -bm25(episode_fts) AS s FROM episode_fts WHERE episode_fts MATCH 'heron' ORDER BY s DESC, rowid LIMIT 5",
                )
                .unwrap();
            let fts5: Vec<(i64, f64)> = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let ours = Reads(c, Some(lengths)).best_matches("episode_fts", &[("text", 1.0)], &["heron".into()], 5);
            assert_eq!(ours.unwrap(), fts5);
        };
        for old_first in [true, false] {
            let lengths = Lengths::default();
            lengths.follow(&mut writer).unwrap();
            let (old, new) = (open(), open());
            for c in [&old, &new] {
                create_vocab(c).unwrap();
            }
            old.execute_batch("BEGIN; SELECT count(*) FROM episode_fts_docsize").unwrap();
            writer
                .execute_batch(
                    "DELETE FROM episode_fts WHERE rowid IN (1, 2, 50);
                     INSERT INTO episode_fts(rowid, text) VALUES (1, 'heron and and and and and and and'), (50, 'heron')",
                )
                .unwrap();
            let order = if old_first { [&old, &new] } else { [&new, &old] };
            for c in order.into_iter().chain(order) {
                same(c, &lengths);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
