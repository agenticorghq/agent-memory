# Spike: Turso as the embedded backend of agent-memory

Status: results of 2026-12-02. Question: can **Turso** (the Rust rewrite of SQLite, crate `turso`)
replace SQLite (rusqlite with bundled SQLite, FTS5, sqlite-vec) as the default embedded backend of
the agent store described in [storage](../../docs/agent-memory-storage.md)?

**Verdict: (b) Turso later, behind the storage port; SQLite now.** Details in §11.

In one paragraph: the Turso engine itself is solid for our access patterns: plain SQL, triggers,
UPSERT, savepoints, FKs, WAL durability (50 `kill -9` without a lost or partial write), SQLite file
format, and point/graph queries well inside our budgets. What fails is everything around lexical
search and the schema details we rely on: there is no FTS5 (its own tantivy FTS is experimental,
has no stemming, and publishes a segment per write statement, so a durable one-row ack takes
18-36 ms p95 and our savepoint-per-op group commit reaches 65-173 acks/s instead of ≥ 2,000),
`WITHOUT ROWID` is insert-only (12 of our tables), there is no vector index, and every one of these
features is experimental in a pre-1.0 release line. Turso does beat FTS5 by 30× on frequent-term
top-50 at 1M (3.6 vs 122 ms), which matters for our lexical design either way.

| Key number (p95 unless noted) | Turso 0.8.4 | SQLite + FTS5 + sqlite-vec | Budget |
| --- | --- | --- | --- |
| Durable one-row ack, 100k / 1M | 18.5 / 36.4 ms | 1.3 / 0.9 ms | ≤ 5 / 6 ms |
| Group commit, 64 acks with a savepoint each, 100k / 1M | 173 / 65 acks/s | 4,936 / 5,325 acks/s | ≥ 2,000 acks/s |
| FTS top-50, frequent term, 1M (best shape per engine) | 3.6 ms | 122 ms | ≤ 25 ms |
| FTS top-50, rare term, 1M | 1.6 ms | 0.3-0.5 ms | ≤ 25 ms |
| Exact vector top-50, 1M × 384 in SQL | 1,227 ms | 714 ms (vec0) | ≤ 40 ms (bit path) |
| Binary codes resident in the core + SQL rerank, 1M | 31 ms | 31 ms | ≤ 40 ms |
| H5 one hop / H7 depth 2, 1M | 0.017 / 1.8 ms | 0.011 / 0.7 ms | ≤ 2 / 6 ms |
| Open + first FTS query, 1M, rare term | 244 ms | 1.7 ms | + ≤ 10 ms |
| RSS per open store before any query | 2.2 MiB | 0.35 MiB | (256 open) |
| `kill -9` during writes: kills / failures | 50 / 0 | 50 / 0 | 0 failures |
| Design DDL accepted as written (0.8.4 / with flags / 0.9.0-pre.7 with flags) | 37 / 57 / 66 of 76 | 76 of 76 | all |


## 1. Method and environment

| Item | Value |
| --- | --- |
| Machine | Intel Xeon @ 2.30 GHz, 4 vCPU (KVM guest), 15 GB RAM, virtio disk (`/dev/vda`, ext4), Linux 6.18 |
| Toolchain | Rust 1.97.0 stable, release profile |
| Turso | `turso = "=0.8.4"` (latest stable, 2026-11-20), default IO backend (synchronous syscalls), driven by `pollster` (no tokio). DDL and feature probes also run on `=0.9.0-pre.7` (2026-12-01) |
| Baseline | `rusqlite = "=0.43.0"` with `bundled` (SQLite 3.54.1, FTS5), `sqlite-vec = "=0.1.9"` registered with `sqlite3_auto_extension` |
| Sources read | Turso git tags `v0.8.4` and `main` (`453b59d`, 2026-12-01): `COMPAT.md`, `docs/manual.md`, `docs/fts.md`, `CHANGELOG.md`, `core/` |
| Load gate | Every timed section first waits until the 1-minute load average is < 1.5 (`wait_for_quiet` in `src/lib.rs`, checked every 10 s). Other agents were building on the same machine; the load at the start of each section is recorded in `out/bench_*.json` (`load1_before_*`) |
| Schema | `sql/bench_sqlite.sql`: verbatim pieces of the design DDL (storage §7.4): `store_meta`, `sessions`, `nodes` (+ 3 indexes), `node_aliases`, `node_names` (FTS5 trigram), `sources`, `memories` (all 15 indexes, generated `class`, all CHECKs), `memory_fts` (contentless FTS5, porter) + its 3 triggers, `mentions` (+ 3 indexes), `embedding_spaces`, `memory_vectors`, `memory_events`, `vec_hot` (vec0 f32 cosine), `vec_bits` (vec0 bit). `sql/bench_turso.sql`: the closest schema Turso accepts (each change marked `ADAPTED`) |
| Edges | A spike-only `edges` table (subject, predicate, object, validity, trust, status) with the exact covering partial indexes of `mem_edges_out` / `mem_edges_in`; in the design these columns live on `memories` |
| Data | Deterministic generator (`src/lib.rs`): memories of 22-38 words (mean 30) drawn from a Zipf(1.07) vocabulary of 30,000 synthetic words, 1-3 mentions, 30 % with a triple, realistic status mix; 384-dim unit vectors clustered around 512 centroids; entities with `name_key` and 1-2 aliases; edges with Zipf-distributed subjects (hubs). 100k memories: 20k entities, 200k edges. 1M memories: 100k entities, 2M edges |
| Load | 1,000 memories per transaction, 100 rows per `INSERT` statement for memories and nodes on both engines (with one row per statement Turso publishes an FTS segment per row, §5, and a 1M load would take hours), `synchronous = FULL` |
| Pragmas | Design §7.1/7.2 where supported: WAL, `synchronous = FULL`, `foreign_keys = ON`, `temp_store = MEMORY`, `cache_size = -32768` (32 MiB) for queries, `-2048` for open-cost and fleet tests. SQLite only (Turso ignores them): `busy_timeout`, `trusted_schema = OFF`, `wal_autocheckpoint = 1000`, `journal_size_limit`, `mmap_size = 64 MiB` |
| Timing | Warm, single thread, `Instant` around each call; warm-up iterations discarded; p50/p95/p99 over 30-2,000 iterations per query shape. The 100k runs were repeated last with the final binary (vector rerank by primary key, §7.4); `out/` holds the final runs |

Caveats: a 4-vCPU virtual machine shared with other agents' builds, and a virtual disk whose fsync
latency varied between 0.2 and 4 ms during the day; read the ratios more than the absolute numbers.
`kill -9` tests the engines' recovery logic, not power loss (the OS page cache survives).

## 2. Feature matrix against our needs

Legend: **Supported**, **Partial** (works with an adaptation or a limit we must design around),
**Missing**. "probe" points to `out/probe_<section>_0.8.4.txt` (reproduction in §12). Section
numbers in the "Our need" column are sections of the storage doc; all others are sections of this
report.

| Area | Our need (storage doc) | Turso 0.8.4 | Status |
| --- | --- | --- | --- |
| API | Synchronous storage port on writer-lane threads (§5, §7.3) | Async-only Rust API (`async fn execute/query/next`), but no runtime is required: driven by `pollster::block_on`, every call ran to completion on the calling thread with the default synchronous-syscall IO (io_uring is optional). tokio is not in the dependency graph without the `sync` feature | Supported (via a blocking shim) |
| Threads | 1 writer + up to 2 readers per store, 64 readers globally (§7.2) | `Database` is shared; `Connection` is `Send + Sync`, but two threads using one `Connection` at the same time get `concurrent use forbidden` (20 of 40 calls). One connection per thread works and reads scale (§7.3) | Supported (one connection per thread, as we do) |
| Thousands of files, opened lazily | LRU of 256 open stores, idle close, open ≤ 3 ms (§7.2) | Opening is cheap (0.9-1.0 ms), but each open database costs **2.2 MiB RSS** before any query (buffer-pool arenas), the first FTS query after opening costs 22-36 ms at 100k and 212-337 ms at 1M, and FTS queries keep index segments resident (+186 MiB at 1M) (§7.3, §7.4) | Partial |
| DDL | Schema v1 as written (§7.4) | 37/76 statements as written; 57/76 with three experimental flags; 66/76 on 0.9.0-pre.7; the rest needs FTS and vector redesign (§3) | Partial |
| Lexical | FTS5 contentless, porter, BM25, trigram names, searchable at ack (§6, H4, H16) | Experimental tantivy index on the table: BM25 yes and fast top-k; stemming, diacritics folding, contentless, partial index no; 3-10 ms of CPU per write statement (§5, §7) | **Blocking** as is |
| Vectors | Exact f32 below 50k hot rows; binary scan + f32 rerank above; `--deep` over cold codes (§6, H17, H32) | Native f32/int8/1-bit types and distances; no vector index; exact KNN is a full scan with a full sort (§6, §7) | Partial |
| Graph hops | Covering partial index range scans (H5-H7) | Covering and partial indexes work; the `IS NOT NULL` term must be repeated in each query or the table is scanned (§4) | Partial |
| Integrity | `STRICT`, `CHECK`, FKs with actions, triggers, UPSERT, `RETURNING`, savepoints, JSON | All work on rowid tables (§4); `foreign_key_check` missing in 0.8.4 | Supported |
| Durability | WAL, `FULL` acks, `NORMAL` background, group commit, crash safety (§7.1, §7.3) | Supported; fsync failure panics; crash test passed (§8) | Supported, with a risk |
| Concurrency | One writer lane per store | Same model as SQLite; MVCC `BEGIN CONCURRENT` is extra and experimental (§8) | Supported |
| Interop | Go back to SQLite, inspect with `sqlite3` | Yes without FTS/MVCC/encryption; no once an FTS index exists (§8) | Partial |
| Encryption | Not required | Experimental AEGIS-256 / AES-256-GCM (§8) | Bonus, experimental |
| Maturity | Default backend for every installation | Pre-1.0, features we need are experimental, durability fixes in 0.8.0 (§9) | **Risk** |


## 3. DDL compatibility (`sql/store_v1.sql`, `sql/registry_v1.sql`)

The design DDL was run statement by statement (`probe ddl`; failures that only cascade from an
earlier failed `CREATE TABLE` are counted but are not separate gaps).

| Run | `store_v1.sql` (76 statements) | `registry_v1.sql` (6) |
| --- | --- | --- |
| SQLite 3.54.1 (baseline) | 76 OK | 6 OK |
| Turso 0.8.4, default flags | 37 OK | 3 OK |
| Turso 0.8.4 + `generated_columns`, `without_rowid`, `index_method` flags | 57 OK | 3 OK |
| Turso 0.9.0-pre.7, default flags | 57 OK | 3 OK |
| Turso 0.9.0-pre.7 + flags | 66 OK | 6 OK |
| Turso 0.8.4, adapted benchmark schema `sql/bench_turso.sql` | 42/42 OK | |

Root causes (each is one or more failing statements of the design DDL):

| # | Construct in our DDL | Tables affected | Turso 0.8.4 | 0.9.0-pre.7 | Adaptation |
| --- | --- | --- | --- | --- | --- |
| D1 | `WITHOUT ROWID` | `node_aliases`, `node_identities`, `predicates`, `source_chunks`, `mentions`, `links`, `self_report_stats`, `notes`, `exposures`; registry `identity_index`, `source_index`, `rule_index` (12 tables) | Refused without `--experimental-without-rowid`; with the flag **insert-only**: `UPDATE`, `DELETE`, UPSERT, secondary indexes and foreign keys are refused (probe features) | Same, except `STRICT, WITHOUT ROWID` now parses | Rowid tables with a composite `PRIMARY KEY` (an extra autoindex: more space and one more b-tree per write) |
| D2 | `STRICT, WITHOUT ROWID` | the same 12 tables | Syntax error even with the flag | Accepted with the flag | as D1 |
| D3 | Secondary index on a `WITHOUT ROWID` table | `node_aliases_node`, `node_identities_node`, `mentions_recent`, `mentions_salient`, `mentions_memory`, `links_in` | Refused | Refused | as D1 |
| D4 | `GENERATED ALWAYS AS (...) VIRTUAL` (`memories.class`) and the index `mem_class_time` on it | `memories` and all 15 of its indexes and 3 triggers fail by cascade | Needs `--experimental-generated-columns`; VIRTUAL only (STORED refused) | No flag needed; STORED accepted | Flag, or a plain column maintained by the writer |
| D5 | FTS5 virtual tables (`memory_fts`, `detail_fts`, `episode_fts` contentless with porter; `node_names` trigram) | 4 virtual tables | `no such module: fts5`; no virtual-table or loadable-extension API at all (COMPAT: `sqlite3_create_module`, `sqlite3_auto_extension` ❌) | Same | Turso's own `CREATE INDEX ... USING fts` (tantivy) on the base table, behind `--experimental-index-method` (§5) |
| D6 | sqlite-vec `vec0` (`vec_hot_<space>`, `vec_cold_<space>`) | 2 virtual tables per space | `no such module: vec0` | Same | Plain tables + `vector_distance_cos` scans (§6) |
| D7 | Triggers maintaining FTS5 | 3 (+ the "as for memory_fts" triggers) | Triggers themselves work (probe features) | Same | Not needed: the FTS index is maintained by the engine |

Everything else in the DDL is accepted as written: `STRICT` rowid tables, column and table `CHECK`s
(including the cross-column ones on `memories`), `REFERENCES ... ON DELETE CASCADE / SET NULL`
(including the self-reference `supersedes_rid`), 39 indexes of which 23 are partial, `DESC` index columns,
partial `UNIQUE` indexes (`mem_rule_key`, `jobs_once`, `core_memory`, `ops_idem`) and triggers.


## 4. SQL feature probes

Each probe runs on a fresh file (`probe features`; full outputs with values and error texts in
`out/probe_features_*.txt`). "no" for a PRAGMA means Turso accepted the statement silently and
returned nothing: the setting has no effect.

| Probe | SQLite 3.54.1 | Turso 0.8.4 | 0.8.4 + experimental flags | 0.9.0-pre.7 + flags |
| --- | --- | --- | --- | --- |
| CTE (non-recursive) | yes | yes | yes | yes |
| WITH RECURSIVE (counter) | yes | yes | yes | yes |
| WITH RECURSIVE (graph walk, depth 3) | yes | yes | yes | yes |
| Partial index used by a literal predicate (EQP) | yes | yes | yes | yes |
| Partial index NOT used when predicate is a bound value | yes | yes | yes | yes |
| Partial index with IS NOT NULL implied by equality (EQP) | yes | no | no | no |
| Same, with the IS NOT NULL spelled out in the query (EQP) | yes | yes | yes | yes |
| Expression index (lower(name)) used (EQP) | yes | yes | yes | yes |
| Covering index (EQP says COVERING) | yes | yes | yes | yes |
| DESC partial index serves ORDER BY ... DESC LIMIT (no temp b-tree) | yes | yes | yes | yes |
| IN list of 64 bound values uses the index | yes | yes | yes | yes |
| WITHOUT ROWID: create + insert + select | yes | no | yes | yes |
| WITHOUT ROWID: UPDATE | yes | no | no | no |
| WITHOUT ROWID: DELETE | yes | no | no | no |
| WITHOUT ROWID: secondary index | yes | no | no | no |
| WITHOUT ROWID: FOREIGN KEY ... ON DELETE CASCADE | yes | no | no | no |
| FOREIGN KEY ON DELETE CASCADE (rowid tables) | yes | yes | yes | yes |
| FOREIGN KEY ON DELETE SET NULL | yes | yes | yes | yes |
| FOREIGN KEY self-reference ON DELETE SET NULL | yes | yes | yes | yes |
| FOREIGN KEY violation refused | yes | yes | yes | yes |
| PRAGMA foreign_key_check | yes | no | no | yes |
| Triggers: AFTER INSERT ... WHEN, AFTER UPDATE OF, AFTER DELETE | yes | yes | yes | yes |
| UPSERT ON CONFLICT DO UPDATE with excluded | yes | yes | yes | yes |
| UPSERT against a partial unique index (jobs_once coalescing) | yes | yes | yes | yes |
| Partial UNIQUE index enforced | yes | yes | yes | yes |
| RETURNING on INSERT/UPDATE/DELETE | yes | yes | yes | yes |
| Generated column VIRTUAL + index on it | yes | no | yes | yes |
| Generated column STORED | yes | no | no | yes |
| CHECK constraint violation refused | yes | yes | yes | yes |
| Table CHECK across columns refused | yes | yes | yes | yes |
| STRICT refuses text in INTEGER column | yes | yes | yes | yes |
| STRICT, WITHOUT ROWID combined | yes | no | no | yes |
| JSON: json_extract, ->>, json_each, json_group_array | yes | yes | yes | yes |
| SAVEPOINT / ROLLBACK TO / RELEASE inside BEGIN | yes | yes | yes | yes |
| Window: row_number() OVER (PARTITION BY ...) for per-node limits | yes | yes | yes | yes |
| Row values for keyset pagination | yes | yes | yes | yes |
| INSERT OR IGNORE / OR REPLACE | yes | yes | yes | yes |
| UPDATE ... FROM | yes | yes | yes | yes |
| ALTER TABLE ADD / RENAME / DROP COLUMN | yes | yes | yes | yes |
| VACUUM INTO (online backup) | yes | yes | yes | yes |
| PRAGMA application_id / user_version round trip | yes | yes | yes | yes |
| PRAGMA integrity_check | yes | yes | yes | yes |
| PRAGMA quick_check | yes | yes | yes | yes |
| PRAGMA journal_mode = WAL | yes | yes | yes | yes |
| PRAGMA synchronous = NORMAL (reads back 1) | yes | yes | yes | yes |
| PRAGMA synchronous = FULL (reads back 2) | yes | yes | yes | yes |
| PRAGMA wal_autocheckpoint = 1000 | yes | no | no | yes |
| PRAGMA journal_size_limit = 67108864 | yes | no | no | no |
| PRAGMA mmap_size = 67108864 | yes | no | no | no |
| PRAGMA cache_size = -8192 | yes | yes | yes | yes |
| PRAGMA trusted_schema = OFF | yes | no | no | no |
| PRAGMA temp_store = MEMORY | yes | yes | yes | yes |
| PRAGMA busy_timeout = 5000 (read back) | yes | yes | yes | yes |
| PRAGMA query_only = 1 refuses writes | yes | yes | yes | yes |
| PRAGMA wal_checkpoint(TRUNCATE) | yes | yes | yes | yes |
| PRAGMA fullfsync / checkpoint_fullfsync read back (macOS durability; source: `F_FULLFSYNC` is used on Apple when `fullfsync` is on, no `checkpoint_fullfsync`) | yes | no | no | no |
| Virtual table module fts5 | yes | no | no | no |
| Virtual table module vec0 (sqlite-vec) | yes | no | no | no |
| Native vectors: vector32 / vector_distance_cos | yes (sqlite-vec functions) | yes | yes | yes |
| Native vectors: vector8 (int8) and vector1bit (Hamming) | yes (sqlite-vec functions) | yes | yes | yes |
| Native vector index (libSQL `libsql_vector_idx` / DiskANN) | n/a (vec0 is exact) | no | no | no |
| Turso FTS index (`CREATE INDEX ... USING fts`) | n/a (FTS5) | no (needs `index_method` flag) | yes | yes |

Notes:

- `WITH RECURSIVE` works in 0.8.4 although its `COMPAT.md` says "not yet supported" (fixed in the
  0.9 document). Our design does not need it (graph walks are bounded hops from the core).
- **Partial-index implication gap.** SQLite proves `subject_rid IS NOT NULL` from `subject_rid = ?`;
  Turso does not, so `mem_edges_out` / `mem_edges_in` (`WHERE subject_rid IS NOT NULL AND status IN (2,3,4)`)
  are skipped and the query **scans the table** unless the query repeats `subject_rid IS NOT NULL`
  (measured in §7: H5 without it is a full scan). Storage-port rule 7 would have to say "repeat
  every index predicate term literally", and the plan tests would catch regressions.
- **Planner gap for the design's lexical shape.** `SELECT ... FROM (FTS top-N subquery) f JOIN memories m ...`
  is planned as `SCAN memories AS m / SCAN f / QUERY INDEX METHOD fts`: a full scan of `memories`
  (one-off runs: 2.5 s for a rare term and 26 s for a frequent term at 100k; 35 s and **930 s** at 1M).
  A single-statement shape or two round trips avoid it.
- Generated columns: 0.9.0-pre.7 accepts VIRTUAL and STORED without a flag.
- Same-connection rule (COMPAT): a second write statement while one is still being stepped returns
  `SQLITE_BUSY`; a write statement reset half-way inside `BEGIN` makes the transaction
  rollback-only. Our writer lane steps each statement to completion, so this is compatible, but it
  must be a stated invariant of the Turso backend.


## 5. Lexical search

Turso has no FTS5. It has its own full-text index on **tantivy**, declared as an index on the base
table: `CREATE INDEX memory_fts ON memories USING fts (text, search_extra) [WITH (tokenizer=..., weights=...)]`,
queried with `fts_match(cols..., 'query')`, `fts_score(...)` (BM25) and `fts_highlight(...)`. It
is experimental and needs `--experimental-index-method` (and the `fts` cargo feature, on by
default). Evidence: `docs/fts.md`, manual "Full-Text Search (Experimental)", `core/index_method/fts/`,
`out/probe_fts_0.8.4.txt`, `out/probe_ftsload_0.8.4.txt`, `out/probe_ftsmerge_0.8.4.txt`.

| Need (design §6, §7.4, H16) | Turso 0.8.4 | Status |
| --- | --- | --- |
| BM25 ranking | `fts_score` (tantivy BM25, per-field weights). Wrapping it in an expression (`round(fts_score(...), 3)`) returned 0 in the probe; use the bare value | Supported |
| Porter stemming, `remove_diacritics` | Tokenizers: `default` (lowercase, split, 40-char limit), `raw`, `simple`, `whitespace`, `ngram`. No stemmer, no diacritics folding: `run` does not match "running", `cafe` does not match "café" (probe) | **Missing** (degrades recall; `meta.degraded: ["stemming"]`) |
| Contentless index keyed by `memories.rid`, covering superseded rows but not retired ones | The index is on the table itself (no external-content or contentless mode); partial FTS indexes are refused ("custom index module do not support partial indices"), so retired rows stay indexed and must be filtered in the join | Partial |
| Trigram fuzzy names (`node_names`) | `ngram` tokenizer (2-3 grams) on `nodes`; aliases need a second index on `node_aliases`; no BM25-free Jaccard, which the core computes anyway | Partial |
| Index maintained in the same transaction; read-after-write | Yes: an autocommit insert is found immediately; inside a transaction the writer sees its own rows (the docs say otherwise); `ROLLBACK` removes them; `UPDATE` and `DELETE` are reflected (probe) | Supported |
| Delete behaviour | Deletes write tombstone rows; segments with ≥ 50 % tombstones are rewritten by the auto-merge | Supported |
| Query syntax | tantivy QueryParser: default OR, `"phrase"`, `+term -term`, `field:term`, boosts. The documented `a AND NOT b` returned nothing, the documented `prefix*` returned nothing, an unbalanced quote is a parse error, and a token with punctuation (`billing/rounding.rs`, `foo-bar`) becomes a phrase query. The core's `LexQuery` builder would need a tantivy dialect with escaping | Partial |
| Write cost | **Every write statement publishes an immutable tantivy segment** ("Statement end always flushes whatever is buffered", `fts/mod.rs`). One-row `INSERT`s into an FTS-indexed table: **386 rows/s** (5,000 rows in one transaction, 13.0 s, load 1.47) against 164,084 rows/s without the index and 35,345 rows/s for SQLite FTS5 contentless + trigger; 500 rows per `INSERT` statement: 43,313 rows/s. 0.9.0-pre.7 is the same order: 580 rows/s one-row, 34,727 rows/s multi-row (the main branch still flushes at statement end). Disabling or raising the auto-merge (`PRAGMA fts_merge_threshold`, default 32) does not help the write (291-311 rows/s in all three settings, measured at load ~5) and makes queries 40× slower (30 ms vs 0.7 ms with 1,000 segments) | **Blocking** for our write path (§7) |
| Memory | A query keeps **every visible segment of the index resident** while it runs ("a cursor keeps every visible segment resident while it runs, however large the index is"), and each FTS index retains up to **192 MiB** of segment bytes between statements (`FTS_MAX_RETAINED_CACHE_BYTES`), per index per open database. Measured: +186 MiB RSS after the FTS queries on the 1M store (SQLite: +8 MiB) | **Risk** at 1M memories × hundreds of open stores |
| Planner | The design's "top 4×limit inside the FTS subquery, then join" is planned with `memories` as the outer full scan (above); a single statement `... WHERE fts_match(...) AND status IN (2,3,4) ... ORDER BY score DESC LIMIT 50` or two round trips work | Partial |
| File format | A database with an FTS index cannot be opened by SQLite at all ("malformed database schema (`__turso_internal_fts_dir_m_fts_key`) - near USING"); `DROP INDEX` restores it | Partial (lock-in while the index exists) |

Workaround if Turso FTS were not acceptable: keep lexical search outside the database (a tantivy or
in-core BM25 index per agent, rebuilt from `memories` like every derived index), which gives up the
"searchable when acknowledged in the same transaction" guarantee or needs our own WAL for it.

Measured (§7): a durable one-row acknowledgement costs 4.4 / 18.5 ms (p50 / p95) at 100k and
9.7 / 36.4 ms at 1M on Turso against 0.5-0.6 / 0.9-1.3 ms on SQLite FTS5; frequent-term top-50 in
two round trips is 3.6 ms p95 at 1M on Turso against 122 ms on FTS5; the first FTS query after
opening a 1M store costs 212-337 ms on Turso; the FTS queries of the 1M run grew the process by
186 MiB on Turso and 8 MiB on SQLite.


## 6. Vectors

| Need (design §6, §7.4, H17, H32) | Turso 0.8.4 | Status |
| --- | --- | --- |
| f32 vectors and cosine distance | `vector32(...)` / raw little-endian f32 blobs, `vector_distance_cos` (SIMD via simsimd), `_l2`, `_dot`, `_jaccard`; also f64, sparse f32 | Supported |
| int8 | `vector8` (min/max linear quantization, 1 byte per dimension + 8 bytes) | Supported |
| 1-bit codes, Hamming | `vector1bit`; `vector_distance_cos` on two 1-bit vectors returns the Hamming distance | Supported |
| Vector index (ANN, e.g. DiskANN) | None. The README lists vector indexing as roadmap; the only vector index method is `toy_vector_sparse_ivf` (sparse, experimental). `libsql_vector_idx(...)` is refused (probe) | **Missing** |
| Exact KNN | `SELECT rid, vector_distance_cos(embedding, ?1) AS d FROM vec_hot ORDER BY d LIMIT 50`: a full scan plus a sort of all rows (`SCAN vec_hot / USE SORTER FOR ORDER BY`) rather than a top-k heap | Partial (timings §7) |
| Filtering with an index | Not applicable (no vector index); filters apply to the scan. Same as sqlite-vec `vec0`, which is also exact | n/a |

Measured (§7): exact top-50 over 1M × 384 f32 in SQL takes 1.2 s p95 on Turso (narrow table) and
0.71 s on sqlite-vec `vec0`; binary codes + f32 rerank in SQL take ~415 ms on both; resident codes
scanned in the core + SQL rerank take 31 ms on both. At 100k: 114 ms, 75 ms, 39-52 ms and 3.7 ms.


## 7. Benchmarks

Tables generated by `python3 tables.py` from `out/bench_<engine>_<n>.json` (logs: `out/run_*.txt`).
p50 / p95 in milliseconds, warm, single thread. "Engine's best shape" means the design's H16 shape
on SQLite and the single-statement shape on Turso (the design shape is a full scan on Turso, §4).

### 7.1 100,000 memories (20k entities, 200k edges)

| Read (p50 / p95 ms) | Turso 0.8.4 | SQLite + FTS5 + sqlite-vec | Turso / SQLite (p95) |
| --- | --- | --- | --- |
| FTS, frequent term, top-50 + filter (engine's best shape) | 10.81 / 14.15 | 6.03 / 7.83 | 1.8× |
| FTS, rare term, top-50 + filter (engine's best shape) | 0.154 / 0.213 | 0.076 / 0.170 | 1.3× |
| FTS, frequent term, two round trips (top-200 rids, then fetch + filter) | 0.828 / 0.949 | 6.29 / 9.06 | 0.1× |
| FTS, rare term, two round trips | 0.157 / 0.226 | 0.064 / 0.099 | 2.3× |
| FTS frequent, after ~1,000 small commits | 10.59 / 14.88 | 7.13 / 10.58 | 1.4× |
| FTS rare, after ~1,000 small commits | 0.500 / 0.584 | 0.079 / 0.113 | 5.2× |
| Vector exact top-50, hot index (Turso: table scan; SQLite: vec0 f32) | 90.56 / 114 | 71.83 / 74.94 | 1.5× |
| Vector exact top-50, scan of memory_vectors (same SQL both) | 102 / 121 | 128 / 152 | 0.8× |
| Binary codes top-400 + f32 rerank top-50 | 27.16 / 39.39 | 39.15 / 51.56 | 0.8× |
| Core-resident binary codes: popcount scan in Rust top-400 + SQL rerank top-50 | 2.57 / 3.66 | 2.56 / 3.80 | 1.0× |
|   of which the in-memory popcount scan | 1.07 / 1.44 | 1.13 / 1.82 | 0.8× |
| Rerank 400 candidates by memory_vectors PK | 0.958 / 1.04 | 0.508 / 0.615 | 1.7× |
| Rerank 400 candidates by `space_id = 1 AND memory_rid IN (...)` | 280 / 280 | 0.854 / 1.15 | 243.8× |
| H1 entity by name_key | 0.005 / 0.006 | 0.002 / 0.003 | 2.6× |
| H2 entity by alias | 0.005 / 0.006 | 0.002 / 0.003 | 1.9× |
| H5 out-edges, subject + predicate | 0.008 / 0.021 | 0.004 / 0.011 | 1.9× |
| H5 for hub nodes | 0.019 / 0.023 | 0.006 / 0.009 | 2.6× |
| H6 in-edges, object + predicate | 0.008 / 0.021 | 0.003 / 0.007 | 2.9× |
| H5 written without explicit `subject_rid IS NOT NULL` | 8.14 / 8.30 | 0.003 / 0.006 | 1283.0× |
| H7 depth-2 expansion (≤ 64 nodes, IN lists) | 1.23 / 2.14 | 0.467 / 0.576 | 3.7× |
| H8 entity's recent mentions | 0.031 / 0.040 | 0.008 / 0.012 | 3.5× |
| H11 recent memories | 0.011 / 0.011 | 0.004 / 0.004 | 2.6× |
| Fetch 50 memories by rid | 0.177 / 0.244 | 0.111 / 0.174 | 1.4× |
| Binary path recall@50 vs exact | 1.000 | 1.000 | |

| Write / open / size | Turso 0.8.4 | SQLite + FTS5 + sqlite-vec | Turso / SQLite |
| --- | --- | --- | --- |
| Raw 4 KiB write + fsync on this disk, p50 / p95 ms | 0.222 / 0.275 | 0.201 / 0.338 | 0.8× |
| Single-row durable ack (memory + FTS + event; 1 txn; FULL), p50 / p95 ms | 4.36 / 18.52 | 0.554 / 1.34 | 13.8× |
| Single-row ack, synchronous = NORMAL, p50 / p95 ms | 4.29 / 23.17 | 0.118 / 0.392 | 59.2× |
| Group commit: 64 acks/txn, savepoint per op (design), acks/s | 173 | 4,936 | 0.04× |
| Group commit: 64 acks as one multi-row INSERT, acks/s | 2,317 | 9,202 | 0.3× |
| Pipeline commit (3 vector rows + mentions + UPDATE, 64/txn), ops/s | 2,509 | 3,709 | 0.7× |
| Bulk load, memories/s (100 rows per INSERT, + vectors + mentions) | 3,261 | 6,473 | 0.5× |
| Bulk load total, s (nodes + memories + edges) | 37.3 | 18.8 | 2.0× |
| File size after load + checkpoint, MB | 552 | 494 | 1.1× |
| Open + pragmas + schema check + close, p50 / p95 ms | 0.944 / 1.15 | 0.558 / 0.704 | 1.6× |
| Open + first FTS query (rare) + close, p50 / p95 ms | 22.16 / 26.43 | 0.771 / 0.900 | 29.4× |
| Open + first FTS query (frequent) + close, p50 / p95 ms | 35.69 / 41.59 | 7.84 / 13.23 | 3.1× |
| RSS growth: open one store / + one frequent FTS query, MiB | 2.0 / 2.8 | 0.1 / 3.5 | |
| Process RSS before → after the FTS section of the query phase (the 100k Turso run still holds load-phase memory), MiB | 133 → 125 | 55 → 65 | |

1-minute load average at the start of the timed sections: 1.28–1.49.

### 7.2 1,000,000 memories (100k entities, 2M edges)

| Read (p50 / p95 ms) | Turso 0.8.4 | SQLite + FTS5 + sqlite-vec | Turso / SQLite (p95) |
| --- | --- | --- | --- |
| FTS, frequent term, top-50 + filter (engine's best shape) | 142 / 188 | 85.45 / 125 | 1.5× |
| FTS, rare term, top-50 + filter (engine's best shape) | 1.41 / 1.67 | 0.368 / 0.463 | 3.6× |
| FTS, frequent term, two round trips (top-200 rids, then fetch + filter) | 2.91 / 3.56 | 87.08 / 122 | 0.03× |
| FTS, rare term, two round trips | 1.40 / 1.56 | 0.274 / 0.404 | 3.9× |
| FTS frequent, after ~1,000 small commits | 151 / 216 | 91.56 / 146 | 1.5× |
| FTS rare, after ~1,000 small commits | 1.18 / 1.31 | 0.221 / 0.283 | 4.6× |
| Vector exact top-50, hot index (Turso: table scan; SQLite: vec0 f32) | 1087 / 1227 | 653 / 714 | 1.7× |
| Vector exact top-50, scan of memory_vectors (same SQL both) | 1126 / 1187 | 1300 / 1437 | 0.8× |
| Binary codes top-400 + f32 rerank top-50 | 350 / 414 | 373 / 420 | 1.0× |
| Core-resident binary codes: popcount scan in Rust top-400 + SQL rerank top-50 | 29.40 / 30.98 | 27.68 / 30.89 | 1.0× |
|   of which the in-memory popcount scan | 26.18 / 27.92 | 24.77 / 27.77 | 1.0× |
| Rerank 400 candidates by memory_vectors PK | 0.940 / 1.37 | 0.901 / 0.962 | 1.4× |
| Rerank 400 candidates by `space_id = 1 AND memory_rid IN (...)` | 2758 / 2813 | 1.15 / 1.65 | 1705.3× |
| H1 entity by name_key | 0.004 / 0.005 | 0.002 / 0.007 | 0.7× |
| H2 entity by alias | 0.003 / 0.054 | 0.002 / 0.004 | 14.9× |
| H5 out-edges, subject + predicate | 0.008 / 0.017 | 0.005 / 0.011 | 1.5× |
| H5 for hub nodes | 0.015 / 0.019 | 0.007 / 0.011 | 1.6× |
| H6 in-edges, object + predicate | 0.008 / 0.017 | 0.005 / 0.011 | 1.5× |
| H5 written without explicit `subject_rid IS NOT NULL` | 91.93 / 105 | 0.004 / 0.011 | 9437.4× |
| H7 depth-2 expansion (≤ 64 nodes, IN lists) | 1.25 / 1.76 | 0.465 / 0.675 | 2.6× |
| H8 entity's recent mentions | 0.040 / 0.076 | 0.010 / 0.017 | 4.5× |
| H11 recent memories | 0.011 / 0.011 | 0.004 / 0.005 | 2.0× |
| Fetch 50 memories by rid | 0.264 / 0.365 | 0.167 / 0.209 | 1.7× |
| Binary path recall@50 vs exact | 0.648 | 0.649 | |

| Write / open / size | Turso 0.8.4 | SQLite + FTS5 + sqlite-vec | Turso / SQLite |
| --- | --- | --- | --- |
| Raw 4 KiB write + fsync on this disk, p50 / p95 ms | 0.237 / 0.331 | 0.171 / 0.218 | 1.5× |
| Single-row durable ack (memory + FTS + event; 1 txn; FULL), p50 / p95 ms | 9.75 / 36.40 | 0.489 / 0.899 | 40.5× |
| Single-row ack, synchronous = NORMAL, p50 / p95 ms | 22.53 / 33.73 | 0.136 / 0.584 | 57.7× |
| Group commit: 64 acks/txn, savepoint per op (design), acks/s | 65 | 5,325 | 0.01× |
| Group commit: 64 acks as one multi-row INSERT, acks/s | 1,840 | 7,296 | 0.3× |
| Pipeline commit (3 vector rows + mentions + UPDATE, 64/txn), ops/s | 1,877 | 2,620 | 0.7× |
| Bulk load, memories/s (100 rows per INSERT, + vectors + mentions) | 1,821 | 3,178 | 0.6× |
| Bulk load total, s (nodes + memories + edges) | 673.9 | 411.4 | 1.6× |
| File size after load + checkpoint, MB | 5467 | 4925 | 1.1× |
| Open + pragmas + schema check + close, p50 / p95 ms | 1.04 / 1.33 | 0.633 / 0.722 | 1.8× |
| Open + first FTS query (rare) + close, p50 / p95 ms | 212 / 244 | 1.62 / 1.72 | 141.7× |
| Open + first FTS query (frequent) + close, p50 / p95 ms | 337 / 388 | 83.01 / 127 | 3.1× |
| RSS growth: open one store / + one frequent FTS query, MiB | 2.0 / 6.1 | 0.1 / 1.5 | |
| Process RSS before → after the FTS section of the query phase, MiB | 61 → 247 | 52 → 60 | |

1-minute load average at the start of the timed sections: 1.35–1.49.

### 7.3 Many open stores, open cost, threads

256 stores of 1,000 memories each (copies of one file) opened and kept open in one process, then one
H1 + one FTS + one vector query on each (`bench --phases load,fleet --stores 256`):

| | Turso 0.8.4 | SQLite + FTS5 + sqlite-vec |
| --- | --- | --- |
| File size per store, MB | 6.0 | 5.4 |
| Open (open + pragmas + schema check), p50 / p95 ms | 1.78 / 3.16 | 0.535 / 0.784 |
| First H1 + FTS + vector query per store, p50 / p95 ms | 2.86 / 4.04 | 1.10 / 1.26 |
| RSS per open store after open, KiB | 2,287 | 347 |
| RSS per open store after one query of each kind, KiB | 4,931 | 3,063 |
| File descriptors per open store | 2.0 | 3.0 |

Thread scaling of point lookups, one connection per thread on one 50k-row table (`probe runtime`,
100,000 lookups per thread, load 1.39):

| Threads | Turso 0.8.4, lookups/s | SQLite, lookups/s |
| --- | --- | --- |
| 1 | 496,335 | 717,093 |
| 2 | 653,593 | 336,736 (reproducible dip, not investigated) |
| 4 | 785,691 | 1,361,764 |

Small databases (one table): creating one costs p50 2.0 ms, reopening + one query + closing p50
0.37 ms; 300 kept open add 2,214 KiB RSS and 2 file descriptors each (no `-shm` file: Turso keeps
the WAL index in memory).


### 7.4 What the numbers say

Against the budgets of storage §10.1 and architecture §8 (reference hardware is an 8-core laptop
with NVMe; this is a 4-vCPU VM, so absolute numbers are pessimistic for both engines):

1. **Point lookups and graph hops are fine on Turso.** H1/H2 ≤ 0.06 ms, H5/H6 ≤ 0.025 ms, H7
   depth 2 ≤ 2.2 ms, H8 ≤ 0.08 ms, H11 0.011 ms at both sizes: 1.5-4.5× slower than SQLite and
   10-100× inside the budgets. Two planner gaps turn them into scans: a partial index whose
   `IS NOT NULL` term is not repeated (H5: 8 ms at 100k, **105 ms at 1M**, a full scan), and
   `a = ? AND b IN (list)` on a composite index, where Turso seeks on `a` only (rerank through
   `UNIQUE(space_id, memory_rid)`: **2.8 s at 1M** against 1.7 ms on SQLite). Both are fixable in
   our SQL, and our plan tests would catch them, but they show that query shapes tuned for SQLite
   cannot be assumed to plan the same way.
2. **Lexical reads: Turso is better for frequent terms, worse for rare ones, and only in the right
   shape.** tantivy's top-k scoring returns the 50 best of 100k matching documents in **3.6 ms p95
   at 1M** (two round trips), where FTS5 ranks every match and needs **122-129 ms** (all three
   shapes), far over the 25 ms H16 budget. Rare terms cost Turso a fixed ~1-1.5 ms per query at 1M
   (assembling the searcher) against 0.3-0.5 ms. The single-statement shape with filters costs
   188 ms at 1M on Turso (it scores all matches before filtering) and the design's subquery-join
   shape is a full scan. So the FTS5 frequent-term result is a finding for the SQLite design too:
   H16 at 1M needs a cap on posting-list work (for example ranking only the newest N matches) or
   a different engine.
3. **Lexical writes are the blocker.** A durable single-row acknowledgement costs **4.4 ms p50 /
   18.5 ms p95 at 100k and 9.7 / 36.4 ms at 1M** on Turso against 0.5-0.6 / 0.9-1.3 ms on SQLite,
   with a 0.2-0.3 ms fsync on this disk: the time is CPU spent publishing one tantivy segment per
   statement (and the periodic merges behind the p95), so `synchronous = NORMAL` does not help
   (4.3 / 23.2 ms). The budget is ≤ 5 ms (100k) and ≤ 6 ms (1M) p95. Group commit as designed (a
   savepoint and an `INSERT` per acknowledgement, 64 per transaction) reaches **173 acks/s at 100k
   and 65 acks/s at 1M** against 4,936 and 5,325 on SQLite; the target is ≥ 2,000. Folding the 64
   acknowledgements into one multi-row `INSERT` gives 2,317 and 1,840 acks/s (SQLite 9,202 and
   7,296).
4. **Vectors: no index on either side, similar scan speed, neither meets the budget in SQL.** The
   same SQL scan of `memory_vectors` is as fast on Turso as on SQLite (1.19 s vs 1.44 s p95 at 1M);
   sqlite-vec's packed `vec0` f32 table is 1.5-1.7× faster than Turso's narrow table (75 vs 114 ms
   at 100k, 714 vs 1,227 ms at 1M); binary scans with an f32 rerank are 39-52 ms at 100k and
   ~415 ms at 1M on both. The H17 budget (15 ms at 100k, 40 ms at 1M) is met only by keeping the
   binary codes **in the core** (48 B per memory, 48 MB at 1M, loaded in ~1 s per open) and scanning
   them with popcount in Rust (single thread, scalar: 1.4 ms at 100k, 28 ms at 1M) before a
   primary-key rerank in SQL (1 ms): **3.7 ms and 31 ms p95**, identical on both engines. That
   option is backend-neutral and removes the need for a vector index in the database. Recall of the
   binary path (k' = 400) is a property of the synthetic clustered vectors (1.0 at 100k, 0.65 at
   1M on both engines), not of real embeddings.
5. **Opening is cheap, the first FTS query after opening is not.** Open + pragmas + schema check:
   0.9-1.0 ms on Turso, 0.6 ms on SQLite (budget 1-3 ms). The first FTS query after opening a store
   costs Turso **22-36 ms at 100k and 212-337 ms at 1M** (it loads the segment catalog and term
   dictionaries) against 0.8-8 ms and 1.6-83 ms (rare-frequent) on SQLite; the budget for the first
   request to a closed store is + 5 ms (100k) and + 10 ms (1M). With idle close after 10 minutes
   (§7.2 of the design) many agents would pay it again and again.
6. **Memory per open store.** Turso: 2.2-2.3 MiB per open store before any query against 0.35 MiB
   (256 open stores: ~585 MiB against ~89 MiB), 4.9 vs 3.1 MiB after one query of each kind on a
   1k-memory store, and **+186 MiB of process RSS after the FTS queries on the 1M store** against
   +8 MiB for SQLite (tantivy segments retained per FTS index, up to 192 MiB each by design). The
   design's 256 open stores and 512 MiB cache budget cannot hold large Turso stores with FTS.
7. **Load and size.** Turso loads 1.6-2× slower (3,261 vs 6,473 memories/s at 100k with 100 rows
   per `INSERT`; with one row per `INSERT` it would be ~400/s) and its files are ~11 % larger
   (552 vs 494 MB at 100k, 5.47 vs 4.93 GB at 1M).



## 8. Concurrency, durability and crash tests

| Need (design §7.1-7.3, §12-13) | Turso 0.8.4 | Status |
| --- | --- | --- |
| WAL | Default and only durable mode (rollback journals are "Not Needed"); WAL file format compatible with SQLite: `sqlite3` 3.45 read a copy taken with an un-checkpointed Turso WAL (probe interop) | Supported |
| `synchronous = FULL` per acknowledgement | Commit fsyncs the WAL (`CommitState::WaitSync`, `pager.rs`) | Supported |
| `synchronous = NORMAL` for background batches | Parsed (reads back 1; COMPAT says only OFF/FULL) and behaves like SQLite's WAL NORMAL: no fsync at commit, fsync at checkpoint (`pager.rs` syncs only when `sync_mode == Full`) | Supported (undocumented) |
| macOS `fullfsync`, `checkpoint_fullfsync` | `F_FULLFSYNC` is used on Apple platforms when `fullfsync` is on (`io/unix.rs`); no `checkpoint_fullfsync` | Partial |
| fsync failure | `data_sync_retry` is off by default and the engine **panics** on a failed WAL fsync ("fsync error (data_sync_retry=off)", `pager.rs`). One agent's disk error would take down the whole server unless every writer lane catches the panic and discards the store handle | Risk |
| Checkpointing | Automatic at a fixed 1,000 frames (`wal_autocheckpoint` ignored in 0.8.4, supported in 0.9), `wal_checkpoint(PASSIVE/TRUNCATE)` supported; `journal_size_limit` ignored. The WAL is not truncated when the last handle is dropped (218 KB and 1 MB left in the probes); our idle close already runs `wal_checkpoint(TRUNCATE)` | Partial |
| One writer, many readers | WAL snapshot isolation: a reader inside `BEGIN` keeps its snapshot while a writer commits; a second writer gets `database is locked` (probe runtime) | Supported |
| `BEGIN CONCURRENT` / MVCC | `PRAGMA journal_mode = mvcc`: row-level optimistic concurrency, write-write conflict detected (probe mvcc). 4 writer threads with 10-row transactions: 10,259 rows/s against 2,463 rows/s for one (0.8.4, measured at load ~5; 0.9.0-pre.7: 93,935 vs 41,345). Marked "not production ready"; an MVCC file is unreadable by `sqlite3` ("file is not a database"). Our writer lanes do not need it | Not needed (experimental) |
| Single process per file | The default IO takes an exclusive `flock` on the database: a second process gets "File is locked by another process" (probe runtime). Matches `store.lock`; the same path opened twice in one process shares one database | Supported |
| Online backup (`VACUUM INTO`) | Works, including a database with an FTS index (copy passes `integrity_check`, same FTS counts; probe misc). No `sqlite3_backup_*` API; plain `VACUUM` experimental | Supported |
| File-format compatibility | Plain tables, `STRICT`, partial indexes, `application_id`, `user_version`: `sqlite3` 3.45 and rusqlite read and write a Turso file and Turso reads it back, `integrity_check` ok both ways. Breaks with: an FTS index (SQLite cannot open the file until `DROP INDEX`), MVCC mode, encryption. A SQLite file with FTS5/vec0 tables opens in 0.8.4 (virtual tables invisible, `integrity_check` reports their pages "never used") and is **refused** by 0.9.0-pre.7 ("Virtual table module not found: fts5") | Partial |
| Encryption at rest | Experimental page-level AEGIS-256 or AES-256-GCM (`Builder::with_encryption`): no plaintext in db or WAL bytes, reopen without key "file is not a database", wrong key "Decryption failed for page=1", `sqlite3` cannot read it (probe encryption). Not production ready per the manual | Partial (not required today) |

### 8.1 Crash test (`kill -9` during a write loop)

`src/bin/crash.rs`: a child process writes transactions of 1 row (70 %), 2-20 rows (20 %) or
100-500 rows (10 %) into a memories table with an FTS index (Turso `USING fts`; SQLite contentless
FTS5 + trigger), one mention row per memory and one batch marker per transaction, with
`synchronous = FULL`, and prints an acknowledgement after each `COMMIT` returns. The parent sends
SIGKILL after a random 0.2-2.0 s, reopens the file and checks: `PRAGMA integrity_check`; every
acknowledged batch present; no partial batch (`max(rid)` equals the last batch marker and
`count(*) = max(rid)`); mentions equal memories; the FTS index agrees with the table (a token present
in every row matches `count(*)` rows) and finds the last acknowledged row's unique token. 50 kills
per engine on one growing file.

| | Turso 0.8.4 | SQLite 3.54.1 |
| --- | --- | --- |
| Kills / failures | **50 / 0** | 50 / 0 |
| Acknowledged transactions / rows at the end | 6,535 / 199,378 | 12,689 / 406,111 |
| Kills that landed after a commit but before its acknowledgement was read (row present, not acked: allowed) | 8 | 24 |
| WAL size found at reopen | 49 KB - 5.1 MB | 4.2 - 7.9 MB |
| Reopen + first query after a kill, p50 / p95 | 15.3 / 30.3 ms | 19.7 / 38.7 ms |
| `integrity_check` | `ok` 50 times | `ok` 50 times |
| FTS consistent with the table, last ack searchable | 50 times | 50 times |

Full logs: `out/crash_turso.txt`, `out/crash_sqlite.txt`. Limits: a process kill keeps the OS page
cache, so this validates WAL recovery, atomicity and FTS/table consistency, not fsync ordering under
power loss (Turso's own simulator added power-loss testing in 0.8.0).



## 9. Maturity

| Aspect | Evidence |
| --- | --- |
| Release status | Pre-1.0. README FAQ: "we have not yet reached 1.0 ... some features are explicitly marked experimental ... until we declare 1.0, we recommend ... keep independent backups." Production users named: Turso Cloud, Kin, Spice.ai |
| Experimental features we would need | FTS (manual: "Full-Text Search (Experimental)", `--experimental-index-method`), generated columns (0.8.4 flag), `WITHOUT ROWID` (flag, insert-only). Not needed but experimental: MVCC ("not production ready so do not use it for critical data"), encryption ("not production ready"), views, multi-process WAL |
| Known gaps (COMPAT.md 0.8.4) | No virtual-table or loadable-extension API (`sqlite3_create_module`, `sqlite3_auto_extension`, `load_extension` of SQLite `.so`), no FTS3/4/5, no backup API, no blob I/O, no `mmap_size`, `journal_size_limit`, `trusted_schema`, `wal_autocheckpoint` (0.9: yes), `foreign_key_check` (0.9: yes), `checkpoint_fullfsync`; partial window functions; text must be valid UTF-8 (invalid bytes become U+FFFD); no multi-process access with SQLite ("We don't support mixed SQLite and Turso in multi-process scenarios") |
| Licence | MIT (crate metadata and `LICENSE.md`); dependencies include tantivy (MIT), mimalloc (MIT), aegis (MIT) |
| Cadence (crates.io) | 0.7.0 2026-07-13, 0.7.1 07-22, 0.7.2 07-30, 0.8.0 09-28, 0.8.1 09-29, 0.8.2 10-06, 0.8.3 10-12, 0.8.4 11-20; 0.9.0-pre.1..7 from 10-15 to 12-01. A minor release every ~2.5 months with many pre-releases; 0.8.0 alone lists 565 changelog entries. Behaviour changes between minors are real: 0.9.0-pre.7 refuses to open a SQLite file that contains FTS5/vec0 tables, which 0.8.4 opens (probe interop) |
| Durability fixes in the current line | 0.8.0 changelog: "make committed WAL data survive a crash before the first checkpoint", "fsync WAL before checkpoint backfill for crash atomicity", "assert checkpoint backfill crash-atomicity (reveals a NORMAL-mode torn-recovery bug)", "Fix b-tree corruption with cells below minimum size", "return Corrupt instead of panicking on damaged pages". 0.8.4: "open a statement savepoint for UPDATEs that change the rowid", "collect DELETE rowids first when an FK action can fire". These are fixed, but they show that core durability paths were changing two months ago |
| Testing | Deterministic simulation, Antithesis, differential testing against SQLite, a power-loss simulator added in 0.8.0 (changelog) |
| Footprint | `turso 0.8.4` pulls 245 crates (tantivy, aegis, simsimd, mimalloc, ...) against 9 for `rusqlite` bundled. Its default `mimalloc` feature installs a `#[global_allocator]` for the whole process; a server that chooses its own allocator must build Turso with `default-features = false, features = ["fts"]` |


## 10. Risks

| # | Risk if Turso became the default now | Likelihood | Impact | Mitigation if adopted later |
| --- | --- | --- | --- | --- |
| R1 | Write throughput: one FTS segment per write statement caps per-row writes into `memories` at a few hundred per second per store (§5, §7), far below the ≥ 2,000 acks/s target and making the 5 ms ack budget depend on batching | certain (measured) | high | Multi-row `INSERT` per group commit (loses per-op savepoints), or an engine change to defer segment publication to commit |
| R2 | Experimental FTS: semantics (no stemming, no diacritics folding, query dialect), memory model (whole index resident per query, 192 MiB retained per index per database) and storage format may change between minors | high | high | Pin minor versions; conformance suite on lexical recall; budget RSS per open store |
| R3 | File-format lock-in: an FTS index makes the file unreadable by SQLite tools until it is dropped; MVCC and encryption likewise | certain | medium | Export/import (§14 of the storage doc) is already backend-neutral; `DROP INDEX` before handing a file to SQLite tools |
| R4 | Durability maturity: crash-before-first-checkpoint and checkpoint-atomicity fixes landed in 0.8.0 (Sept 2026); pre-1.0 | medium | high | Our 50-kill crash test passed (§8); require a power-loss test (e.g. LazyFS or the Turso simulator) before adoption |
| R5 | fsync failure panics the process by default | low | high | `PRAGMA data_sync_retry` or catching the panic per lane and discarding the store handle |
| R6 | Planner differences: partial indexes need every predicate term spelled out; subquery-join plans differ; plan tests must run against Turso | certain | medium | Plan tests per backend already exist in the design (storage §15); add Turso `EXPLAIN QUERY PLAN` fixtures |
| R7 | No vector index: exact scans only, with a full sort | certain | medium | Vector search over core-resident binary codes (§7), or wait for Turso's vector indexing |
| R8 | 2 MiB RSS per open database before any query | certain | medium | Lower `stores.max_open`, or a buffer-pool option upstream |
| R9 | Dependency weight (245 crates) and a library-chosen global allocator (mimalloc) | certain | low | `default-features = false` |
| R10 | Release churn: behaviour changes between minors (0.9 refuses SQLite files with FTS5/vec0 that 0.8.4 opens) | high | medium | Pin, upgrade deliberately behind the conformance suite |


## 11. Verdict and what would have to change

**(b) Turso later, behind the storage port; SQLite (rusqlite bundled + FTS5 + sqlite-vec) stays the
default now.** Not (a), because three of our core requirements fail on the current stable release:

1. **Lexical search at write time.** Turso has no FTS5; its own FTS is experimental, has no
   stemming or diacritics folding, cannot be contentless or partial, keeps whole indexes resident
   during queries, and publishes a tantivy segment per write statement, which caps one-row writes
   at a few hundred per second per store (§5, §7). Our ack path (one `INSERT` per `remember`, a
   savepoint per operation, the memory searchable when acknowledged) cannot meet its targets on it.
2. **Schema.** 12 of our tables are `WITHOUT ROWID` and need `UPDATE`, `DELETE`, secondary indexes
   and foreign keys, which Turso's experimental `WITHOUT ROWID` refuses; the generated `class`
   column needs a flag in 0.8.4 (§3).
3. **Maturity.** Pre-1.0; the features we would rely on (FTS, generated columns, `WITHOUT ROWID`)
   are experimental, core durability fixes landed in September 2026, and minor releases change
   behaviour (§9).

Not (c): the core engine works for us. Plain tables, indexes, triggers, UPSERT, `RETURNING`,
savepoints, JSON, FKs, WAL with `FULL`/`NORMAL`, snapshot readers, `VACUUM INTO` and the file
format behave like SQLite; point lookups and graph hops are within our budgets (§7); the crash test
passed (§8); and it brings things SQLite does not have (MVCC writers, page-level encryption,
native vector types, async I/O). The storage port already isolates the backend, so a Turso backend
can be added later without touching the core.

**What would have to change in our storage design to use Turso** (and what to watch upstream):

| Design element | Change for a Turso backend |
| --- | --- |
| `WITHOUT ROWID` tables (storage §7.4) | Rowid tables with composite `PRIMARY KEY`s (one extra b-tree each), until Turso's `WITHOUT ROWID` supports updates, deletes, secondary indexes and FKs |
| `memories.class` generated column | Keep with the 0.8 flag or 0.9; or a plain column written by the engine |
| `memory_fts`, `detail_fts`, `episode_fts` (FTS5 contentless + triggers) | `CREATE INDEX ... USING fts` on `memories`, `memory_details`, `episode_messages`; retired rows filtered in SQL; a tantivy query dialect in the core's `LexQuery` builder (escaping, `-term` for NOT); `meta.degraded: ["stemming"]` unless Turso adds a stemmer; the H16 shape rewritten as one statement or two round trips |
| `node_names` trigram | `ngram` FTS indexes on `nodes` and `node_aliases` |
| Writer lane and group commit (storage §7.3) | Batch the acknowledgements of a group into **one multi-row `INSERT`** per table (2,317 acks/s at 100k and 1,840 at 1M, against 173 and 65 with a statement and a savepoint per acknowledgement), validating each operation before the batch instead of relying on a savepoint per operation; or wait for an upstream change that publishes FTS segments at commit instead of at statement end |
| Hot vector index `vec_hot_<space>` / `vec_cold_<space>` (vec0) | Plain tables scanned with `vector_distance_cos`, or vector search moved into the core over **resident binary codes** (48 B per memory) with SQL rerank (§7), until Turso ships a vector index |
| Partial indexes and rule 7 (storage §5) | Every term of an index predicate (including `x IS NOT NULL`) repeated literally in the query; Turso `EXPLAIN QUERY PLAN` fixtures in the plan tests |
| Pragmas (storage §7.1, §7.2) | No `mmap_size`, `journal_size_limit`, `trusted_schema`; `wal_autocheckpoint` only from 0.9; `foreign_key_check` only from 0.9 (migration step of storage §13) |
| Store manager (storage §7.2) | Budget ~2 MiB RSS per open store plus resident FTS segments; lower `stores.max_open` or ask upstream for smaller per-database arenas |
| Error handling | Catch the fsync-failure panic per lane (or set `data_sync_retry`) |
| Interop and backups (storage §12, §13) | `VACUUM INTO` works; inspecting a store with `sqlite3` needs a Turso CLI once an FTS index exists |

**Re-evaluate when**: Turso reaches 1.0, or its FTS leaves experimental status with stemming and
commit-time segment publication, `WITHOUT ROWID` supports DML and indexes, and a vector index ships.
The spike harness (`bench`, `crash`, `probe ddl`) reruns against a new version by changing one line
in `Cargo.toml`.


## 12. Reproduction

Everything runs from `spikes/turso/` (a standalone Cargo project, not a workspace member;
`target/` and `data/` (all database files) are ignored by `spikes/turso/.gitignore`; `out/` holds
the raw text and JSON results).

```sh
cd spikes/turso
cargo build --release                       # turso =0.8.4, rusqlite =0.43.0 (bundled), sqlite-vec =0.1.9
apt-get install -y sqlite3                  # only for the interop checks (sqlite3 3.45.1 was used)

# Probes (features, DDL, FTS semantics, interop, encryption, MVCC, insert cost); outputs in out/
for s in runtime ddl features fts ftsload ftsmerge interop encryption mvcc misc; do
  ./target/release/probe $s > out/probe_${s}_0.8.4.txt 2>&1
done
# The same probes against 0.9.0-pre.7 (separate target dir)
CARGO_TARGET_DIR=target/next cargo build --release --no-default-features --features next --bin probe
for s in ddl features fts interop encryption mvcc; do
  ./target/next/release/probe $s data/probe-next > out/probe_${s}_0.9.0-pre.7.txt 2>&1
done

# Benchmarks, crash tests, fleet (each timed section waits for 1-min load < 1.5)
./run_all.sh                                # or the individual commands it lists:
./target/release/bench --engine turso  --n 100000 --rebuild    # phases: load,query,write,open
./target/release/bench --engine sqlite --n 100000 --rebuild
./target/release/crash --engine turso  --iters 50
./target/release/crash --engine sqlite --iters 50
./target/release/bench --engine turso  --n 1000 --rebuild --phases load,fleet --stores 256
./target/release/bench --engine sqlite --n 1000 --rebuild --phases load,fleet --stores 256
./target/release/bench --engine turso  --n 1000000 --rebuild
./target/release/bench --engine sqlite --n 1000000 --rebuild

python3 tables.py                           # the tables of §7 from out/bench_*.json
```

Files: `src/lib.rs` (engine shim, generator, stats, load gate), `src/bin/probe.rs`,
`src/bin/bench.rs`, `src/bin/crash.rs`, `sql/store_v1.sql` and `sql/registry_v1.sql` (verbatim
design DDL), `sql/bench_sqlite.sql`, `sql/bench_turso.sql`, `run_all.sh`, `tables.py`. Raw results:
`out/bench_<engine>_<n>.json` and `.log`, `out/run_*.txt`, `out/crash_*.txt`, `out/probe_*.txt`.

