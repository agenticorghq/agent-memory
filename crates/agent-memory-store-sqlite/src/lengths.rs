//! How many words each row of the full-text indexes has, kept in memory for an open store.
//!
//! BM25 needs the length of every row it ranks, and FTS5 keeps the lengths in a table: at a million
//! rows a search for a few common words read thousands of its pages. Here a length is one byte,
//! exact below 128 words and rounded down above, which is enough to bound a row's score and leaves
//! only the best rows to be read ([`crate::ranked`]).
//!
//! The bytes are filled by the searches that need them, a stretch of the table at a time. A row
//! whose text is replaced or removed while the store is open is marked for good, so a reader with an
//! older snapshot can't bring its old length back.

use std::sync::{Arc, PoisonError, RwLock};

use agent_memory_core::storage::StoreError;
use rusqlite::hooks::Action;
use rusqlite::Connection;

use crate::lexical::varints;
use crate::rows::err;

/// The tables whose lengths are kept.
const TABLES: [&str; 3] = ["memory_fts", "detail_fts", "episode_fts"];
/// Rows read ahead by one search at most (about 3 ms).
const STRETCH: i64 = 20_000;
/// A row whose length was not read yet.
const UNKNOWN: u8 = 0;
/// A row that was replaced or removed: its length is not kept.
const CHANGED: u8 = u8::MAX;
/// Lengths below this are kept as they are.
const EXACT: u64 = 128;
/// Steps for each doubling of a longer row.
const STEPS: f64 = 16.0;

/// A length as one byte.
fn pack(len: u64) -> u8 {
    if len < EXACT {
        return len as u8;
    }
    let steps = ((len as f64 / EXACT as f64).log2() * STEPS) as u64;
    let mut byte = (EXACT + steps).min(u64::from(CHANGED) - 1) as u8;
    // Never above the length, whatever the logarithm rounded to.
    while unpack(byte).0 > len {
        byte -= 1;
    }
    byte
}

/// The highest whole length a byte stands for that no row with it is below, and if it is exact.
fn unpack(byte: u8) -> (u64, bool) {
    let b = u64::from(byte);
    if b < EXACT {
        return (b, true);
    }
    ((EXACT as f64 * ((b - EXACT) as f64 / STEPS).exp2()) as u64, false)
}

#[derive(Default)]
struct Table {
    /// By rowid.
    rows: Vec<u8>,
    /// Rows below this were read ahead.
    read: i64,
}

/// The lengths of one open store.
#[derive(Clone, Default)]
pub struct Lengths(Arc<[RwLock<Table>; 3]>);

/// What is known of a row's length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Exact(u64),
    AtLeast(u64),
}

impl Lengths {
    fn table(&self, table: &str) -> Option<&RwLock<Table>> {
        TABLES.iter().position(|t| *t == table).map(|i| &self.0[i])
    }

    /// Marks the rows that `writer` replaces or removes from now on.
    pub fn follow(&self, writer: &mut Connection) -> Result<(), StoreError> {
        let lengths = self.clone();
        writer
            .update_hook(Some(move |action, _: &str, table: &str, row: i64| {
                if action == Action::SQLITE_INSERT {
                    return;
                }
                if let Some(t) = table.strip_suffix("_docsize").and_then(|t| lengths.table(t)) {
                    t.write().unwrap_or_else(PoisonError::into_inner).set(row, CHANGED);
                }
            }))
            .map_err(|e| err("lengths", e))
    }

    /// What is known of the lengths of `rows`, for each at least one word.
    pub fn of(&self, table: &str, rows: impl Iterator<Item = i64>) -> Vec<Length> {
        let Some(t) = self.table(table) else {
            return rows.map(|_| Length::AtLeast(1)).collect();
        };
        let t = t.read().unwrap_or_else(PoisonError::into_inner);
        rows.map(|row| match usize::try_from(row).ok().and_then(|r| t.rows.get(r)) {
            None | Some(&(UNKNOWN | CHANGED)) => Length::AtLeast(1),
            Some(byte) => match unpack(*byte) {
                (len, true) => Length::Exact(len),
                (len, false) => Length::AtLeast(len),
            },
        })
        .collect()
    }

    /// Reads the next stretch of lengths from the table, in the snapshot of `c`.
    pub fn read_ahead(&self, c: &Connection, table: &str) -> Result<(), StoreError> {
        let Some(t) = self.table(table) else { return Ok(()) };
        let from = t.read().unwrap_or_else(PoisonError::into_inner).read;
        let e = |x| err("lengths", x);
        let mut st = c
            .prepare_cached(&format!("SELECT id, sz FROM {table}_docsize WHERE id >= ? ORDER BY id LIMIT ?"))
            .map_err(e)?;
        let mut found = st.query([from, STRETCH]).map_err(e)?;
        let mut read = Vec::with_capacity(STRETCH as usize);
        while let Some(r) = found.next().map_err(e)? {
            let len = varints(r.get_ref(1).map_err(e)?.as_blob().unwrap_or_default()).sum();
            read.push((r.get::<_, i64>(0).map_err(e)?, pack(len)));
        }
        let Some(last) = read.last().map(|r| r.0) else { return Ok(()) };
        let mut t = t.write().unwrap_or_else(PoisonError::into_inner);
        for (row, len) in read {
            t.fill(row, len);
        }
        t.read = t.read.max(last + 1);
        Ok(())
    }
}

impl Table {
    fn at(&mut self, row: i64) -> Option<&mut u8> {
        let row = usize::try_from(row).ok()?;
        if self.rows.len() <= row {
            self.rows.resize(row + 1, UNKNOWN);
        }
        self.rows.get_mut(row)
    }

    fn set(&mut self, row: i64, byte: u8) {
        if let Some(b) = self.at(row) {
            *b = byte;
        }
    }

    fn fill(&mut self, row: i64, byte: u8) {
        if let Some(b) = self.at(row) {
            if *b != CHANGED {
                *b = byte;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_is_exact_or_below_the_length() {
        for len in (1..5_000).chain([100_000, u64::from(u32::MAX)]) {
            let (kept, exact) = unpack(pack(len));
            assert_eq!(exact, len < EXACT);
            assert!(kept <= len && pack(len) != CHANGED, "{len}: {kept}");
            assert!(len > 20_000 || kept as f64 >= len as f64 * 0.95, "{len}: {kept}");
        }
    }

    /// A row that is replaced keeps no length, also when a reader still sees the old one.
    #[test]
    fn a_changed_row_is_not_kept() {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE VIRTUAL TABLE episode_fts USING fts5(text, content = '', contentless_delete = 1);
             INSERT INTO episode_fts(rowid, text) VALUES (1, 'one two'), (2, 'one two three'), (3, 'one');",
        )
        .unwrap();
        let lengths = Lengths::default();
        lengths.follow(&mut c).unwrap();
        c.execute_batch("DELETE FROM episode_fts WHERE rowid = 2; INSERT INTO episode_fts(rowid, text) VALUES (2, 'one'), (4, 'one')")
            .unwrap();
        lengths.read_ahead(&c, "episode_fts").unwrap();
        c.execute_batch("DELETE FROM episode_fts WHERE rowid = 3").unwrap();
        let known = lengths.of("episode_fts", 1..=5);
        let none = Length::AtLeast(1);
        assert_eq!(known, [Length::Exact(2), none, none, Length::Exact(1), none]);
    }
}
