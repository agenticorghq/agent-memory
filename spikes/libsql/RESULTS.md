# Spike S-8: libSQL vs SQLite for agent-memory stores

Status: results of 2026-12-02. Question: is **libSQL** (Turso's C fork of SQLite, crates
`libsql-rusqlite` / `libsql-ffi`; not the Rust rewrite measured in [S-3](../turso/RESULTS.md)) better or
faster than SQLite (rusqlite 0.43.0, bundled SQLite 3.54.1) for the store described in
[storage](../../docs/agent-memory-storage.md)? The expected outcome was parity on the relational and
FTS5 workloads; the possible win was libSQL's native vector index (`libsql_vector_idx`, DiskANN).

**Verdict: (c) keep SQLite; libSQL adds nothing we need.** Details in §10.

In one paragraph: libSQL 0.10.0 is SQLite 3.47.0 with additions. It ran the whole design DDL, every
pragma and every FTS5 option we use unchanged, produced the same query plans and byte-identical file
sizes, and survived 50 `kill -9` with its vector index consistent. On our workloads it performed like
SQLite 3.54.1 within this VM's noise, with one consistent exception that matters: frequent-term FTS5
ranking is 13–23 % slower (the query class that already misses its 1M budget); H8 is a few
microseconds faster and rare-term FTS5 differs by tens of microseconds either way. Its one
distinctive feature, the DiskANN vector index, loses to the design's core-resident binary codes on real
embeddings: at equal latency its recall is lower (0.773 against 0.977), and the setting that wins on
recall (`float8` neighbours, 0.994) needs 26.6 KB of disk per memory and 8–14 ms per vector insert,
which the writer lane cannot absorb. A vector index also makes stores fail `integrity_check` in stock
SQLite tools. The fork sits 25 upstream releases behind (no WAL-reset corruption fix, none of the
2025–2026 FTS5/FTS3/R-Tree CVE fixes), and its README now sends new projects to the Rust rewrite.

| Key number (p95 unless noted) | libSQL 0.10.0 (SQLite 3.47.0) | SQLite 3.54.1 | Budget |
| --- | --- | --- | --- |
| Design DDL accepted as written (S-3 snapshot / current docs) | 76 + 6 / 81 + 13 | 76 + 6 / 81 + 13 | all |
| Durable one-row ack, 100k / 1M (1M: libSQL's first, cold-cache run 9.0 ms, warm run 3.6 ms) | 2.5 / 6.3 ms | 2.2 / 3.8 ms | ≤ 5 / 6 ms |
| Group commit, 64 acks with a savepoint each, 100k / 1M | 4,296 / 1,499 acks/s | 4,411 / 1,690 acks/s | ≥ 2,000 acks/s |
| FTS5 frequent term top-50 (design H16 shape), 100k / 1M | 13.1 / 186 ms | 10.9 / 161 ms | ≤ 8 / 25 ms |
| FTS5 frequent-only window (AM-ADR-47), 1M | 6.5 ms | 5.8 ms | ≤ 25 ms |
| FTS5 rare term top-50, 1M | 0.55 ms | 0.44 ms | ≤ 25 ms |
| H5 one hop / H7 depth 2, 1M | 0.012 / 1.05 ms | 0.014 / 1.15 ms | ≤ 2 / 6 ms |
| Open + first FTS query (rare), 1M | 1.8 ms | 2.1 ms | + ≤ 10 ms |
| RSS per open store (256 open, after open / after one query of each kind) | 258 KiB / 3.3 MiB | 336 KiB / 3.3 MiB | (256 open) |
| Vector top-50 on 100k real embeddings: recall@50, p95 | `float1bit`: 0.773, 7.9 ms; `float8`: 0.994, 18.2 ms; `float1bit` + `search_l=1000`: 0.958, 184 ms | design codes k' = 400 / 800 / 1,600: 0.876 / 0.942 / 0.977 at 3.7 / 6.5 / 10.2 ms | ≥ 0.95 at ≤ 15 ms |
| Vector insert with the index, durable one row (p50 / p95) | `float1bit` 5.5 / 21.9 ms; `float8` 13.5 / 35.3 ms | no index: 0.67 / 1.54 ms | lane slice 5 ms |
| Vector rows per second in 64-row pipeline transactions | `float1bit` 166; `float8` 69 | 20,586 | ≥ 2,000 memories/s to encode |
| Index size per memory | `float1bit` 5.5 KB; `float8` 26.6 KB; default 80.7 KB | 48 B code column + 56 B in RAM | |
| `kill -9` during writes (with the vector index on libSQL): kills / failures | 50 / 0 | 50 / 0 | 0 failures |
| Upstream SQLite | 3.47.0 (2024-10-21) | 3.54.1 (2026-10-16) | |

## 1. Method and environment

| Item | Value |
| --- | --- |
| Machine | Intel Xeon @ 2.10 GHz, 4 vCPU (KVM guest), 15.7 GiB RAM, virtio disk (`/dev/vda`, ext4), Linux 6.18. Not the same VM instance as S-3 (2.30 GHz there); compare ratios within this report, not absolute numbers across reports |
| Toolchain | Rust 1.97.0 stable, release profile (`debug = 1`), gcc 13.3.0 for the C amalgamations |
| libSQL | `libsql-rusqlite = "=0.10.0"` (the synchronous rusqlite fork, released in lockstep with `libsql` 0.10.0 on 2026-10-13) over `libsql-ffi = "=0.10.0"`: **SQLite 3.47.0** (source id `2024-10-21 16:30:22 03a9703e…alt1`) + **libSQL 0.2.3**, read back at run time with `sqlite_version()` and `libsql_libversion()`. No tokio, no async runtime: the same synchronous API as rusqlite. Encryption build: feature `libsql-ffi/multiple-ciphers` (SQLite3MultipleCiphers 1.9.0) |
| Baseline | `rusqlite = "=0.43.0"` with `bundled` (libsqlite3-sys 0.40.0, **SQLite 3.54.1**). No sqlite-vec: the design dropped it (AM-ADR-48) |
| Crate trap | `libsql-rusqlite` **0.33.0** (2024-09-20, the highest version number) is *older* than 0.10.0: it depends on `libsql-ffi` 0.5, which bundles SQLite **3.45.1**. `cargo add libsql-rusqlite` picks 0.33.0. Pin `=0.10.0` |
| One engine per binary | Both crates compile a C library that exports the same `sqlite3_*` symbols, so they cannot be linked into one process (the linker would silently keep one copy). The harness is compiled twice from identical sources (`--features sqlite` / `--features libsql`, separate target dirs); every result file records the engine version the binary actually linked |
| Harness | S-3's harness, schema and workloads (`src/lib.rs` generator, `src/bin/bench.rs`, `src/bin/crash.rs`), with the Turso branches and the sqlite-vec `vec0` tables removed. The vector rerank fetches the f32 blobs by primary key and computes cosine in Rust, which is what the design must do without sqlite-vec |
| Schema | `sql/bench.sql` (S-3's benchmark schema minus `vec_hot`/`vec_bits`), identical on both engines; design DDL in `sql/store_v1.sql`, `sql/registry_v1.sql` (S-3 snapshots) and `sql/store_current.sql`, `sql/registry_current.sql` (extracted from storage §7.4/§7.5 today) |
| Data | S-3's deterministic generator (100k: 20k entities, 200k edges; 1M: 100k entities, 2M edges). Vector-index comparison: **real embeddings**, see §5 |
| Load gate | Every timed section waits for a 1-minute load < 1.5 (capped at 15 s, `SPIKE_MAX_WAIT_S`) and records the load it started at (`load1_before_*` in `out/*.json`). The machine was shared with S-5, S-6 and S-7 (an embedding job, a Postgres fleet, a LazyFS power-loss rig; one of their processes was OOM-killed at 17:29). For the first three hours the load stayed at 1.4–12.7; in the last hour the gate opened. **The parity tables use only the rounds measured with the gate open** (100k: r3, r4; 1M: reads r3, r4, writes w2, w3, opens w4, w5; loads 1.26–1.49, one 100k libSQL section at 10.75), each pair interleaved ABBA. The earlier, noisier rounds (r1, r2) are kept in `out/` and point the same way. The vector-index runs (§5) ran at loads 1.4–6.0 |
| Noise floor | Rows that do not depend on the engine show how noisy the VM was: in the busy rounds the raw 4 KiB fsync varied from 0.4 to 4.0 ms p50 between rounds (S-3: 0.2 ms) and the in-core popcount scan + rerank (pure Rust plus a primary-key fetch) varied 4× in p95; in the quiet rounds both stayed within ~10 %. Read ratios within ±10 % as "no difference" |

## 2. What libSQL is, in our terms

| Question | Answer |
| --- | --- |
| Engine | SQLite 3.47.0 (2024-10-21) plus libSQL's additions: native vector types and functions (`F32_BLOB`, `vector32`, `vector_distance_cos`, …), the DiskANN vector index (`libsql_vector_idx`, `vector_top_k`), WAL hooks for replication, `ALTER TABLE … ALTER COLUMN`, randomized rowid, WASM UDFs (off by default), optional encryption (SQLite3MultipleCiphers) |
| Rust API we would use | `libsql-rusqlite` 0.10.0: rusqlite's API (`Connection`, `prepare_cached`, `params_from_iter`, …). The harness compiles unchanged against both crates with one `use … as sq` |
| Alternative API | The `libsql` crate 0.10.0 is async (`async fn execute/query`); with default features it pulls 175 crates including tokio; with `default-features = false, features = ["core"]` 67 crates and no tokio, but still an async API to drive with a blocking executor. Not needed: the sync crate covers the embedded engine |
| Compile options | Effectively the same as libsqlite3-sys bundled (FTS3/FTS5, RTREE, STAT4, DBSTAT, JSON, API_ARMOR, DEFAULT_FOREIGN_KEYS, THREADSAFE=1, …); libSQL adds `ENABLE_MEMORY_MANAGEMENT`; 3.54.1 has a higher `MAX_FUNCTION_ARG` (1000 vs 127) and the new `MAX_SCHEMA` limit (`out/probe_features_*.txt`) |

## 3. Compatibility

### 3.1 Design DDL

`probe ddl`, statement by statement on a fresh file with `foreign_keys = ON`, then `integrity_check` and
`foreign_key_check` (`out/probe_ddl_*.txt`):

| DDL | SQLite 3.54.1 | libSQL (3.47.0) |
| --- | --- | --- |
| `store_v1.sql` (S-3 snapshot) | 76 / 76 | **76 / 76** |
| `registry_v1.sql` (S-3 snapshot) | 6 / 6 | **6 / 6** |
| `store_current.sql` (storage §7.4 today) | 81 / 81 | **81 / 81** |
| `registry_current.sql` (storage §7.5 today) | 13 / 13 | **13 / 13** |
| `bench.sql` | 43 / 43 | 43 / 43 |

Everything is accepted as written: `STRICT`, `STRICT, WITHOUT ROWID` with `UPDATE`/`DELETE`/secondary
indexes/FKs, generated `VIRTUAL` columns with an index, 23+ partial indexes, partial `UNIQUE`, triggers,
self-referencing FKs, FTS5 contentless tables. A store created by one engine has a byte-identical size
when created by the other (100k load: 330,588,160 bytes both).

### 3.2 SQL features, FTS5 options and pragmas

S-3's probe list (minus Turso-only items) plus the FTS5 options and pragmas the design relies on
(`probe features`, `out/probe_features_*.txt`). Every probe except libSQL's own vector functions has the
**same result on both engines**:

| Group | Probes | SQLite 3.54.1 | libSQL |
| --- | --- | --- | --- |
| Planner | partial index by literal predicate; `IS NOT NULL` implied by equality (H5/H6 shape); covering index; DESC partial index for `ORDER BY … DESC LIMIT`; composite seek `a = ? AND b IN (…)` | pass, same `EXPLAIN QUERY PLAN` text | pass, same plans |
| Integrity | `WITHOUT ROWID` with UPDATE/DELETE/secondary index/FK cascade; self-referencing FK SET NULL; `foreign_key_check`; triggers (INSERT … WHEN, UPDATE OF, DELETE); UPSERT on a partial unique index; `RETURNING`; generated VIRTUAL column + index; STRICT refusal; JSON (`->>`, `json_each`, `json_group_array`); savepoints; window functions; `UPDATE … FROM`; `ALTER TABLE` add/rename/drop column; `VACUUM INTO`; `application_id`/`user_version`; `integrity_check` | pass | pass |
| FTS5 (design §7.4, H4, H16, AM-ADR-47) | contentless + `contentless_delete = 1` + `porter unicode61 remove_diacritics 2` ("run" matches "running", "cafe" matches "café"); `trigram` substring match; `bm25()`, `rank`, `ORDER BY rowid DESC LIMIT` (the frequent-term window); `fts5vocab` row mode (term document counts) | pass | pass |
| Pragmas (design §7.1/§7.2) | `journal_mode = WAL`, `synchronous = FULL`/`NORMAL`, `foreign_keys`, `busy_timeout`, `trusted_schema = OFF`, `temp_store = MEMORY`, `wal_autocheckpoint = 1000`, `journal_size_limit`, `mmap_size`, `cache_size`, `fullfsync`, `checkpoint_fullfsync` (read back; they take effect on macOS only), `query_only`, `wal_checkpoint(TRUNCATE)` | all read back the set value | all read back the set value |
| Vectors | `vector32`/`vector_distance_cos`; `libsql_vector_idx` + `vector_top_k` | no such function | pass |
| Vectors in `STRICT` tables | `F32_BLOB(n)` column in a `STRICT` table | n/a | **refused** ("unknown datatype"); a `BLOB` column cannot carry the index either ("unexpected vector column type") |

### 3.3 Vector index semantics (`probe vector`, `out/probe_vector_libsql.txt`)

| Behaviour | Result |
| --- | --- |
| Schema objects | `CREATE INDEX i ON t(libsql_vector_idx(col, 'opt=value', …))` creates a regular table `i_shadow (index_key INTEGER PRIMARY KEY, data BLOB)` (one row = one graph node of fixed block size) plus an index on it, and a `libsql_vector_meta_shadow` table with the options. The index is ordinary b-tree data in the same file and the same WAL |
| Transactions | Maintained in the writer's transaction: `ROLLBACK` and `ROLLBACK TO` a savepoint remove the entry; `UPDATE` moves it; `DELETE` removes it (graph edges to deleted nodes stay as "zombie" edges that search skips, per the source); `NULL` vectors are allowed and not indexed; a wrong dimension is refused |
| Options accepted | `metric=cosine|l2`, `compress_neighbors=float1bit|float8|float16|floatb16|float32`, `max_neighbors`, `alpha`, `search_l`, `insert_l` (all fixed at `CREATE INDEX`; `search_l` cannot be changed per query). `float1bit` needs `metric=cosine`. Column types `F32_BLOB`, `F64_BLOB`, `F16_BLOB`, `FB16_BLOB`, `F8_BLOB`, `F1BIT_BLOB` |
| Defaults (`sqlite3.c`, `diskAnnCreateIndex`) | `max_neighbors` = min(3·(⌊√D⌋+1), 50 × node size / edge size + 1): **51** for 384-dim f32 with f32 neighbours, 60 with compressed neighbours; `search_l` 200, `insert_l` 70, `alpha` 1.2. Block per row = node vector + max_neighbors × (neighbour vector + 16 B): **80.7 KB per row by default for 384-dim f32** ("50× of the disk size increase is the current upper bound", source comment) |
| Filters | `vector_top_k(idx, q, k)` returns k rowids; any `WHERE` (status, tier, space) must be applied after the join, so filtered queries need oversampling, as FTS5 does |
| Restrictions | Not on `STRICT` tables (above); table must have a rowid or a single-column primary key (docs). A partial index (`… WHERE tier = 0`; whether the `WHERE` is honoured was not checked) and an index on a `WITHOUT ROWID` table with an integer primary key were accepted |
| Search entry point | Each search starts from a **random** node (`diskAnnSelectRandomShadowRow`), so results and recall vary slightly between identical queries |

### 3.4 File interoperability

`probe interop-make` / `interop-check` with each binary and the `sqlite3` 3.45.1 CLI (`out/probe_interop.txt`):

| File written by | Opened by | Result |
| --- | --- | --- |
| SQLite 3.54.1 (design DDL, FTS5, data) | libSQL 3.47.0 | `integrity_check` ok; FTS5 (porter, trigram) queries and trigger-maintained inserts work |
| libSQL, **no vector index** | SQLite 3.54.1, `sqlite3` 3.45.1 CLI | `integrity_check` ok, reads, writes, `VACUUM` all fine. Vector columns are plain blobs |
| libSQL **with a vector index** | SQLite 3.54.1 | Opens; non-vector tables read and write normally. **`PRAGMA integrity_check` fails** ("unknown function: libsql_vector_idx()"); every `INSERT`/`UPDATE`/`DELETE` on the indexed table fails the same way; `vector_top_k` does not exist |
| libSQL with a vector index | `sqlite3` 3.45.1 CLI | Same: `integrity_check`, writes to the indexed table and `VACUUM` fail; `.dump` works and emits the `CREATE INDEX … libsql_vector_idx` statement |
| libSQL with a vector index, after `DROP INDEX` in **SQLite** | anything | `DROP INDEX` succeeds but leaves `<idx>_shadow` and `libsql_vector_meta_shadow` behind as ordinary tables (dead weight; 546 MB per 100k rows with the setting of §5) |
| libSQL with a vector index, after `DROP INDEX` in **libSQL** | SQLite, `sqlite3` CLI | Clean: the shadow table goes with the index (`libsql_vector_meta_shadow` stays); full interop |

So the file format stays SQLite's, but **a vector index makes the file libSQL-only** for integrity
checks and for writes to that table, which breaks the design's "inspect any store with `sqlite3`"
and `integrity_check` from stock tools (storage §12, §13).

## 4. Parity benchmarks

Same workloads as S-3 (§7 there), same SQL on both engines. The 100k stores were built per engine;
the 1M store was built once by SQLite and then measured by both engines on the same file. p50 / p95 in
ms, warm, single thread; "libSQL / SQLite" gives the p50 and p95 ratios (below 1 = libSQL faster).

### 4.1 100,000 memories (20k entities, 200k edges)

| Read, p50 / p95 ms | SQLite 3.54.1 | libSQL (SQLite 3.47.0) | libSQL / SQLite, p50 · p95 |
| --- | --- | --- | --- |
| FTS5 frequent term, top-50, design H16 shape | 8.08 / 10.9 | 9.25 / 13.1 | 1.15× · 1.21× |
| FTS5 rare term, top-50, design H16 shape | 0.138 / 0.200 | 0.096 / 0.150 | 0.69× · 0.75× |
| FTS5 frequent, two round trips | 8.00 / 11.2 | 9.83 / 14.8 | 1.23× · 1.32× |
| FTS5 rare, two round trips | 0.108 / 0.152 | 0.076 / 0.111 | 0.70× · 0.73× |
| FTS5 frequent-only window (AM-ADR-47: newest 2,000 + bm25) | 1.42 / 2.00 | 1.59 / 1.91 | 1.12× · 0.96× |
| FTS5 frequent after ~1,000 small commits | 8.39 / 11.4 | 9.76 / 13.5 | 1.16× · 1.19× |
| Core binary codes top-400 + PK rerank (cosine in the core) | 2.95 / 3.84 | 3.16 / 3.98 | 1.07× · 1.04× |
|   of which: PK fetch of 400 vectors + rerank | 0.637 / 0.755 | 0.656 / 0.941 | 1.03× · 1.25× |
| H1 entity by name_key | 0.002 / 0.003 | 0.002 / 0.003 | 1.01× · 0.96× |
| H2 entity by alias | 0.002 / 0.003 | 0.002 / 0.003 | 1.01× · 1.01× |
| H5 one hop, out-edges + predicate | 0.004 / 0.571 | 0.005 / 0.066 | 1.19× · 0.12× |
| H5 for hub nodes | 0.010 / 0.593 | 0.010 / 0.074 | 0.97× · 0.13× |
| H6 one hop, in-edges + predicate | 0.004 / 0.570 | 0.004 / 0.078 | 1.12× · 0.14× |
| H7 depth 2 (≤ 64 nodes, IN lists) | 0.830 / 2.64 | 0.964 / 2.00 | 1.16× · 0.76× |
| H8 entity's recent mentions | 0.010 / 0.016 | 0.004 / 0.008 | 0.40× · 0.47× |
| H11 recent memories | 0.006 / 0.007 | 0.006 / 0.006 | 1.00× · 0.91× |
| Fetch 50 memories by rid | 0.344 / 4.63 | 0.278 / 2.06 | 0.81× · 0.45× |


Write and open rows: the same rounds r3 and r4.

| Write / open, p50 / p95 ms unless noted | SQLite 3.54.1 | libSQL (SQLite 3.47.0) | libSQL / SQLite |
| --- | --- | --- | --- |
| Raw 4 KiB write + fsync on this disk | 0.486 / 0.808 | 0.578 / 1.21 | 1.19× · 1.50× |
| Durable one-row ack (memory + FTS5 + event, 1 txn, FULL) | 1.04 / 2.23 | 1.00 / 2.51 | 0.97× · 1.12× |
| One-row ack, synchronous = NORMAL | 0.156 / 0.840 | 0.195 / 1.05 | 1.25× · 1.25× |
| Open + pragmas + schema check + close | 0.488 / 0.708 | 0.563 / 0.736 | 1.15× · 1.04× |
| Open + first FTS query (rare) + close | 1.00 / 1.25 | 0.962 / 1.17 | 0.96× · 0.93× |
| Open + first FTS query (frequent) + close | 10.5 / 13.0 | 12.1 / 16.6 | 1.15× · 1.27× |
| Group commit, 64 acks/txn, savepoint per op, acks/s | 4,411 | 4,296 | 0.97× |
| Pipeline commit (vector + code row, mentions, UPDATE; 64/txn), ops/s | 3,097 | 3,070 | 0.99× |
| RSS growth: open one store (cache_size 2 MiB), KiB | 96.0 | 96.0 | 1.00× |
| RSS growth: + one frequent FTS query, KiB | 5,196 | 5,196 | 1.00× |

1-minute load at the start of the timed sections: 1.39–10.75 (median 1.46).

The H5/H6 and fetch-50 p95 ratios at 100k come from one SQLite round (r3) with a ~1 ms and ~9 ms tail;
in r4 both engines had H5 p95 0.010–0.013 ms and fetch-50 p95 0.21 ms.

Per-engine bulk load at 100k (r0, load ~9): SQLite 4,293 memories/s (29.3 s in all), libSQL 3,993
memories/s (32.2 s); identical files (330,588,160 bytes). The first two rounds (r1, r2, loads 1.4–10.6)
point the same way with 2–5× wider spreads; they are kept in `out/bench_*_100000_r1.json` and `_r2.json`.

### 4.2 1,000,000 memories (100k entities, 2M edges), one file, both engines

<!-- P1M:start -->
| Read, p50 / p95 ms | SQLite 3.54.1 | libSQL (SQLite 3.47.0) | libSQL / SQLite, p50 · p95 |
| --- | --- | --- | --- |
| FTS5 frequent term, top-50, design H16 shape | 113 / 161 | 128 / 186 | 1.13× · 1.15× |
| FTS5 rare term, top-50, design H16 shape | 0.341 / 0.438 | 0.426 / 0.549 | 1.25× · 1.25× |
| FTS5 frequent, two round trips | 112 / 162 | 129 / 184 | 1.15× · 1.14× |
| FTS5 rare, two round trips | 0.378 / 0.484 | 0.310 / 0.491 | 0.82× · 1.02× |
| FTS5 frequent-only window (AM-ADR-47: newest 2,000 + bm25) | 4.38 / 5.83 | 3.90 / 6.52 | 0.89× · 1.12× |
| Core binary codes top-400 + PK rerank (cosine in the core) | 27.4 / 32.1 | 28.4 / 32.9 | 1.04× · 1.03× |
|   of which: PK fetch of 400 vectors + rerank | 1.05 / 1.16 | 0.917 / 1.08 | 0.87× · 0.93× |
| H1 entity by name_key | 0.002 / 0.007 | 0.002 / 0.007 | 0.89× · 0.95× |
| H2 entity by alias | 0.002 / 0.005 | 0.002 / 0.004 | 0.83× · 0.98× |
| H5 one hop, out-edges + predicate | 0.006 / 0.014 | 0.006 / 0.012 | 0.89× · 0.91× |
| H5 for hub nodes | 0.010 / 0.014 | 0.008 / 0.013 | 0.82× · 0.94× |
| H6 one hop, in-edges + predicate | 0.006 / 0.014 | 0.006 / 0.013 | 0.94× · 0.90× |
| H7 depth 2 (≤ 64 nodes, IN lists) | 0.753 / 1.15 | 0.729 / 1.05 | 0.97× · 0.92× |
| H8 entity's recent mentions | 0.016 / 0.023 | 0.007 / 0.012 | 0.45× · 0.51× |
| H11 recent memories | 0.007 / 0.010 | 0.006 / 0.008 | 0.81× · 0.81× |
| Fetch 50 memories by rid | 0.238 / 0.331 | 0.251 / 0.318 | 1.05× · 0.96× |


Write rows: the write-only rounds w2 and w3; open rows: the open-only rounds w4 and w5 (both ABBA, 1-minute load 1.26–1.49).

| Write / open, p50 / p95 ms unless noted | SQLite 3.54.1 | libSQL (SQLite 3.47.0) | libSQL / SQLite |
| --- | --- | --- | --- |
| Raw 4 KiB write + fsync on this disk | 0.505 / 0.981 | 0.552 / 0.949 | 1.09× · 0.97× |
| Durable one-row ack (memory + FTS5 + event, 1 txn, FULL) | 1.35 / 3.80 | 1.73 / 6.29 | 1.28× · 1.65× |
| One-row ack, synchronous = NORMAL | 0.356 / 2.98 | 0.756 / 3.90 | 2.12× · 1.31× |
| Open + pragmas + schema check + close | 0.553 / 0.744 | 0.480 / 0.603 | 0.87× · 0.81× |
| Open + first FTS query (rare) + close | 1.74 / 2.08 | 1.69 / 1.79 | 0.97× · 0.86× |
| Open + first FTS query (frequent) + close | 103 / 140 | 119 / 153 | 1.16× · 1.09× |
| Group commit, 64 acks/txn, savepoint per op, acks/s | 1,690 | 1,499 | 0.89× |
| Pipeline commit (vector + code row, mentions, UPDATE; 64/txn), ops/s | 1,582 | 1,275 | 0.81× |
<!-- P1M:end -->

The 1M file was loaded once, by SQLite: 2,340 memories/s, 427 s for memories and 150 s for 2M edges
(582 s in all, 3.29 GB). The first 1M rounds (r1, r2) ran at loads of 2.4–12.7 while another spike's
process was being OOM-killed; their I/O-bound rows varied up to 50× between rounds of the *same*
engine (fetch-50 by rid: SQLite 0.27 and 5.6 ms p50, libSQL 14.7 and 17.6 ms; H5 p95 up to 21 ms) and
are not used here (`out/bench_*_1000000_r1.json`, `_r2.json`). In the write rows the page cache warmed
up across the four back-to-back runs (group commit 558 → 1,373 → 2,006 → 2,440 acks/s in run order
libSQL, SQLite, SQLite, libSQL), so the ABBA mean is the comparison.

### 4.3 Many open stores

256 copies of a 1,000-memory store (3.7 MB each) opened and kept open in one process, then one H1 +
one FTS5 + one 64-row vector fetch on each (`bench --phases load,fleet --stores 256`, `out/run_*_fleet.txt`):

| | SQLite 3.54.1 | libSQL (3.47.0) |
| --- | --- | --- |
| Open + pragmas + schema check, p50 / p95 ms | 0.681 / 1.14 | 0.687 / 1.09 |
| First H1 + FTS5 + vector fetch per store, p50 / p95 ms | 0.710 / 1.85 | 0.594 / 0.714 |
| RSS per open store after open | 336 KiB | 258 KiB |
| RSS per open store after one query of each kind (`cache_size` 2 MiB) | 3,338 KiB | 3,258 KiB |
| File descriptors per open store (db, WAL, shm) | 3.0 | 3.0 |

### 4.4 What the numbers say

1. **Parity on everything but frequent-term ranking.** Point lookups (H1, H2, H11), graph hops (H5,
   H6, H7), fetches by primary key, the in-core vector path, opens, durable acknowledgements, group
   commit and pipeline commits are equal within the noise at both sizes, with the same query plans
   (`plans` in every `out/bench_*.json`). RSS per open store is the same (96 KiB after open, 5.2 MiB after
   a frequent-term FTS query with a 2 MiB cache at 100k; 258 against 336 KiB after open in the
   256-store fleet, 3.3 MiB after one query of each kind for both).
2. **Frequent-term FTS5 is slower on libSQL**: +15 % p50 for the design shape and +23 % for two round
   trips at 100k, +13–15 % at 1M (128 against 113 ms p50), and +15 % for open + first frequent query.
   That is the one lexical shape that already misses its budget at 1M on both engines (H16 ≤ 25 ms:
   113–129 ms p50 here, 122 ms p95 in S-3); the AM-ADR-47 window shape fixes it on both (newest 2,000
   matches + bm25: 1.4–1.6 ms at 100k and **3.9–4.4 ms p50 / 5.8–6.5 ms p95 at 1M**, well within 25 ms;
   S-3 had not measured that shape).
3. **Small wins for libSQL**: H8 (an entity's recent mentions) 0.004–0.007 ms against 0.010–0.016 ms
   p50 in every round, with the same covering-index plan; rare-term FTS5 0.096 against 0.138 ms at 100k
   but mixed at 1M (0.43 against 0.34 ms in the design shape, 0.31 against 0.38 ms in two round trips).
   Microseconds, far inside every budget.
4. **Budgets.** On this VM both engines meet the acknowledgement budget (≤ 5 / 6 ms p95: 2.2–2.5 ms at
   100k; 3.8 and 6.3 ms at 1M where the libSQL round ran first on a cold cache) and the ≥ 2,000 acks/s
   group-commit target at 100k (4,296–4,411), and at 1M reach 1,499–1,690 acks/s as ABBA means (2,006–2,440 in the warm-cache
   runs; S-3 measured 5,325 on a VM whose fsync took 0.2 ms instead of 0.5 ms). Neither result
   separates the engines.

## 5. The native vector index against core-resident binary codes

### 5.1 Setup

| Item | Value |
| --- | --- |
| Vectors | **Real embeddings.** Corpus: the 100,000 Simple English Wikipedia sentences of S-6's 100k store (`spikes/search-scale/data/wiki/corpus_100k.jsonl`, mean 24 tokens), embedded here with granite-embedding-97m-multilingual-r2 (ONNX f32, CLS pooling, L2-normalised, no prefix: the S-2/S-6 pipeline, `py/embed.py` run with `spikes/embed-candle`'s venv and model; 1,326 s on 4 threads). S-6's own corpus embeddings were not ready (its embedding jobs were paused during this spike); this script reproduces S-6's 1,000 wiki query vectors at cosine 1.000000 (200 checked). Queries: S-6's 1,000 wiki query vectors (`data/wiki/queries.f32`). Ground truth: exact cosine top-50 by brute force in Rust |
| Table | `mv (rid INTEGER PRIMARY KEY, vec F32_BLOB(384), code BLOB NOT NULL)`, not `STRICT` (the index refuses `STRICT`); `code` is the 48-byte sign code of AM-ADR-48 |
| Index build | `CREATE INDEX mv_idx ON mv(libsql_vector_idx(vec, <options>))` on the empty table, then 100,000 rows inserted 1,000 per transaction (`synchronous = FULL`), timed per 10,000 rows. The same file and connection serve both search paths |
| libSQL queries | `SELECT id FROM vector_top_k('mv_idx', ?1, k)`; for k = 100 and 200 the candidates are reranked exactly by primary key (cosine in the core) |
| Design path | The `code` column loaded into memory once (5.6 MB for 100k: 48 B code + 8 B rid), popcount scan for the top k' = 400 / 800 / 1,600, then the f32 vectors fetched by primary key and reranked in the core, exactly as storage §10.3 specifies |
| Settings | `cache_size = -32768` (32 MiB), `mmap_size = 64 MiB`, WAL, `synchronous = FULL`; 1,000 queries per configuration, single thread |
| Variants | libSQL's default for 384-dim f32 (`compress_neighbors` = the column type, `max_neighbors` = 51) costs **80.7 KB of index per row** (8 GB per 100k rows) and was measured only at 10k rows (synthetic vectors): 15.9 ms per inserted row, recall@50 0.993, 41 ms p50 per durable one-row insert (`out/vec_smoke_10k_synthetic/`). The 100k runs use the two documented compressions: `compress_neighbors=float1bit` (5.5 KB/row) and `compress_neighbors=float8` (26.6 KB/row), both with the default `max_neighbors` (60), `search_l` 200, `insert_l` 70, `alpha` 1.2, plus `float1bit` with `search_l=1000` |

### 5.2 Results at 100,000 real embeddings

| Path | recall@50 | query p50 / p95 ms | build (100k rows) | index on disk | durable one-row insert p50 / p95 ms | 64 inserts per txn: rows/s (per row p50 / p95 ms) | RAM |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **Design: core codes, popcount top-400 + PK rerank** | 0.876 | 2.74 / 3.67 | codes loaded in 120 ms | `code` column, 48 B/row | 0.67 / 1.54 | 20,586 (0.006 / 0.013) | 5.6 MB resident (56 B/row) |
| **Design: core codes, popcount top-800 + PK rerank** | 0.942 | 5.15 / 6.47 | codes loaded in 120 ms | `code` column, 48 B/row | 0.67 / 1.54 | 20,586 (0.006 / 0.013) | 5.6 MB resident (56 B/row) |
| **Design: core codes, popcount top-1600 + PK rerank** | 0.977 | 8.20 / 10.17 | codes loaded in 120 ms | `code` column, 48 B/row | 0.67 / 1.54 | 20,586 (0.006 / 0.013) | 5.6 MB resident (56 B/row) |
| libSQL `float1bit` neighbours (search_l 200) | 0.773 | 6.18 / 7.86 | 388 s (2.5 → 4.6 ms/row) | 546 MB (5.5 KB/row) | 5.54 / 21.92 | 166 (3.43 / 5.12) | page cache (≤ cache_size + mmap) |
| libSQL `float1bit` neighbours (search_l 200), k = 200 + rerank | 0.773 | 8.52 / 13.94 |  |  |  |  |  |
| libSQL `float1bit`, `search_l=1000` | 0.958 | 135.18 / 183.52 | 452 s (2.7 → 5.2 ms/row) | 546 MB (5.5 KB/row) | 5.52 / 24.80 | 176 (3.28 / 4.73) | page cache (≤ cache_size + mmap) |
| libSQL `float8` neighbours | 0.994 | 9.43 / 18.18 | 995 s (5.2 → 16.8 ms/row) | 2,663 MB (26.6 KB/row) | 13.47 / 35.26 | 69 (8.35 / 12.07) | page cache (≤ cache_size + mmap) |

1-minute load at the start of the timed sections: 1.4–6.0. Raw outputs: `out/vec_libsql_*_100000_wiki*.json`,
`out/run_vec_*.txt`. "k = 200 + rerank" asks `vector_top_k` for 200 candidates and reranks them exactly
by primary key; it does not help, because the search itself (bounded by `search_l`) never visits the
missing neighbours.

**Projection to 1M (not built).** The `float1bit` index grows by about 0.6 ms per inserted row each time
the table doubles (2.5 ms/row at 10k, 3.6 at 40k, 4.6 at 100k), so a 1M build would take about 1.5 h
at ~5–7 ms/row *if* the 5.5 GB index stayed in the OS page cache, and longer once it does not (this
VM had ~5 GB of available memory and ~5–12 GB of free disk shared with three other spikes; the 1M
table and index alone need ~7 GB). The 1M index was therefore not built; the claims below rest on the
100k measurements and the trend. `float8` at 1M would need ~27 GB of index; libSQL's default ~81 GB.

### 5.3 What the numbers say

1. **Recall at equal latency: the design's binary codes win.** With the only compression whose disk cost
   is tolerable (`float1bit`, 5.5 KB/row), `vector_top_k(50)` reaches recall@50 **0.773** at 7.9 ms p95.
   The core path reaches 0.876 at 3.7 ms (k' = 400), 0.942 at 6.5 ms (k' = 800) and **0.977 at 10.2 ms**
   (k' = 1,600), the last inside the 15 ms H17 budget at 100k. Raising `search_l` to 1,000 lifts the
   index to 0.958 but costs **135 / 184 ms** (p50 / p95), 12× over budget.
2. **The best recall is libSQL's, at a price we cannot pay.** `float8` neighbours give **0.994** at
   9.4 / 18.2 ms (k = 100 + rerank: 12.8 ms p95), better than the core path's 0.977 at similar latency.
   But the index is **26.6 KB per row** (2.7 GB per 100k memories, ~27 GB at 1M, against 48 B per row of
   codes), and every insert costs 13.5 ms p50 / 35 ms p95 durably, 8.3 / 12.1 ms per row inside a
   64-row transaction (69 rows/s, against 20,586 rows/s without the index), growing with the table
   (16.8 ms/row at 100k during the build).
3. **Every variant breaks the write path.** Vector rows are written by the encode stage in pipeline
   commits on the same writer lane as acknowledgements (storage §7.3); the lane gives background work
   5 ms slices while an ack waits. With the index, one vector row costs 3.3–8.3 ms p50 inside a
   transaction (5.1–12.1 ms p95), so a single row can fill or overrun a slice, and encode throughput per
   store falls to 69–176 rows/s, far below the ≥ 2,000 acks/s capacity target the pipeline must follow.
   Without the index the same insert costs 0.006 ms. The crash test (§6) shows the same effect: 32×
   fewer rows written in the same time.
4. **Memory and disk.** The index needs no resident memory of its own (it is read through the page
   cache: +64 MiB RSS after 3,000 searches, bounded by `cache_size` + `mmap_size`), against 56 B per
   memory for resident codes (5.6 MB per 100k, ~57 MB per 1M). It trades that for 5.5–26.6 KB of disk
   per memory and ~200–1,000 random block reads (5.5–26.6 KB each) per search; at 1M with a cold cache
   those reads hit the disk.
5. **Operational cost.** The index pins vector tables to non-`STRICT` `F32_BLOB` columns, makes
   `integrity_check` and writes to the table fail in stock SQLite tools (§3.4), starts each search at a
   random node (non-deterministic results, which our golden tests would have to tolerate), and its
   options (`search_l`, neighbour compression) are fixed at `CREATE INDEX`, so tuning means a rebuild.
6. **For S-6 (not a libSQL result).** On these real embeddings the design's own path does **not** reach
   the 0.95 gate at k' = 8k (0.876) or 16k (0.942) and does at 32k (0.977, 10.2 ms p95 at 100k). That is
   storage §10.3's documented fallback. At 1M the k' = 400 path measured 27.4 / 32.1 ms here (§4.2, the
   PK rerank of 400 rows ~1 ms of it); k' = 1,600 adds roughly 3 ms of rerank (estimate ~31–36 ms
   against 40 ms, not measured). S-6 owns that gate; these are wiki sentences, 1,000 queries.

Not run: the int8-column variant (`F8_BLOB` with `float1bit` neighbours). Its first attempt was stopped
because `vector_top_k` needs a query of the column's type (`vector8(?)`, fixed in `vecidx` since), and
the rerun was dropped for time. With the same `float1bit` navigation and only approximate (int8) node
vectors it is expected to do no better than the `F32_BLOB` + `float1bit` row (not measured).


## 6. Durability: crash test with the vector index

`src/bin/crash.rs` is S-3's test with a vector table added: a child process writes transactions of
1 row (70 %), 2–20 rows (20 %) or 100–500 rows (10 %) into `m` (contentless FTS5 by trigger),
`mentions` (`WITHOUT ROWID`), `vecs (rid, vec F32_BLOB(384))` and a batch marker, with
`synchronous = FULL`, and prints an acknowledgement after each `COMMIT` returns. The parent sends
SIGKILL after a random 0.2–2.0 s, reopens the file and checks: `integrity_check`; every acknowledged
batch present; no partial batch (`max(rid)` = last batch marker = `count(*)`); mentions, vectors and
FTS5 rows equal to memories; the last acknowledged row's unique token found by FTS5; and on libSQL
with the index, **index consistency**: shadow rows = vector rows, no shadow row without a vector row
and no vector row without a shadow row, and `vector_top_k(…, 10)` finds 20 random rows plus the last
acknowledged row as their own neighbours. 50 kills per run on one growing file (vectors synthetic,
from the S-3 generator: the test is about recovery, not recall).

| | libSQL + `libsql_vector_idx` (`float1bit` neighbours) | libSQL, no index | SQLite 3.54.1 |
| --- | --- | --- | --- |
| Kills / failures | **50 / 0** | 50 / 0 | 50 / 0 |
| `integrity_check` ok (includes the shadow b-trees) | 50 / 50 | 50 / 50 | 50 / 50 |
| Index consistent (counts, no orphan or missing key, 21/21 self-matches) | **50 / 50** | n/a | n/a |
| FTS5 consistent, last ack searchable | 50 / 50 | 50 / 50 | 50 / 50 |
| Acknowledged transactions / rows written in the 50 runs | **630 / 7,304** | 7,398 / 232,594 | 7,717 / 245,720 |
| Kills after a commit but before its ack was read (row present, not acked: allowed) | 5 | 35 | 29 |
| WAL size found at reopen | 1.2–36 MB | 4.2–7.2 MB | 4.1–7.8 MB |

The vector index kept up with WAL recovery: it lives in ordinary tables of the same transaction, so
SQLite's atomic commit covers it. The cost shows in the write volume: in the same kill schedule the
indexed run wrote **32× fewer rows** (one DiskANN insert rewrites up to ~60 neighbour blocks of 5.4 KB).
Logs: `out/crash_libsql.txt`, `out/crash_libsql_noindex.txt`, `out/crash_sqlite.txt`. As in S-3, `kill -9`
keeps the OS page cache: this validates recovery and atomicity, not power loss (S-7 tests that).

## 7. Encryption at rest (informational)

Build: `libsql-ffi` feature `multiple-ciphers` (our feature `libsql-mc`), which replaces the plain
amalgamation with SQLite3MultipleCiphers 1.9.0 built by CMake with `CODEC_TYPE=AES256`
(`libsql-ffi/build.rs`). Probe: `probe encryption` (`out/probe_encryption_libsql-mc.txt`).

| Question | Answer |
| --- | --- |
| Ciphers available in this build | Only **`aes256cbc`** (wxSQLite3 scheme: AES-256-CBC, no HMAC, i.e. no tamper detection). `chacha20`, `sqlcipher`, `aes128cbc`, `ascon128`, `aegis` are refused ("Cipher … unknown"): libsql-ffi compiles only the AES-256 codec. The async `libsql` crate's `EncryptionConfig` likewise exposes only `Cipher::Aes256Cbc` |
| Key API | Rust (`libsql` crate): `Builder::new_local(path).encryption_config(EncryptionConfig::new(Cipher::Aes256Cbc, key_bytes))`, which calls `sqlite3mc_config(db, "default:cipher", id)` and `sqlite3_key(db, key, len)` at open (`libsql-sys` 0.10.0 `connection.rs`). With `libsql-rusqlite`: `PRAGMA cipher = 'aes256cbc'; PRAGMA key = '…'` right after open (what the harness does), or the same C calls. `PRAGMA rekey = '…'` re-encrypts in place. The key is a passphrase or raw bytes held by the caller for the life of the connection; key storage and rotation are ours |
| **mmap** | With the design's `mmap_size = 64 MiB` (storage §7.2: on for the 32 most recently used stores), the first bulk write into an encrypted store **fails with "database disk image is malformed"** (reproduced twice: the 100k load and a 20k load); with `mmap_size = 0` the same load succeeds. Encrypted stores would need mmap off, which the store manager would have to enforce. The overhead runs below therefore use `mmap_size = 0` for both the plain and the encrypted store |
| At rest | No plaintext in the database file after checkpoint, nor in the WAL before it (a known token searched in both). Opening without the key or with a wrong key: "file is not a database"; `sqlite3` CLI: "file is not a database"; right key: data and FTS5 intact; rekey then reopen with the new key: ok. An in-memory database refuses a key |

Overhead, same binary, plain against AES-256-CBC, 100k memories (S-3 workload; informational, measured
interleaved AES r1, plain r3, AES r2, plain r4, `mmap_size = 0` for both):

| Measure (2 plain + 2 encrypted rounds) | plain | AES-256-CBC | overhead |
| --- | --- | --- | --- |
| Bulk load, memories/s | 5,853 | 4,668 | +25 % time |
| Durable one-row ack, p50 ms (mean of rounds; see below) | 1.09 | 2.56 | +135 % |
| Durable one-row ack, p95 ms | 1.85 | 4.92 | +166 % |
| One-row ack, NORMAL, p50 ms | 0.183 | 0.242 | +32 % |
| FTS5 frequent top-50, p50 ms | 8.50 | 8.54 | +0 % |
| FTS5 rare top-50, p50 ms | 0.083 | 0.090 | +8 % |
| H5 one hop, p50 ms | 0.005 | 0.005 | +2 % |
| H7 depth 2, p50 ms | 0.858 | 0.805 | -6 % |
| Fetch 50 memories by rid, p50 ms | 0.171 | 0.316 | +85 % |
| Open + first FTS query (frequent), cache 2 MiB, p50 ms | 10.3 | 12.8 | +24 % |
| Group commit, 64 acks/txn, acks/s | 3,863 | 2,695 | +43 % time |
| Pipeline commit, ops/s | 3,314 | 2,282 | +45 % time |

The file sizes are identical (350,961,664 bytes each after the rounds); a value present 21,571 times in
the plain file's bytes is absent from the encrypted one, and `sqlite3` reports "file is not a database".
Per round, the single-row ack is not clearly slower: AES r2 1.13 ms p50 against 1.05–1.13 ms plain;
the mean above is pulled up by AES r1 (4.0 ms p50), whose fsync baseline was also slow (1.4 ms). What
is consistent in both rounds is the cost of writing many pages through the codec: group commit
2,487–2,902 against 3,501–4,224 acks/s (~30–45 % longer), pipeline commits ~45 % longer, a bulk load
25 % longer, and cold page reads (fetch 50 by rid) ~85 % longer. Reads served from the page cache
(FTS5, graph hops) cost the same. Rounds and loads: `out/bench_libsql_100000_enc_*.json` (1-minute
load 1.3–3.6).

## 8. Footprint and maintenance

### 8.1 Build footprint

| | rusqlite 0.43.0 bundled | libsql-rusqlite 0.10.0 |
| --- | --- | --- |
| Crates (normal + build dependencies, excluding serde_json used by the harness) | 14 | 45: adds `bindgen` 0.66, `clang-sys`, `cmake`, `regex`, `syn`, `nom`, `which`, `libloading`, … as **build** dependencies of `libsql-ffi` (bindgen only runs with `LIBSQL_DEV`, but is compiled every time), and `ahash`/`zerocopy`/old `hashlink` at run time |
| tokio | no | no (the async `libsql` crate: 175 crates with tokio by default; 67 without, `core` only) |
| C compile of the amalgamation (one translation unit, cold, on the loaded VM) | 126 s (libsqlite3-sys build script) | 81 s (libsql-ffi build script); the `multiple-ciphers` build adds a CMake build of SQLite3MultipleCiphers (needs `cmake`) |
| Clean release build of the harness (wall) | 159 s | 126 s (both at load 7–10: same order) |
| Stripped binary (`probe`) | 2,586,232 B | 2,616,016 B (**+29.8 KB**, +1.2 %) |

### 8.2 Upstream lag: SQLite 3.47.0 against 3.54.1

libSQL's C fork follows upstream by occasional merges: it stayed on **SQLite 3.45.1** (2024-01) until
May 2026, then merged 3.46.1 and 3.47.0 (2026-05-21 to 05-27, released in `libsql-ffi` 0.10.0-pre.1 to
0.10.0). It does not carry the 3.47.1 and 3.47.2 patch releases. Upstream has since shipped 3.48 to
3.54 (25 releases after 3.47.0) and keeps patch branches on 3.44.x, 3.50.x and 3.53.x (patch releases
on 2026-11-13); 3.47 is not one of them. Notable for us (from sqlite.org `changes.html`, `cves.html`,
`wal.html`):

| Upstream fix or feature after 3.47.0 | Fixed in | Relevance to agent-memory |
| --- | --- | --- |
| **WAL-reset database corruption bug** (present 3.7.0–3.51.2): a race between two connections' checkpoints and a commit that resets the WAL can lose part of a transaction | 3.51.3 (2026-03-13), 3.53.0 | We run WAL with one writer plus up to 2 reader connections per store and checkpoint on idle close; upstream calls it unlikely in common use. libSQL's log shows no backport (its last upstream merge is 3.47.0) |
| "Avoid writing frames with no checksums into the WAL if a savepoint is rolled back after dirty pages were spilled" | 3.50.2 | Our group commit runs a `SAVEPOINT` per operation and rolls back failing ones |
| Improved resistance to corruption when an application breaks POSIX advisory locks with `close()` | 3.51.0 | Robustness of per-file locking in a long-running server |
| 10 CVEs fixed in 3.54.0 (2026-10-09): FTS5 heap overflows (`fts5MergeRowidLists` with `detail=none`; `fts5DoSecureDelete` on a corrupted index), FTS3 use-after-free (FTS3 is compiled into both builds), R-Tree use-after-free (compiled in), WAL information disclosure via a crafted WAL, stack exhaustion through chained CTEs / `COLLATE` / large `VALUES`, an authorizer bypass, a session-extension overflow (not compiled) | 3.54.0 | Mostly need hostile SQL or a hostile database file; our stores are written only by the server, but import (storage §14) reads files from elsewhere |
| CVE-2026-11822/11824: FTS5 heap write with `SQLITE_DBCONFIG_DEFENSIVE` off | 3.53.2 | FTS5 is central to us |
| CVE-2025-6965 (integer overflow, read past an array), CVE-2025-7709 (corrupt FTS5 index, out-of-bounds read), CVE-2025-29087/3277 (`concat_ws` overflow), CVE-2025-29088/52099 (lookaside config) | 3.49.1–3.50.3 | Same class |
| Incorrect-result fixes in the planner (IN with a UNIQUE that contains the PK; count-of-view DISTINCT; an over-optimised AND) | 3.47.1, 3.49.2, 3.50.3 | We rely on plan shapes and exact answers |
| Features we do not need yet: FTS5 `contentless_unindexed`, `insttoken`; `jsonb_each`; `PRAGMA wal_checkpoint=NOOP`; STRICT typing on computed columns; ~4 % faster (3.54.0) and ~7.5 % since 3.51.0 per the release notes | 3.48–3.54 | Nice to have |

### 8.3 Maintenance signals (public record)

| Signal | Evidence |
| --- | --- |
| Positioning | libSQL README (since 2026-03-25): "**If you're starting a new project, you probably want to look into Turso.** libSQL is actively maintained, but new features are being developed in Turso." |
| Releases | `libsql` / `libsql-ffi` / `libsql-rusqlite`: 0.9.0 (2025-03-20) … 0.9.29 (2025-11-17), 0.9.30 (2026-03-19), 0.10.0-pre.1–pre.4 (2026-05-27 to 06-02), **0.10.0 (2026-10-13)**. Patch releases every few weeks in 2025; since 0.9.30 (2026-03-19) one stable release (0.10.0) and four pre-releases (May–June 2026) |
| Commit activity on `main` | 522 commits in 2024-08; 382 in all of 2025; 58 in 2026 so far (2–23 per month, last commit 2026-11-07). Since 2025-01, 35 commits touched the C fork (`libsql-sqlite3/`): the two upstream merges, WAL and checkpoint hooks, statement interruption, build fixes |
| Upstream merges | 3.45.1 kept for ~28 months; 3.46.1 and 3.47.0 merged in May 2026, 19 months after 3.47.0 shipped |
| Crate naming | Two version lines for the same crate (`libsql-rusqlite` 0.29–0.33 in 2024, then 0.9.x–0.10.0 in lockstep with `libsql`) |

## 9. Risks of adopting libSQL

| # | Risk | Likelihood | Impact |
| --- | --- | --- | --- |
| L1 | Upstream lag: 7 minor versions and 25 releases behind, including the WAL-reset corruption fix and 3.54.0's FTS5/FTS3/R-Tree CVE fixes, with no visible backports; the fork is off SQLite's own patch branches | certain | high |
| L2 | The project's own README (since 2026-03-25) steers new projects to the Rust rewrite; one stable release since March 2026 | high | medium |
| L3 | A vector index makes stores unreadable for `integrity_check` and unwritable by stock SQLite tools, and does not work on `STRICT` tables | certain (if used) | medium |
| L4 | The vector index on the write path: insert cost far over the lane's 5 ms background slice (§5) | certain (if used) | high |
| L5 | Crate confusion (0.33.0 older than 0.10.0) and a heavier build (bindgen, cmake for encryption) | certain | low |

## 10. Verdict

**(c) Keep SQLite (rusqlite with bundled SQLite) as the only embedded engine; libSQL adds nothing we
need.** Not (b) either: neither an optional libSQL backend nor its vector index pays for itself.

1. **Relational and lexical parity, at best.** libSQL accepted the whole design DDL (76/76 and 81/81
   statements, all registry statements), every pragma and FTS5 option the design uses, and gave the
   same query plans, the same file size and the same results. Its timings matched SQLite's on point
   lookups, graph hops, opens, acknowledgements, group commit and pipeline commits (§4). The consistent
   differences are small: frequent-term FTS5 top-50 is 13–23 % (p50) slower on libSQL, H8 is 6–9 µs
   faster. None changes a budget verdict, and none is a reason to switch.
2. **The vector index does not beat the design.** At equal latency the design's core-resident codes
   have better recall (0.977 at 10.2 ms p95 against 0.773 at 7.9 ms for `float1bit`); the only libSQL
   setting with better recall (`float8`, 0.994 at 18 ms p95) needs 26.6 KB of index per memory (~27 GB
   at 1M) and turns every vector insert into an 8–14 ms operation (69 rows/s per store in pipeline
   commits, against 20,586 without the index), which breaks the writer lane's 5 ms background slice
   that protects the ≤ 5 ms acknowledgement budget, and would cap encoding far below 2,000 memories/s.
   It also makes stores fail `integrity_check` in stock SQLite tools and cannot live in a `STRICT`
   table (§3, §5).
3. **It moves us onto an older, slower-moving SQLite.** 3.47.0 is 7 minor versions and 25 releases
   behind, without the WAL-reset corruption fix or the 2025–2026 FTS5/FTS3/R-Tree CVE fixes, with no
   backports in the public history; the fork's own README now points new projects to the Rust rewrite
   and has shipped one stable release since March 2026 (§8). Durability with the index passed our
   crash test (§6), but that is SQLite's WAL doing its job, not a reason to switch.
4. **Encryption** works through SQLite3MultipleCiphers (AES-256-CBC, no authentication, as built) with
   a measured cost of ~30–45 % on group and pipeline commits and 25 % on bulk loads (single-row acks
   unclear within noise), and it needs `mmap_size = 0`. We do not need encryption at rest today; if we
   did, SQLCipher (rusqlite's `bundled-sqlcipher`) or SQLite3MultipleCiphers over a current SQLite
   would not require libSQL.

**Spec changes.** The vector index does not win on recall at equal or better latency without breaking
the write budget, so **storage §10.3 and AM-ADR-48 stay as they are**. Suggested, optional edits for the
owner (not made by this spike, docs/ untouched):

- storage §1 (Embedded backend row) or §7.0: one sentence, "libSQL (Turso's C fork, SQLite 3.47.0) was
  evaluated in S-8 and not adopted: parity at best on our workloads, an older SQLite without recent
  WAL and FTS5 fixes, and a vector index that loses on recall at equal latency or costs 26.6 KB per
  memory and 8–14 ms per insert ([S-8](../spikes/libsql/RESULTS.md))."
- AM-ADR-48 *Alternatives*: add "libSQL's DiskANN index (`libsql_vector_idx`), measured in S-8 on real
  embeddings: recall@50 0.773 (`float1bit`) or 0.994 (`float8`, 26.6 KB/row, 13.5 ms per durable insert)
  against 0.977 for k' = 32k codes at 10.2 ms p95, 100k memories."
- Not a libSQL item, but measured here for S-6 on real embeddings (wiki sentences, 100k): the binary
  path needs k' = 32k (0.977) to pass the 0.95 gate; k' = 8k gives 0.876 and 16k 0.942 (§5.3 item 6).

## 11. Caveats

- The VM was shared (loads 1.3–12.7 at section starts, a slow and variable virtual disk, memory
  pressure that evicted the 1M file from the page cache in the busy hours). The parity tables use the
  rounds taken with the gate open, interleaved ABBA; ratios within ±10 % are no difference. Absolute
  numbers are not comparable with S-3 (different VM instance, 0.5 ms fsync instead of 0.2 ms).
- The vector-index runs were not interleaved with an engine (they compare two search paths in one
  process on one file) and ran at loads 1.4–6.0; recall does not depend on load, latencies do.
- The parity stores were re-used across rounds: every write round appends 3,841 memories, so the 100k
  stores held ~108k (r3) and ~112k (r4) memories, the same for both engines, and the shared 1M file
  ~1.01M at the end.
- The encryption numbers (§7) are from 2 + 2 interleaved rounds with `mmap_size = 0`; informational.
- At 17:29 the shared memory cgroup OOM-killed S-7's LazyFS process (3.7 GB RSS) while this spike's 1M
  read round r2 was running; the bench processes here peaked below 100 MB RSS (`rss_kib_end` in
  `out/bench_*_1000000_r*.json`). Those rounds are not used in the tables.
- The 1M parity runs used one file written by SQLite 3.54.1 for both engines (disk space on the shared
  machine): the load throughput at 1M was measured on SQLite only; 100k load throughput is per engine.
- The vector comparison used one real corpus (100k Simple English Wikipedia sentences, granite
  embeddings, 1,000 query sentences from the same source) at 100k only; the 1M index was not built
  (§5.2). Recall on other content (long documents, code, multilingual) can differ for both paths, and
  DiskANN's random entry point makes its recall vary slightly from run to run.
- `kill -9` keeps the OS page cache: recovery and atomicity are tested, power loss is not.
- Upstream lag and maintenance are from public sources (sqlite.org, crates.io, the libSQL git history
  and README) as of 2026-12-02; no statement about Turso's plans beyond them.

## 12. Reproduction

Everything runs from `spikes/libsql/` (a standalone Cargo project, not a workspace member). `target/`
and `data/` (databases, embeddings, ground truth) are ignored by `spikes/libsql/.gitignore`; `out/` holds
the raw text and JSON results.

```sh
cd spikes/libsql
# One build per engine (they cannot share a binary), plus libSQL with SQLite3MultipleCiphers (needs cmake)
cargo build --release --features sqlite    --target-dir target/sqlite     # rusqlite =0.43.0 bundled (SQLite 3.54.1)
cargo build --release --features libsql    --target-dir target/libsql     # libsql-rusqlite =0.10.0, libsql-ffi =0.10.0 (SQLite 3.47.0)
cargo build --release --features libsql-mc --target-dir target/libsql-mc  # + libsql-ffi/multiple-ciphers
apt-get install -y sqlite3                                                # interop checks (3.45.1 was used)

# Compatibility (§3)
for e in sqlite libsql; do
  ./target/$e/release/probe ddl      > out/probe_ddl_$e.txt 2>&1
  ./target/$e/release/probe features > out/probe_features_$e.txt 2>&1
done
./target/libsql/release/probe vector > out/probe_vector_libsql.txt 2>&1
for maker in libsql sqlite; do for checker in libsql sqlite; do
  f=data/interop/made_by_${maker}_for_${checker}.db
  ./target/$maker/release/probe interop-make $f; ./target/$checker/release/probe interop-check $f
done; done                                                                # + sqlite3 CLI commands, out/probe_interop.txt
./target/libsql-mc/release/probe encryption data/probe_enc > out/probe_encryption_libsql-mc.txt 2>&1

# Parity (§4): 100k per engine, ABBA rounds r1-r4, the 256-store fleet; 1M on one shared file
FLEET=1 ./run_parity.sh          # load + r1, r2 + fleet
./run_parity_more.sh             # r3, r4 (the rounds §4.1 shows)
./run_1m.sh                      # 1M: SQLite load, then r1 (query, write, open) and r2 (query), ABBA
./run_1m_writes.sh               # 1M write-only rounds w2, w3 (SPIKE_SKIP_AFTER=1)
./run_1m_more.sh                 # 1M read rounds r3, r4
./run_1m_open.sh                 # 1M open-cost rounds w4, w5
python3 tables.py --only=r3,r4 100000 1000000   # the tables of §4

# Real embeddings and the vector index (§5)
../embed-candle/.venv/bin/python -I py/embed.py ../embed-candle/models/granite \
    ../search-scale/data/wiki/corpus_100k.jsonl text data/emb/wiki_c100k.f32 --threads 4
CORPUS=data/emb/wiki_c100k.f32 QUERIES=../search-scale/data/wiki/queries.f32 N=100000 TAG=wiki \
    ./run_vec.sh none f32_1bit f32_8 f8_1bit
CORPUS=data/emb/wiki_c100k.f32 QUERIES=../search-scale/data/wiki/queries.f32 N=100000 TAG=wiki_sl1000 \
    OPTS="'search_l=1000'" ./run_vec.sh f32_1bit
python3 -c "import tables; tables.vec_table()"     # the table of §5.2
# 10k synthetic smoke (libSQL default index): ./target/libsql/release/vecidx --n 10000 --nq 200 --variant f32 --dir data/vecsmoke --out data/vecsmoke

# Crash tests (§6)
./target/libsql/release/crash --iters 50                                  > out/crash_libsql.txt
./target/libsql/release/crash --iters 50 --index "" --dir data/crash_noidx > out/crash_libsql_noindex.txt
./target/sqlite/release/crash --iters 50                                  > out/crash_sqlite.txt

# Encryption overhead (§7): AES r1, plain r3, AES r2, plain r4, all with mmap_size = 0
./run_enc3.sh                    # (run_enc.sh / run_enc2.sh: earlier attempts; AES failed with mmap on)
python3 -c "import tables; tables.enc_table()"
```

`run_all.sh` chains all of the above. Files: `src/lib.rs` (engine shim selected by feature, S-3's
generator, stats, load gate, vector helpers), `src/bin/probe.rs`, `src/bin/bench.rs`,
`src/bin/vecidx.rs`, `src/bin/crash.rs`, `py/embed.py`, `sql/` (design DDL snapshots and the
benchmark schema), `run_*.sh`, `tables.py`. Raw results: `out/bench_<engine>_<n>_<tag>.json` and `.log`,
`out/run_*.txt`, `out/vec_libsql_*.json`, `out/crash_*.txt`, `out/probe_*.txt`, `out/embed_wiki_c100k.log`.
