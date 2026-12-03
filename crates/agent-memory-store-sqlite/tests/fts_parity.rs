//! Parity of the core's lexical tokenizer with SQLite FTS5's `porter unicode61 remove_diacritics 2`
//! (storage §10.3 rule 6, plan E1-2): every line of the committed corpus is indexed by FTS5, and
//! its terms, in order (fts5vocab `instance` mode), must equal `agent_memory_core::text::fts`'s.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use agent_memory_core::text::fts;
use rusqlite::Connection;

fn corpus() -> Vec<String> {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/fts_parity_words.txt")).unwrap();
    text.lines().filter(|l| !l.starts_with('#')).map(str::to_string).collect()
}

#[test]
fn tokenizer_matches_fts5() {
    let lines = corpus();
    assert!(lines.len() > 500, "the corpus has {} lines", lines.len());
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(
        "CREATE VIRTUAL TABLE t USING fts5(x, tokenize = 'porter unicode61 remove_diacritics 2');
         CREATE VIRTUAL TABLE v USING fts5vocab(t, instance);",
    )
    .unwrap();
    for (i, l) in lines.iter().enumerate() {
        c.execute("INSERT INTO t(rowid, x) VALUES (?, ?)", rusqlite::params![i as i64 + 1, l])
            .unwrap();
    }
    let mut by_doc: BTreeMap<i64, Vec<(i64, String)>> = BTreeMap::new();
    let mut st = c.prepare("SELECT doc, offset, CAST(term AS BLOB) FROM v").unwrap();
    for r in st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?)))
        .unwrap()
    {
        let (doc, off, term) = r.unwrap();
        by_doc
            .entry(doc)
            .or_default()
            .push((off, String::from_utf8_lossy(&term).into_owned()));
    }
    let mut mismatches = Vec::new();
    let mut tokens = 0usize;
    for (i, l) in lines.iter().enumerate() {
        let mut want = by_doc.remove(&(i as i64 + 1)).unwrap_or_default();
        want.sort();
        let want: Vec<String> = want.into_iter().map(|x| x.1).collect();
        let got = fts::terms(l);
        tokens += want.len();
        if got != want {
            let first = got.iter().zip(&want).position(|(a, b)| a != b).unwrap_or(got.len().min(want.len()));
            mismatches.push(format!(
                "line {}: at token {first}: core {:?} fts5 {:?}",
                i + 1,
                got.get(first..(first + 3).min(got.len())),
                want.get(first..(first + 3).min(want.len()))
            ));
        }
    }
    assert!(tokens > 10_000, "{tokens} tokens compared");
    assert!(
        mismatches.is_empty(),
        "{} lines differ: {:#?}",
        mismatches.len(),
        &mismatches[..mismatches.len().min(20)]
    );
}

/// Every token's byte range covers the input it came from (the unmatched-terms report quotes it).
#[test]
fn token_offsets_are_char_boundaries() {
    for l in corpus() {
        for t in fts::unicode61(&l) {
            assert!(l.is_char_boundary(t.start) && l.is_char_boundary(t.end) && t.start < t.end, "{l}");
        }
    }
}
