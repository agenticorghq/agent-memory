//! Lexical search of the embedded backend (storage §10.3, H16): FTS5 `MATCH` shapes over
//! `memory_fts` and `detail_fts`, term document counts from `fts5vocab` (`row` mode, one indexed
//! lookup per term, created in the connection's `temp` schema), and the BM25 statistics from
//! FTS5's own averages record, so the core scores frequent terms with FTS5's numbers.

use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::read::{filter_sql, Reads};
use crate::rows::err;

/// The per-connection vocabulary tables: each term's document count, and its places (in `temp`: no schema change; created before a reader
/// turns `query_only` on).
pub const VOCAB_DDL: &str = "CREATE VIRTUAL TABLE IF NOT EXISTS temp.memory_fts_vocab USING fts5vocab(main, memory_fts, row);
     CREATE VIRTUAL TABLE IF NOT EXISTS temp.detail_fts_vocab USING fts5vocab(main, detail_fts, row);
     CREATE VIRTUAL TABLE IF NOT EXISTS temp.episode_fts_vocab USING fts5vocab(main, episode_fts, row);
     CREATE VIRTUAL TABLE IF NOT EXISTS temp.memory_fts_places USING fts5vocab(main, memory_fts, instance);
     CREATE VIRTUAL TABLE IF NOT EXISTS temp.detail_fts_places USING fts5vocab(main, detail_fts, instance);
     CREATE VIRTUAL TABLE IF NOT EXISTS temp.episode_fts_places USING fts5vocab(main, episode_fts, instance);";

/// Document counts at least this large are cached ([`Reads::term_docs`]).
pub const DOCS_CACHE_MIN: u64 = 5_000;
/// How long a cached document count is reused at most.
pub const DOCS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(60);
/// Cached counts kept at most (the cache is emptied when full).
const DOCS_CACHE_CAP: usize = 4_096;

/// A cached document count: the count, the index's rows then, when, and the store's `store_id`.
#[derive(Clone)]
struct Cached {
    docs: u64,
    rows: u64,
    at: std::time::Instant,
    store: String,
}

/// (store file, index table, stem) -> its cached count.
type DocsCache = std::collections::HashMap<(String, &'static str, String), Cached>;

fn docs_cache() -> &'static std::sync::Mutex<DocsCache> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<DocsCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The index of captured messages.
pub const EPISODES: &str = "episode_fts";

fn table(index: LexIndex) -> &'static str {
    match index {
        LexIndex::Memories => "memory_fts",
        LexIndex::Details => "detail_fts",
    }
}

/// A SQLite record varint (FTS5's `sqlite3Fts5GetVarint`).
fn varint(b: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v: u64 = 0;
    for i in 0..9 {
        let c = *b.get(*pos)?;
        *pos += 1;
        if i == 8 {
            return Some((v << 8) | u64::from(c));
        }
        v = (v << 7) | u64::from(c & 0x7f);
        if c & 0x80 == 0 {
            return Some(v);
        }
    }
    Some(v)
}

/// The varints of a record.
pub fn varints(b: &[u8]) -> impl Iterator<Item = u64> + '_ {
    let mut pos = 0;
    std::iter::from_fn(move || varint(b, &mut pos))
}

/// The `MATCH` expression: each term quoted (a one-token phrase), OR-ed.
pub fn match_expr(terms: &[String]) -> String {
    terms
        .iter()
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" OR ")
}

impl Reads<'_> {
    /// FTS5's averages record (`<table>_data`, id 1): the row count, then each column's tokens.
    pub fn lexical_stats(&self, index: LexIndex) -> Result<LexStats, StoreError> {
        self.stats_of(table(index))
    }

    /// [`Reads::lexical_stats`] of an FTS5 table.
    pub fn stats_of(&self, table: &'static str) -> Result<LexStats, StoreError> {
        let block: Option<Vec<u8>> = self
            .0
            .query_row(&format!("SELECT block FROM {table}_data WHERE id = 1"), [], |r| r.get(0))
            .optional()
            .map_err(|e| err("lexical_stats", e))?;
        let Some(b) = block else { return Ok(LexStats::default()) };
        let mut record = varints(&b);
        Ok(LexStats {
            rows: record.next().unwrap_or(0),
            tokens: record.sum(),
        })
    }

    /// Document counts of the stems (`fts5vocab`, which walks the term's whole posting list: about
    /// 5 ms for a term in 100,000 of 1M memories). On a reader, a count of at least
    /// [`DOCS_CACHE_MIN`] is kept per store (file and `store_id`) and reused for at most
    /// [`DOCS_CACHE_TTL`] while the index's row count has moved by at most 2 % of the count: the
    /// term's idf then moves by far less than the rounding of its score. Small stores, whose counts
    /// stay exact, never reach the cache; the writer's transaction neither reads nor fills it.
    pub fn term_docs(&self, index: LexIndex, stems: &[String]) -> Result<Vec<u64>, StoreError> {
        self.docs_of(table(index), stems)
    }

    /// [`Reads::term_docs`] of an FTS5 table.
    pub fn docs_of(&self, table: &'static str, stems: &[String]) -> Result<Vec<u64>, StoreError> {
        let path = self.0.path().unwrap_or_default().to_string();
        let mut st = self
            .0
            .prepare_cached(&format!("SELECT doc FROM temp.{table}_vocab WHERE term = ?"))
            .map_err(|e| err("term_docs", e))?;
        // The store's identity and the index's rows, read once and only when the cache is used
        // (`None` on the writer or an in-memory database).
        let mut ctx: Option<Option<(String, u64)>> = None;
        let context = |ctx: &mut Option<Option<(String, u64)>>| -> Result<Option<(String, u64)>, StoreError> {
            if ctx.is_none() {
                let (id, reader): (Option<String>, i64) = self
                    .0
                    .query_row(
                        "SELECT (SELECT value FROM store_meta WHERE key = 'store_id'), (SELECT query_only FROM pragma_query_only())",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(|e| err("term_docs", e))?;
                *ctx = Some(match (id, reader == 1 && !path.is_empty()) {
                    (Some(id), true) => Some((id, self.stats_of(table)?.rows)),
                    _ => None,
                });
            }
            Ok(ctx.clone().flatten())
        };
        let now = std::time::Instant::now();
        let mut out = Vec::with_capacity(stems.len());
        for s in stems {
            let key = (path.clone(), table, s.clone());
            let cached = if path.is_empty() {
                None
            } else {
                docs_cache().lock().ok().and_then(|c| c.get(&key).cloned())
            };
            if let Some(e) = cached {
                if let Some((id, rows)) = context(&mut ctx)? {
                    if e.store == id && now.duration_since(e.at) < DOCS_CACHE_TTL && rows.abs_diff(e.rows) * 50 <= e.docs {
                        out.push(e.docs.min(rows));
                        continue;
                    }
                }
            }
            let docs = st
                .query_row([s], |r| r.get::<_, i64>(0))
                .optional()
                .map(|d| d.unwrap_or(0) as u64)
                .map_err(|e| err("term_docs", e))?;
            if docs >= DOCS_CACHE_MIN {
                if let Some((store, rows)) = context(&mut ctx)? {
                    if let Ok(mut c) = docs_cache().lock() {
                        if c.len() >= DOCS_CACHE_CAP {
                            c.clear();
                        }
                        c.insert(
                            key,
                            Cached {
                                docs,
                                rows,
                                at: now,
                                store,
                            },
                        );
                    }
                }
            }
            out.push(docs);
        }
        Ok(out)
    }

    fn match_rows(&self, q: &LexQuery, n: u32) -> Result<Vec<(MemRid, f64)>, StoreError> {
        let t = table(q.index);
        let rows = match q.shape {
            LexShape::Ranked => {
                let names: &[&str] = match q.index {
                    LexIndex::Memories => &["text", "search_extra"],
                    LexIndex::Details => &["detail"],
                };
                let columns: Vec<(&str, f64)> = names.iter().copied().zip(q.index.weights().iter().copied()).collect();
                self.best_matches(t, &columns, &q.terms, n as usize)?
            }
            LexShape::Newest(_) => self.newest_matches(t, &q.terms, n)?,
        };
        Ok(rows.into_iter().map(|(rid, score)| (MemRid(rid as u64), score)).collect())
    }

    /// The newest rows of an FTS5 table that hold any of the terms, unscored.
    pub fn newest_matches(&self, table: &'static str, terms: &[String], limit: u32) -> Result<Vec<(i64, f64)>, StoreError> {
        let e = |x| err("newest_matches", x);
        let sql = format!("SELECT rowid, 0.0 FROM {table} WHERE {table} MATCH ?1 ORDER BY rowid DESC LIMIT ?2");
        let mut st = self.0.prepare_cached(&sql).map_err(e)?;
        let rows = st
            .query_map(params![match_expr(terms), limit], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(e)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(e)
    }

    /// The text columns of the candidates that pass the filter (one primary-key read per chunk,
    /// the filter in SQL with the status literals of rule 7).
    fn candidate_texts(
        &self,
        f: &MemoryFilter,
        q: &LexQuery,
        rids: &[MemRid],
    ) -> Result<std::collections::HashMap<MemRid, Vec<String>>, StoreError> {
        let mut out = std::collections::HashMap::with_capacity(rids.len());
        for chunk in rids.chunks(500) {
            let (cols, from) = match q.index {
                LexIndex::Memories => ("m.text, m.search_extra", "memories m"),
                LexIndex::Details => ("d.detail, ''", "memory_details d JOIN memories m ON m.rid = d.memory_rid"),
            };
            let mut sql = format!(
                "SELECT m.rid, {cols} FROM {from} WHERE m.rid IN ({})",
                crate::rows::marks(chunk.len())
            );
            let mut args: Vec<rusqlite::types::Value> = chunk.iter().map(|r| rusqlite::types::Value::Integer(r.0 as i64)).collect();
            filter_sql(f, &mut sql, &mut args);
            if q.exclude_rules {
                sql.push_str(" AND m.authority <> 4");
            }
            let mut st = self.0.prepare_cached(&sql).map_err(|e| err("lexical rows", e))?;
            let rows = st
                .query_map(rusqlite::params_from_iter(args), |r| {
                    Ok((MemRid(r.get::<_, i64>(0)? as u64), r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                })
                .map_err(|e| err("lexical rows", e))?;
            for row in rows {
                let (rid, a, b) = row.map_err(|e| err("lexical rows", e))?;
                out.insert(rid, if q.index == LexIndex::Details { vec![a] } else { vec![a, b] });
            }
        }
        Ok(out)
    }

    /// H16: the search takes its top rows, then the memory rows are read by primary key
    /// and the filter applied exactly; retried at 16× and 64× while fewer than `limit` survive.
    pub fn lexical(&self, f: &MemoryFilter, q: &LexQuery, limit: u32) -> Result<Vec<LexHit>, StoreError> {
        if q.terms.is_empty() {
            return Ok(vec![]);
        }
        let mut out = Vec::new();
        for mult in [4u32, 16, 64] {
            let n = match q.shape {
                LexShape::Newest(n) => n,
                LexShape::Ranked => mult.saturating_mul(limit),
            };
            let rows = self.match_rows(q, n)?;
            let mut texts = self.candidate_texts(f, q, &rows.iter().map(|r| r.0).collect::<Vec<_>>())?;
            out = rows
                .iter()
                .filter_map(|(rid, score)| {
                    texts.remove(rid).map(|columns| LexHit {
                        rid: *rid,
                        score: *score,
                        columns,
                    })
                })
                .collect();
            if matches!(q.shape, LexShape::Newest(_)) || out.len() >= limit as usize || rows.len() < n as usize {
                break;
            }
        }
        Ok(out)
    }

    /// P2 C7a: the queued memories (`memory_lex_pending`, newest first) that pass the filter.
    pub fn lexical_pending(&self, f: &MemoryFilter, exclude_rules: bool, limit: u32) -> Result<Vec<LexHit>, StoreError> {
        let mut sql = String::from(
            "SELECT m.rid, m.text, m.search_extra FROM memories m WHERE m.rid IN
               (SELECT rid FROM memory_lex_pending ORDER BY rid DESC LIMIT ?)",
        );
        let mut args = vec![rusqlite::types::Value::Integer(i64::from(limit))];
        filter_sql(f, &mut sql, &mut args);
        if exclude_rules {
            sql.push_str(" AND m.authority <> 4");
        }
        sql.push_str(" ORDER BY m.rid DESC");
        let mut st = self.0.prepare_cached(&sql).map_err(|e| err("lexical_pending", e))?;
        let rows = st
            .query_map(rusqlite::params_from_iter(args), |r| {
                Ok(LexHit {
                    rid: MemRid(r.get::<_, i64>(0)? as u64),
                    score: 0.0,
                    columns: vec![r.get(1)?, r.get(2)?],
                })
            })
            .map_err(|e| err("lexical_pending", e))?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| err("lexical_pending", e))
    }

    /// H11: `mem_recent (recorded_at DESC)`, partial on the live statuses; the filter applied to
    /// the rows the index yields.
    pub fn recent(&self, f: &MemoryFilter, since: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
        let mut sql = String::from("SELECT m.rid FROM memories m WHERE m.recorded_at >= ? AND m.status IN (1,2,3,4)");
        let mut args = vec![rusqlite::types::Value::Integer(since)];
        filter_sql(f, &mut sql, &mut args);
        sql.push_str(" ORDER BY m.recorded_at DESC, m.rid DESC LIMIT ?");
        args.push(rusqlite::types::Value::Integer(i64::from(limit)));
        self.rids("recent", &sql, args)
    }

    /// H13: `mem_salient (salience DESC, recorded_at DESC)`, partial on `salience >= 0.3`: a
    /// minimum at or above 0.3 is emitted with the index's literal (storage §5 rule 7); a lower one
    /// is its own shape without that index.
    pub fn salient(&self, f: &MemoryFilter, min: f32, limit: u32) -> Result<Vec<MemRid>, StoreError> {
        let mut sql = String::from("SELECT m.rid FROM memories m WHERE m.salience >= ?");
        if min >= 0.3 {
            sql.push_str(" AND m.salience >= 0.3 AND m.status IN (2,3,4)");
        }
        let mut args = vec![rusqlite::types::Value::Real(f64::from(min))];
        filter_sql(f, &mut sql, &mut args);
        sql.push_str(" ORDER BY m.salience DESC, m.recorded_at DESC, m.rid DESC LIMIT ?");
        args.push(rusqlite::types::Value::Integer(i64::from(limit)));
        self.rids("salient", &sql, args)
    }

    fn rids(&self, op: &str, sql: &str, args: Vec<rusqlite::types::Value>) -> Result<Vec<MemRid>, StoreError> {
        let mut st = self.0.prepare_cached(sql).map_err(|e| err(op, e))?;
        let v = st
            .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, i64>(0))
            .map_err(|e| err(op, e))?
            .collect::<rusqlite::Result<Vec<i64>>>()
            .map_err(|e| err(op, e))?;
        Ok(v.into_iter().map(|r| MemRid(r as u64)).collect())
    }
}

/// Creates the vocabulary tables on a connection.
/// P2 C7a: indexes up to `max` queued memories, oldest first, in one statement (one FTS5 segment);
/// a forgotten (status 5) memory leaves the queue unindexed.
pub fn index_pending(c: &Connection, max: u32) -> Result<u64, StoreError> {
    let e = |x| err("index_pending", x);
    let (n, last): (i64, Option<i64>) = c
        .query_row(
            "SELECT count(*), max(rid) FROM (SELECT rid FROM memory_lex_pending ORDER BY rid LIMIT ?1)",
            [i64::from(max)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(e)?;
    let Some(last) = last else { return Ok(0) };
    c.execute(
        "INSERT INTO memory_fts(rowid, text, search_extra) SELECT m.rid, m.text, m.search_extra FROM memories m
           WHERE m.rid IN (SELECT rid FROM memory_lex_pending WHERE rid <= ?1) AND m.status <> 5",
        [last],
    )
    .map_err(e)?;
    c.execute("DELETE FROM memory_lex_pending WHERE rid <= ?1", [last]).map_err(e)?;
    Ok(n as u64)
}

pub fn create_vocab(c: &Connection) -> Result<(), StoreError> {
    c.execute_batch(VOCAB_DDL).map_err(|e| err("fts5vocab", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The core's BM25 (FTS5's formula with the stats, document counts and tokenizer of the core)
    /// equals FTS5's `bm25()` on `memory_fts`'s shape, before and after deletions (plan E1-2).
    #[test]
    fn core_bm25_matches_fts5() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE VIRTUAL TABLE memory_fts USING fts5(text, search_extra, content = '', contentless_delete = 1,
                                                       tokenize = 'porter unicode61 remove_diacritics 2');
             CREATE VIRTUAL TABLE detail_fts USING fts5(detail, content = '', contentless_delete = 1,
                                                       tokenize = 'porter unicode61 remove_diacritics 2');",
        )
        .unwrap();
        create_vocab(&c).unwrap();
        let rows = [
            (
                "Auth_Service signs JWTs with RS256 keys stored in Vault.",
                "Auth_Service Auth Service Vault",
            ),
            (
                "Billing tests fail on macOS because the rounding mode differs.",
                "Billing_Service Billing Service macOS",
            ),
            ("Deploys need a green canary for 30 minutes first.", "Deploy_Process"),
            (
                "Ledger_Service is written in Rust and uses Prod_Postgres.",
                "Ledger_Service Ledger Service Prod_Postgres",
            ),
            (
                "Running the billing deploys on Fridays is forbidden; deploying billing needs review.",
                "Billing_Service",
            ),
            ("Élan vital: naïve façade coöperation for the services.", ""),
        ];
        for (i, (t, x)) in rows.iter().enumerate() {
            c.execute(
                "INSERT INTO memory_fts(rowid, text, search_extra) VALUES (?, ?, ?)",
                params![i as i64 + 1, t, x],
            )
            .unwrap();
        }
        let check = |c: &Connection, live: &[usize]| {
            let mut compared = 0;
            let reads = Reads(c, None);
            let stats = reads.lexical_stats(LexIndex::Memories).unwrap();
            assert_eq!(stats.rows, live.len() as u64);
            for q in [
                "billing deploys",
                "service vault rust",
                "naive services",
                "the of in",
                "postgres ledger rounding",
            ] {
                let terms: Vec<String> = agent_memory_core::text::fts::unicode61(q).into_iter().map(|t| t.text).collect();
                let stems: Vec<String> = terms.iter().map(|t| agent_memory_core::text::fts::stem(t)).collect();
                let docs = reads.term_docs(LexIndex::Memories, &stems).unwrap();
                let mut st = c
                    .prepare("SELECT rowid, -bm25(memory_fts, 1.0, 0.6) FROM memory_fts WHERE memory_fts MATCH ? ORDER BY rowid")
                    .unwrap();
                let got: Vec<(i64, f64)> = st
                    .query_map([match_expr(&terms)], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect();
                for (rid, fts5) in got {
                    compared += 1;
                    let (t, x) = rows[rid as usize - 1];
                    let (freq, len) = row_frequencies(&[t, x], &MEMORY_WEIGHTS, &stems);
                    let core = bm25(&stats, &docs, &freq, len);
                    assert!((core - fts5).abs() < 1e-9, "{q} row {rid}: core {core} fts5 {fts5}");
                }
            }
            assert!(compared >= live.len(), "{compared} rows compared");
        };
        check(&c, &[1, 2, 3, 4, 5, 6]);
        c.execute("DELETE FROM memory_fts WHERE rowid IN (2, 4)", []).unwrap();
        check(&c, &[1, 3, 5, 6]);
    }
}
