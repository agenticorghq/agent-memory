# Spike S-7: fleet, durability and Postgres

Status: results of 2026-12-02. Questions: does the SQLite write path survive **power loss** (not
only `kill -9`)? Does a server hold **2,000 agent stores** with an LRU of 256 open? Do **writer
lanes** meet the acknowledgement budgets for one agent and for 100 agents on one disk? And where is
the **Postgres** `schema_per_agent` / `shared` threshold (S-PG)? Design under test:
[storage](../../docs/agent-memory-storage.md) §7, §8, §10, [ingestion](../../docs/agent-memory-ingestion.md) §3,
[evaluation](../../docs/agent-memory-evaluation.md) §5.

**Verdicts.**

| Part | Verdict |
| --- | --- |
| 1. Power loss (LazyFS) | **Pass.** 60 power-loss faults with `synchronous = FULL` during savepoint-per-operation group commits: 0 acknowledged operations lost, 0 partial batches, `integrity_check` and FTS consistent every time; spool 60 faults, 0 lost records. Negative controls lose data as they must (`NORMAL`: 1,666 acknowledged operations lost in 17 of 20 faults; spool without the record fsync: every record). Not covered: metadata (directory fsync), torn sectors |
| 2. Fleet (2,000 × 10k, LRU 256) | **Holds structurally, misses the closed-store budget when the file is cold.** FDs ≈ 1,100, RSS ~200 MiB with 64 readers; hit rates 45 / 66 / 82 % at Zipf 0.8 / 1.0 / 1.2; open + schema check 1.3 / 1.7 ms warm (budget 1-3 ms) but **7.6 / 20.6 ms cold**; closed-store requests **12-20 ms p50, 26-78 ms p95** in the mix (budget + ≤ 5 ms; warm: 3.2 / 4.2 ms); lazy migration **~1.6 s per cold store** (≈ 53 min for 2,000), dominated by SQLite's table check on `ADD COLUMN` |
| 3. Write concurrency | **(a) one agent, 16 writers: group commit works (batches of 10.6), but 1,501 acks/s and 19 ms ack p95 on this VM** (targets ≥ 2,000/s, ≤ 5 ms), limited by ~0.4 ms of CPU per `remember` and a disk whose bare fsync has a 5.5 ms p95. **(b) 100 agents: fails by an order of magnitude**: one writer per agent means one fsync per acknowledgement, held by one of 4 writer threads: 730 acks/s, ack p50 110 ms / p95 292 ms on a quiet machine. Fsync contention across files is not the cause (16 parallel fsyncs on 16 files: 8,494/s); too few fsyncs in flight is. Fix: a durability stage separate from the lane threads (fsyncs in flight, or one cross-store sync per round): +43-131 % with a `syncfs` syncer even under load |
| 4. S-PG | **1,000 agents per database confirmed as the `schema_per_agent` ceiling, with its conditions made mandatory.** Hot-query latency is flat from 100 to 5,000 schemas (2.2-2.7 ms p50 warm) and equal to `shared` + RLS; what grows is everything else: 202 relations, 1,158 attributes, 1.9 MiB and 202 files per agent (5,000: 1.01M relations, 3.4 GiB catalog, 9.2 GiB, a million files); **0.28-0.78 MiB of backend memory per schema touched** (1.4 GiB for one backend at 5,000); **`pg_dump -n` of one agent 1.9 s / 29 s / 156 s** at 100 / 1,000 / 5,000 (per-agent backup becomes O(N²)) and the whole-database dump took 89 s at 1,000 and did not finish in 7 min at 5,000; create-agent ~240 ms (115 fsyncs), not tens of ms; migrations 23 s for 5,000. `shared` at 5,000: 622 catalog rows, 0.7 ms per agent creation, first touch 2.1 ms |

| Key number | Measured | Budget / design |
| --- | --- | --- |
| Acknowledged operations lost in 60 power-loss faults (`FULL`) | **0** of 36,944 | 0 |
| ... with `NORMAL` (negative control, 20 faults) | 1,666 of 11,990 | must be > 0 |
| Spooled write (tmp + fsync + rename + dir fsync), real disk p50 / p95 | 1.32 / 4.50 ms | p95 ≤ 5 ms |
| Open + pragmas + schema check, warm / cold, p95 | 1.74 / 20.6 ms | ~1-3 ms |
| First request to a closed store, warm / cold, p50 / p95 | 3.2 / 4.2 ms, 21 / 76 ms | + ≤ 5 ms |
| Closed-store requests in the Zipf mix (files cold), p50 / p95 | 12-20 / 26-78 ms | + ≤ 5 ms |
| Hit rate, 256 of 2,000 open, Zipf 0.8 / 1.0 / 1.2 | 45 / 66 / 82 % | (none) |
| FDs: per store writer / + reader; total at 256 open with 64 readers | 3 / 5; ≈ 1,080 | ≤ 9 per store |
| RSS per open store: writer only / after 20 recalls | 0.50 / 2.39 MiB | page cache 256 MiB total, ≥ 2 MiB per connection |
| Lazy migration per cold 10k store / 2,000 stores | 1.6 s / ≈ 53 min | (none) |
| One agent, 16 writers: acks/s, ack p95 | 1,501, 19.2 ms | ≥ 2,000, ≤ 5 ms |
| 100 agents, 1 writer each, 4 writer threads: acks/s, ack p50 / p95 | 730, 110 / 292 ms | ≥ 10,000, p95 ≤ 5 ms |
| Postgres per agent: relations, catalog, disk, files | 202, 0.68 MiB, 1.9 MiB, 202 | ~185 relations |
| Backend memory per schema touched (hot path / all tables) | 0.28 / 0.78 MiB | "hundreds of MB at 1,000" |
| Warm hot request at 100 / 1,000 / 5,000 schemas / `shared`, p50 | 2.66 / 2.61 / 2.24 / 2.94 ms | (H16 ≤ 3 ms at 10k) |
| `pg_dump -n` one agent at 100 / 1,000 / 5,000 | 1.9 / 29 / 156 s | (per-agent backup) |
| Create agent, `schema_per_agent` / `shared` | ~240 ms / 0.7 ms | "tens of ms" |

## 1. Environment and method

| Item | Value |
| --- | --- |
| Machine | Firecracker KVM guest (kernel `6.18.44-fc`), Intel Xeon @ 2.10 GHz, 4 vCPU, 15 GB RAM, no swap. **A VM**: shared with other spikes that ran CPU-heavy jobs (embedding, index builds) during this one |
| Disk | `/dev/vda`: virtio-blk (vendor 0x1af4), reported rotational, `mq-deadline`, **write cache "write back"**, ext4 `relatime,discard`. Whether the host honours flushes is unknown, so fsync latencies here are the guest's view of a virtual disk, not NVMe; page-cache behaviour is the guest's |
| Toolchain | Rust 1.97.0, release profile; `rusqlite =0.43.0` (bundled SQLite **3.54.1**, FTS5), `postgres =0.19.12`, `libc =0.2.191`, `serde_json =1.0.154` |
| LazyFS | dsrhaslab/lazyfs `3edad01` (2026-11-12), libfuse 3.14.0, built from source (`scripts/lazyfs.sh build`) |
| Postgres | 16.15 (Ubuntu 24.04 package), pgvector 0.6.0, pg_trgm 1.6, btree_gin 1.3; a private cluster in `data/pg` (Unix socket, port 5499): `shared_buffers = 512MB`, `max_connections = 40`, `fsync = on`, `synchronous_commit = on`, `max_wal_size = 1GB`. Bulk creation of the 5,000-agent databases ran with `fsync = off` (setup only); every reported measurement ran with `fsync = on` |
| Schema | `sql/store_v1.sql`: storage §7.4 verbatim from the current doc revision (it differs from `spikes/turso/sql/store_v1.sql`, an older copy: trust 0-4, `mention_spans`, no `principal_verified`, no vec0 comments); `sql/store_v1_fts_triggers.sql` writes out the `detail_fts` and `episode_fts` triggers the doc abbreviates. Postgres: `sql/pg_schema_per_agent.sql` and `sql/pg_shared.sql`, generated by `scripts/pg_ddl.py` from the same file with the rules of storage §8.2/§8.3 (the doc has no literal Postgres DDL; the translation rules are listed in the script) |
| Data | Seeded generator (`src/lib.rs`, `src/bin/fleet.rs`): gists of a lognormal word count over a Zipf(1.07) vocabulary of 30,000 pseudo-words plus English glue words, **median 90 bytes** (p10 49, p90 164), as evaluation §5 asks; per 10k-memory store: 1,000 entities with aliases and trigram names, 1-3 mentions per memory (Zipf over entities), 30 % triples, 8 % retired, 15 % superseded, 10 % time-bounded, 10 % with a ~600-byte detail, a signal per memory, links, 500 episodes with 3,000 messages, 20 sessions |
| Load gate | Every latency or throughput step first waits until the 1-minute load average is below 1.5 (`wait_for_quiet` in `src/lib.rs`, `wait_quiet` in `scripts/run_pg.sh`) and records it (`load1` in each output). Counts and sizes (crash outcomes, FDs, RSS, catalog rows and bytes) ran while the machine was busy. Steps that ran past the time box without a quiet window measured anyway and are flagged by their recorded load (§7) |
| Timing | `Instant` around each call, single client thread unless stated; warm-up discarded; p50 / p95 / p99 over hundreds to tens of thousands of samples |

## 2. Part 1: power loss (LazyFS)

**Verdict: the durability design holds under simulated power loss.** With `synchronous = FULL`, 60
power-loss faults during group commits lost no acknowledged write, left no partial batch and no
FTS inconsistency; the light CLI's spool lost no acknowledged record in 60 faults. Both negative
controls failed as they should (`synchronous = NORMAL` lost acknowledged writes in 17 of 20 faults;
a spool without the record fsync lost every acknowledged record), so the harness detects loss.
LazyFS models lost **data**, not lost **metadata**: the directory fsync of the spool and the
directory entry of a new WAL are not tested (§2.4).

### 2.1 Method

LazyFS (dsrhaslab/lazyfs, commit `3edad01`, 2026-11-12; FUSE 3.14) keeps every write in its own
page cache and writes it to the backing ext4 only on `fsync`/`fdatasync`;
`lazyfs::clear-cache` drops everything not yet synced, which is what a power cut does to the OS
page cache. It built here in about 10 minutes; the only obstacle was the sandbox proxy refusing the
GitHub archive download of spdlog (HTTP 403), solved by cloning the same tag with git
(`scripts/lazyfs.sh build`).

Each fault: start a writer child on the LazyFS mount, let it run for a random 0.1 to 3.0 s
(SQLite) or 0.05 to 1.0 s (spool), `SIGKILL` it (the process dies with the machine), send
`lazyfs::clear-cache` and wait for LazyFS's completion message, then reopen in the parent and
verify. The file keeps growing across faults (one store, 37k memories at the end), so faults land
at every point of the write loop: inside a transaction, inside a commit's WAL write or fsync,
inside an automatic checkpoint (the backing WAL was 0.8 to 6.0 MB at the faults: checkpoints at
1,000 pages ran throughout).

SQLite writer (`src/bin/powerloss.rs`): the design schema (storage §7.4, verbatim, with the
abbreviated `detail_fts`/`episode_fts` triggers written out) and the §7.1 pragmas (WAL,
`synchronous = FULL`, `wal_autocheckpoint = 1000`, `journal_size_limit = 64 MiB`, ...). Group
commit as in §7.3: `BEGIN IMMEDIATE`, 1 to 64 operations (60 % 1-4, 35 % 5-64, 5 % 64), each in
its own `SAVEPOINT`, each the full `remember` path of ingestion §3.1 (memories row + `memory_fts`
by trigger, 10 % `memory_details` + `detail_fts`, a signal, the session upsert, the encode job,
the `received` event, the `ops_log` row); 2 % of operations are poisoned (a CHECK violation after
their rows are written) and must roll back alone; a spike-only `spike_batches` row per
transaction; `COMMIT`; then the acknowledgement of every operation is printed.

Checks after each fault: `PRAGMA integrity_check` = ok; `foreign_key_check` empty; FTS5
`integrity-check` on `memory_fts`; every acknowledged operation present; no partial batch (each
`spike_batches` row has exactly its `n` memories, no memory row beyond the last batch marker); no
poisoned row; `ops_log`, `memory_events`, `signals`, `pipeline_jobs` one row per memory;
`memory_fts` matches a token present in every row exactly `count(*)` times, the last acknowledged
row's unique token once, the poisoned token never; `detail_fts` matches every detail.

Spool writer: the light CLI's maildir discipline of server and CLI §7: write `tmp/<idx>.amp`
(200 B to 8 KiB, a header with length and checksum), `fsync`, `rename` into `new/`, `fsync` of
`new/`, then the acknowledgement. Checks: every acknowledged record is in `new/` and complete,
and no file in `new/` is torn.

### 2.2 Results

| Run | Faults | Failed faults | Acknowledged | Lost acknowledged | Other checks |
| --- | --- | --- | --- | --- | --- |
| SQLite, `synchronous = FULL` (design) | 60 | **0** | 2,278 transactions / 36,944 operations | **0** | `integrity_check`, FK, FTS integrity, no partial batch, derived rows, FTS counts: ok 60 times; 10 faults found a committed-but-unacknowledged batch (allowed) |
| SQLite, `synchronous = NORMAL` (negative control) | 20 | 17 | 711 / 11,990 | **1,666 operations in 17 faults** (4 to 177 per fault) | Still consistent: `integrity_check` ok, no partial batch, FTS consistent 20 times: NORMAL loses a suffix of acknowledged transactions, never atomicity |
| Spool, tmp + fsync + rename + dir fsync (design) | 60 | **0** | 16,270 records | **0** | No torn file in `new/` |
| Spool without the record fsync (negative control) | 20 | 20 | 7,547 records | **7,547** (all) | 7,553 empty files in `new/`: the rename survived, the data did not |

Raw logs: `out/powerloss_sqlite_full.txt`, `out/powerloss_sqlite_normal.txt`,
`out/powerloss_spool_fsync.txt`, `out/powerloss_spool_nofsync.txt`. Through FUSE a group commit
took about 15-40 ms (25-70 commits/s), so each fault saw 17 to 1,739 acknowledged operations;
reopen + full verification took 0.1 to 7 s as the file grew.

What this confirms in the design:

1. **`synchronous = FULL` acknowledgements are durable** across power loss, with the savepoint-per-
   operation group commit and FTS maintained by triggers in the same transaction (storage §7.1,
   §7.3; ingestion §3.1 "durable and lexically searchable" at acknowledgement).
2. **`synchronous = NORMAL` is not acknowledgement-safe**, exactly as storage §7.1 says: it loses
   the last commits on power loss but never leaves a torn transaction. Using it only for pipeline,
   maintenance and read-side-effect batches (whose jobs re-run) is correct; it must never carry an
   acknowledgement, an admin operation or an `ops_log`/idempotency row.
3. **The spool's record fsync is load-bearing**: without it a power cut leaves an empty record
   under its final name in `new/`, which replay would have to treat as corrupt.

### 2.3 Spooled write latency on the real disk

`powerloss spool-bench` (2,000 records on the virtio disk, not LazyFS, load 1.46): **p50 1.32 ms,
p95 4.50 ms, p99 7.24 ms**, max 12.4 ms. Budget (server and CLI §11): p95 ≤ 5 ms on Linux
including two fsyncs: **met, with little margin** on this disk (`out/spool_bench.txt`).

### 2.4 Limits of this test and how to close them

- **Metadata is not simulated.** LazyFS caches file data only; `create`, `rename`, `unlink`,
  `truncate` go straight to the backing ext4 (and that file system never crashes). So the
  directory fsync after the spool's rename, the directory fsync SQLite does when it creates a
  WAL, and WAL truncation (`journal_size_limit`, `wal_checkpoint(TRUNCATE)` on idle close) are not
  exercised. The negative control shows the consequence: renames always survived.
- **Whole pages only.** `clear-cache` drops whole unsynced pages; torn sector writes inside a page
  are not simulated (LazyFS has `torn-op` / `torn-seq` faults; SQLite's WAL frame checksums are
  designed for them; not run here).
- **Faults at random times, not at every fsync.** 60 faults at random points of a ~45 commits/s
  loop; LazyFS can also inject `clear` at the n-th fsync of a file (config `[[injection]]`), which
  would enumerate every commit boundary deterministically.
- **The backing device is a virtio disk with a write-back cache** in a Firecracker VM: whether the
  host honours flushes is outside this test (LazyFS replaces the device's role).

On the reference runner (or in CI on Linux): the same harness runs unchanged
(`scripts/lazyfs.sh build && scripts/lazyfs.sh start && scripts/run_powerloss.sh`). To cover
metadata, add a block-level test: `dm-log-writes` under ext4 (and APFS on macOS has no
equivalent: use a VM with `cache=none` and a hard power-off) replaying the log to every flush/FUA
point and running the same verifier, which catches a missing directory fsync.

## 3. Part 2: fleet of 2,000 SQLite stores

### 3.1 Method

- **Stores.** 50 template stores of 10,000 memories (seeds 1000-1049, `fleet gen`), each copied to
  40 agents with its own `agent_id`, `store_id` and self node (`fleet clone`): **2,000 distinct
  files** under `data/fleet/agents/<slug>--<hash12>/memory.db` plus a `registry.db`. Content repeats
  every 50 agents; files, page-cache state and schema checks do not. A store is **11.9 MB** (14.8 MB
  with the `memory_events` outbox and `ops_log` rows of a real store, left out to fit the disk
  budget: they are append-only and never read by recall), **23.8 GB for the fleet**, against 15 GB
  of RAM shared with other jobs: most of the fleet is never in the OS page cache, as on a real
  server with thousands of agents.
- **Store manager** (`src/bin/fleet.rs`), as storage §7.2: an LRU of `max_open = 256` stores; a
  store opens with its writer connection (open, the §7.1 pragmas, schema check of
  `application_id`, `user_version`, `store_meta.agent_id`); readers (`SQLITE_OPEN_READ_ONLY`,
  `query_only`) open lazily, **at most 64 globally** (the LRU reader is closed when a 65th is
  needed); `cache_size` 2 MiB per connection (the §7.2 minimum: 256 MiB cannot be divided across
  256 + 64 connections at more than 0.8 MiB); no mmap; eviction = `wal_checkpoint(TRUNCATE)` +
  close, timed separately (a server would do it off the request path).
- **Requests.** One client thread; agent drawn from a Zipf distribution over the 2,000 agents
  (random permutation, so popularity is not file order), exponents 0.8, 1.0 and 1.2; 90 %
  recall-like reads, 10 % writes. A read is H1 (exact name), H16 (FTS5 top 40 by BM25 for two OR
  terms, joined to `memories` with the status and validity filter, top 10) and H11 (20 most recent
  memories). A write is one `remember` (the ingestion §3.1 rows) in its own `synchronous = FULL`
  transaction. 5,000 warm-up requests, then 30,000 measured. Before each miss (outside the timing)
  `mincore` records how much of the store's file is in the OS page cache.
- **Open cost** (`fleet opencost`): 200 stores, **cold** (each file dropped from the page cache with
  `posix_fadvise(DONTNEED)`) then **warm** (each file read once just before): open + pragmas +
  schema check, then a reader and the first recall, then close.
- **Footprint** (`fleet footprint`, counts): 256 stores opened, then a reader and one recall
  each, one write each, 20 recalls each; file descriptors from `/proc/self/fd`, RSS from
  `/proc/self/status`.
- **Lazy migration** (`fleet migrate`): every store in turn: open + version check, the storage
  §13 procedure for an older store (backup `VACUUM INTO` measured on 30 stores only, for disk
  space), one migration step in its own transaction (`ALTER TABLE memories ADD COLUMN`,
  `user_version = 2`, `synchronous = FULL`), `quick_check`, `foreign_key_check`, checkpoint, close.

### 3.2 Footprint per open store (counts)

256 stores open in one process (`out/fleet_footprint.json`):

| State | FDs per store | RSS per store | Process RSS (256 stores) |
| --- | --- | --- | --- |
| Writer connection open (pragmas, schema check) | **3.0** (`memory.db`, `-wal`, `-shm`) | **0.50 MiB** (parsed schema: 33 tables, 91 indexes, 4 FTS5 tables) | 132 MiB |
| + a reader and one recall | **5.0** (+ `memory.db`, `-wal`; the `-shm` mapping is shared per process) | 1.17 MiB | 304 MiB |
| + one `remember` on the writer | 5.0 | 1.44 MiB | 373 MiB |
| + 20 recalls on each reader (2 MiB page cache per connection filling) | 5.0 | **2.39 MiB** | **614 MiB** |
| All 256 closed again | 0 | | 559 MiB (glibc keeps the freed heap) |

With the design's **64 global readers** (the Zipf runs below): **1,075-1,078 FDs** at the end of
each run: 256 × 3 for the writers, 64 × 2 for the readers, and about 180 more: when a reader
closes while its store's writer is open, SQLite's unix VFS keeps the reader's `memory.db` file
descriptor open until the writer closes (POSIX advisory locks are per process and per file, so
closing the fd would drop the writer's locks); it is reused by the next reader of that store, so it
is at most one per store. RSS at the end of each run: **201-224 MiB**.

Against storage §7.2: the bound of "3 connections × 3 files" per store holds (measured maximum
3 + 2 × readers + 1). The page-cache rule does not add up: 256 MiB divided across 256 writers and
64 readers is 0.8 MiB each, below the 2 MiB minimum (the minimum alone is 640 MiB), and the parsed
schema (~0.5 MiB per connection) is in no budget.

### 3.3 Open cost (cold and warm page cache)

200 stores, first request = open + schema check, then a reader and one recall
(`out/fleet_opencost.txt`):

| OS page cache | Load | Open + pragmas + schema check, p50 / p95 | + reader + first recall, p50 / p95 | **First request total, p50 / p95** | Close (`wal_checkpoint(TRUNCATE)`), p50 / p95 |
| --- | --- | --- | --- | --- | --- |
| Cold (file evicted) | 1.45 | 7.56 / 20.62 ms | 13.20 / 45.20 ms | **21.0 / 75.7 ms** | 0.51 / 0.80 ms |
| Warm (file cached) | 1.44 | **1.34 / 1.74 ms** | 1.88 / 2.44 ms | **3.22 / 4.15 ms** | 0.29 / 0.38 ms |

Budgets: open ~1-3 ms (storage §7.2) and "first request to a closed store + ≤ 5 ms" (architecture
§8). **Met when the file is in the OS page cache; missed by 4× (p50) to 15× (p95) when it is not.**
A cold first request reads the schema, the FTS5 structure records and the index pages it needs as
random 4 KiB reads (each 0.3-1 ms on this virtual disk; on NVMe 0.05-0.1 ms, so the same ~60-100
reads would be ~5-10 ms: the reference runner must measure it).

### 3.4 Zipf request mix (2,000 stores, 256 open, 64 readers)

30,000 requests after 5,000 of warm-up, 90 % recall-like reads, 10 % single `remember` writes
(`out/fleet_run_zipf*.json`; the load was below 1.5 at the start of each run and rose to 2-4 during
some of them as other jobs resumed):

| Zipf s | Hit rate | Hit read p50 / p95 | Hit write p50 / p95 | **Miss read p50 / p95** | Miss write p50 / p95 | Misses with < 50 % of the file cached | Open on miss p50 / p95 | Evict (checkpoint + close) p50 / p95 | Hit reads that had to open a reader |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0.8 | **45.0 %** | 3.86 / 11.78 ms | 7.17 / 19.42 ms | **11.94 / 26.07 ms** | 18.47 / 31.60 ms | 16,444 of 16,505 | 2.37 / 7.52 ms | 0.78 / 15.81 ms | 6,893 of 12,121 (57 %) |
| 1.0 | **65.5 %** | 1.25 / 16.45 ms | 4.65 / 24.36 ms | **18.34 / 40.77 ms** | 16.28 / 51.42 ms | 10,351 of 10,351 | 2.32 / 5.52 ms | 0.78 / 4.59 ms | 6,581 of 17,684 (37 %) |
| 1.2 | **82.1 %** | 0.90 / 15.86 ms | 3.85 / 51.75 ms | **19.84 / 78.00 ms** | 17.50 / 101.92 ms | 5,374 of 5,374 | 2.46 / 19.95 ms | 1.35 / 5.31 ms | 4,991 of 22,193 (22 %) |

What the numbers say:

1. **A request to a closed store costs 12-20 ms p50 and 26-78 ms p95** here, against "+ ≤ 5 ms".
   Almost every miss found its file out of the OS page cache: 2,000 stores are 23.8 GB on a
   machine with 15 GB of RAM (much of it used by other jobs). This is what a real fleet looks like
   (2,000 × 10k memories with vectors is ~55 GB), so the closed-store budget must be stated for a
   cold file, not only for a warm one.
2. **Hit rate is set by the Zipf exponent**: 45 / 66 / 82 % with 256 of 2,000 stores open. The miss
   p95 rises with the exponent because the remaining misses go to the coldest tail.
3. **Hits are not free either.** Hit reads have a 0.9-3.9 ms p50 but an 11.8-16.5 ms p95: an open
   store's pages are mostly not cached either (2 MiB of SQLite cache per connection, and the OS
   cache cannot hold the fleet), and with 64 readers for 256 open stores 22-57 % of hit reads had to
   open a reader first. The `recall` budget at 10k (lexical + graph ≤ 15 ms) is met at p50 and
   borderline at p95.
4. **Writes**: a single `remember` in its own `FULL` transaction took 3.9-7.2 ms p50 and
   19-52 ms p95 on hits; this disk's fsync alone has a 5.5 ms p95 (§4), so acknowledgement latency
   here is dominated by the virtual disk.
5. **Eviction** (`wal_checkpoint(TRUNCATE)` + close) costs 0.8-1.4 ms p50 but up to 16 ms p95 (a
   checkpoint fsyncs); it was excluded from request latency and belongs off the request path.

### 3.5 Lazy migration

A first run over all 2,000 stores was stopped after 250 stores (399 s, so ~53 min for the
fleet): too long for the time box. The measured run covers 200 cold stores (`--from 1000`), load
4.5-7 (flagged), `out/fleet_migrate.json`:

| Step (per store, 10k memories, file not cached) | p50 / p95 | Mean |
| --- | --- | --- |
| Open + version check | 15.9 / 70.8 ms | 22 ms |
| **Migration step** (`ALTER TABLE memories ADD COLUMN`, `user_version = 2`, `FULL`) | **1,054 / 1,498 ms** | 1,020 ms |
| `quick_check` | 500 / 694 ms | 489 ms |
| `foreign_key_check` | 25 / 45 ms | 28 ms |
| Checkpoint + close | 14 / 56 ms | 19 ms |
| **Total per store (without backup)** | **1,648 / 2,280 ms** | 1,580 ms |
| Backup `VACUUM INTO` (30 stores) | 356 / 529 ms, 11.3 MB each | 363 ms |

**2,000 stores: about 53 minutes sequentially (1.58 s × 2,000), plus 12 minutes and 23 GB of
backups.** The "trivial" step is the expensive one: on a `STRICT` table (and on one with CHECK
constraints) SQLite runs `pragma_quick_check` on the table for every `ALTER TABLE ... ADD COLUMN`
to validate existing rows; `memories` is both. A warm copy confirmed it: `ADD COLUMN` on
`memories` 94 ms against `quick_check(memories)` 88 ms; on a small `STRICT` table 5 ms. So the
cost is O(rows of the altered table): ~1 s cold at 10k memories, ~10 s warm and much more cold at
1M. Lazy migration on first open (storage §13) therefore adds 1-2 s at 10k (and tens of seconds at
1M) to the first request after an upgrade, which then answers `unavailable` as designed; the
background migrator needs about an hour per 2,000 small stores on this disk.

### 3.6 Verdict

**The store manager design holds structurally; its latency budgets hold only for stores whose
files are in the OS page cache.** File descriptors (≈1,100 at 256 open with 64 readers) and RSS
(~200 MiB for 256 open stores with 64 readers; 0.5 MiB of parsed schema per connection) fit; the
LRU gives 45-82 % hit rates under Zipf 0.8-1.2. But a fleet of 2,000 × 10k memories does not fit
in RAM, so a closed-store request is a cold open: **12-20 ms p50, 26-78 ms p95, against
"+ ≤ 5 ms"** (warm opens: 3.2 / 4.2 ms, within). Hit reads keep their p50 (0.9-3.9 ms) but have an
11.8-16.5 ms p95, partly because 64 readers serve 256 open stores. Lazy migration costs ~1.6 s per
cold store, dominated by SQLite's table check on `ADD COLUMN`. Changes: §6.1.

## 4. Part 3: write concurrency

### 4.1 Method

`src/bin/lanes.rs` implements storage §7.3: one lane per open store (a queue and a scheduled flag);
a shared pool of writer threads (`--pool`, the design's `min(cores, 8)` is 4 here) runs lanes, at
most one thread per lane; a lane thread drains up to 64 operations or 256 KiB, runs them in one
`BEGIN IMMEDIATE` transaction with a `SAVEPOINT` each (the full `remember` path of ingestion
§3.1), commits once with `synchronous = FULL` and acknowledges every operation. No added wait when
the lane is idle; operations that arrive while a batch commits form the next batch (natural group
commit); `--window-ms 2` adds the design's 2 ms collection window when more than one operation was
queued. Stores are fleet stores (10k memories each), 8 MiB page cache per writer.

- **(a) one agent**: 1, 16 and 64 closed-loop clients (each sends its next `remember` when the
  previous one is acknowledged), 20 s after 2 s of warm-up.
- **(b) 100 agents, 100 lanes, one disk**: closed loop with one client per agent (maximum
  throughput) with 1, 4, 8 and 16 writer threads; open loop (Poisson arrivals, uniformly over the
  100 agents, latency measured from the scheduled arrival, so queueing counts) at 500, 1,000, 2,000,
  5,000 and 10,000 acknowledgements/s with 4 threads (`scripts/run_fleet_lanes.sh`, then
  `scripts/run_lanes_b2.sh`).
- **A global fsync scheduler, as an experiment** (`--sync-mode syncfs`): lanes commit with
  `synchronous = NORMAL` (WAL frames written, not synced) and hand the batch to one syncer thread,
  which makes every pending batch of every store durable with a single `syncfs()` and then
  acknowledges them: group commit across files. Durability is equivalent to `FULL` for the
  acknowledged batches (the WAL frames are on disk before the acknowledgement); `syncfs` also
  flushes unrelated dirty data of the file system, which is its cost on a shared disk.

Acknowledgement latency is measured from submission to the acknowledgement, inside the server
process (the design's "server side" budget, without the transport).

### 4.2 (a) One agent, 16 writers, one lane

`out/lanes_a.jsonl`, 20 s each (15 s for one client), load 1.38-1.44 at the start of each run:

| Clients | Acks/s | Commits/s | Mean batch | **Ack p50 / p95 / p99** | `COMMIT` call (WAL write + fsync) p50 / p95 |
| --- | --- | --- | --- | --- | --- |
| 1 | 261 | 261 | 1.0 | 1.43 / 7.74 / 41.1 ms | 1.05 / 5.47 ms |
| **16** | **1,501** | 142 | 10.6 | **5.93 / 19.18 / 60.1 ms** | 2.00 / 12.44 ms |
| 16, with the 2 ms collection window | 1,449 | 95 | 15.3 | 7.79 / 24.33 / 32.5 ms | 2.62 / 18.95 ms |
| 64 | 2,174 | 41 | 52.8 | 21.0 / 72.0 / 101 ms | 6.80 / 50.69 ms |

Against storage §7.3 (≥ 2,000 acks/s from 16 clients; ack p95 ≤ 5 ms on Linux NVMe): **missed on
this VM on both counts** (1,501 acks/s; 19 ms p95). Why:

- **The disk.** One `remember` alone, committed by itself, has an ack p95 of 7.7 ms, and the bare
  `COMMIT` (one WAL fsync) 5.5 ms p95 with a 1-second max: this virtual disk, shared with other
  jobs, cannot meet a 5 ms p95 for any fsync-bound acknowledgement (S-3 measured a 0.2-0.3 ms
  fsync on the same VM class on a quieter day; the raw probe of §4.3 found 4 ms p50 later in this
  run).
- **CPU per operation.** The full ingestion §3.1 path (session upsert, `memories` insert with 15
  indexes and the FTS trigger, signal, job upsert, event, `ops_log`) costs about 0.38 ms of one
  2.1 GHz shared vCPU per operation (1-client ack p50 minus `COMMIT`), which caps one lane at about
  2,600 operations/s before any fsync; S-3's 4,936 acks/s used a lighter operation. 16 clients give
  batches of 10.6 and a 4.0 ms + 2.0 ms cycle: 1,500 acks/s.
- **The 2 ms collection window does not help**: natural group commit (operations that arrive while
  a batch commits form the next batch) already fills batches; the window adds its 2 ms to the
  latency and lowers throughput.

Group commit works as designed (one fsync per 10-53 acknowledgements); the shortfall is per-op CPU
and fsync latency on this machine, both of which the reference runner (8 fast cores, NVMe) should
improve by 2-10×. The P1b bench on the reference runner decides; nothing here says the one-agent
targets are unreachable there.

### 4.3 (b) 100 agents writing at once: 100 lanes on one disk

Two series (`out/lanes_b.jsonl`, `out/lanes_b2.jsonl`). Only the first run had a quiet machine
(load 1.42); the others ran after the time box under load 2-12 from other jobs (the recorded load
flags each), so read their absolute numbers as pessimistic and the comparisons inside a series as
the result.

| Run | Load at start | Writer threads | Clients / offered | Acks/s | Mean batch | **Ack p50 / p95 / p99** | `COMMIT` p50 / p95 | `syncfs` p50 / p95 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| closed, 1 writer per agent | **1.42** | 4 | 100 | **730** | **1.0** | **110 / 292 / 354 ms** | 2.04 / 5.82 ms | |
| closed | 2.04 (flagged) | 8 | 100 | 725 | 1.0 | 58 / 447 / 892 ms | 2.43 / 33.5 ms | |
| closed | 4.30 (flagged) | 1 | 100 | 241 | 1.0 | 325 / 1,112 / 1,379 ms | 1.21 / 4.66 ms | |
| closed (series 2) | 7.50 (flagged) | 4 | 100 | 551 | 1.0 | 162 / 313 / 698 ms | 2.47 / 7.46 ms | |
| closed (series 2) | 8.23 (flagged) | **16** | 100 | **1,222** | 1.0 | 71 / 114 / 276 ms | 8.30 / 19.3 ms | |
| open, Poisson | 10.7 (flagged) | 4 | 500/s | 497 | 1.4 | 5.5 / 2,919 / 3,611 ms | 1.94 / 8.19 ms | |
| open | 9.36 (flagged) | 4 | 1,000/s | 970 | 1.6 | 28 / 1,350 / 1,801 ms | 2.42 / 10.3 ms | |
| open | 3.86 (flagged) | 4 | 2,000/s | 2,154 | 4.4 | 631 / 3,277 / 3,901 ms | 1.27 / 9.26 ms | |
| open | 5.56 (flagged) | 4 | 5,000/s | 2,435 (saturated) | 61.9 | 11.0 / 14.6 / 15.4 s | 8.24 / 130 ms | |
| open | 5.53 (flagged) | 4 | 10,000/s | 3,088 (saturated) | 63.1 | 24.0 / 46.7 / 49.2 s | 10.4 / 125 ms | |
| closed, **global syncer** (`syncfs`) | 5.85 (flagged) | 4 | 100 | 1,041 | 1.0 | 56 / 280 / 855 ms | 0.12 / 4.43 ms | 7.29 / 33.3 ms |
| closed, global syncer (series 2) | 10.1 (flagged) | 4 | 100 | 1,274 | 1.0 | 69 / 158 / 222 ms | 0.11 / 8.89 ms | 7.66 / 40.2 ms |
| open, global syncer | 11.4 (flagged) | 4 | 2,000/s | 2,012 | 3.4 | 124 / 894 / 1,424 ms | 0.16 / 18.3 ms | 7.18 / 37.3 ms |
| open, global syncer | 6.39 (flagged) | 4 | 5,000/s | 3,273 (saturated) | 62.0 | 5.7 / 10.5 / 11.2 s | 1.96 / 73.2 ms | 5.87 / 52.0 ms |

Raw fsync of this disk during series 2 (`scripts/fsync_probe.py`, 4 KiB write + `fdatasync`,
load 6-7.5, `out/fsync_probe.txt`): 1 thread **242 fsyncs/s** (p50 4.0 ms); 4 threads on 4 files
738/s; **16 threads on 16 files 8,494/s** (p50 1.3 ms). Concurrent fsyncs of different files
overlap well (ext4 groups them into one journal commit), so the file system is not what limits
100 lanes; the number of fsyncs in flight is.

What the numbers say:

1. **Per-agent group commit does not batch across agents.** With one writer per agent, every lane
   holds one operation at a time: mean batch 1.0, one fsync per acknowledgement. The design's
   group commit only helps when one agent has several concurrent writers.
2. **The writer pool caps fsyncs in flight.** A lane thread holds its thread through the fsync, so
   at most `min(cores, 8)` = 4 commits are in flight: ~550-730 acks/s across 100 agents with 4
   threads, 1,222 with 16 (same conditions as its 4-thread twin: 551). The remaining time is
   queueing for a writer thread: **ack p50 110 ms and p95 292 ms on a quiet machine** against the
   ≤ 5 ms budget, and the open-loop runs saturate between 500 and 2,000 acks/s, far below the
   ≥ 10,000/s target. **Fsync contention across many files is not the problem; too few fsyncs in
   flight is.** A cap on concurrent commits would make it worse.
3. **Taking the fsync off the writer threads helps.** With lanes committing at `NORMAL` and one
   syncer making all pending batches durable with a single `syncfs()`, the same 4 threads gave
   1,041-1,274 acks/s closed loop (+43-131 %) and kept up with 2,000/s offered; what remained was
   CPU (four vCPUs shared with jobs at load 6-11; ~0.4 ms of CPU per operation) and `syncfs`
   flushing other tenants' dirty data (7 ms p50, 30-50 ms p95).

**Verdict (b): with one fsync per acknowledgement held by a writer thread, 100 agents writing at
once miss the budget by an order of magnitude.** The fix is structural, not tuning: separate the
CPU stage (statements, on the writer pool) from the durability stage (fsync), and let many fsyncs
be in flight or merge them across stores. On Linux: lanes commit with `synchronous = NORMAL`, and a
durability stage either issues `fdatasync` on each dirty store's WAL concurrently (a small pool or
io_uring, e.g. up to 32-64 in flight) and acknowledges each batch when its WAL is synced, or issues
one `syncfs()` per round for all stores on a dedicated data file system. Acknowledgement stays
"durable before ack"; the per-store order is unchanged (an acknowledgement waits for its own
batch's sync; a later `FULL` or synced batch covers earlier `NORMAL` frames of that WAL). On macOS
`F_FULLFSYNC` is a device-wide flush, so one per round across all stores is the natural shape there
too.

## 5. Part 4: S-PG (Postgres layouts)

### 5.1 Method

- **DDL.** storage §8.2 states translation rules, not DDL; `scripts/pg_ddl.py` applies them to
  `sql/store_v1.sql`: identity `bigint` rids, `uuid` ids, `smallint` for enumerated CHECKs,
  `memories.class` STORED (Postgres 16 has no virtual generated columns), FTS5 tables as generated
  `tsvector` columns with GIN (`memory_fts` partial `WHERE status <> 5`), `node_names` as
  `pg_trgm` GIN on `nodes.name_key` and `node_aliases.alias_key`, `memory_vectors` with
  `vector(384)`, `bit(384)`, `hot` and the partial HNSW index (created at agent creation, so the
  catalog counts it as the design does). Result per agent: **33 tables, 91 indexes, 18 identity
  sequences, 30 TOAST tables with their 30 TOAST indexes: about 200 relations, about 1,170
  `pg_attribute` rows** (the design estimated ~185 and ~1,000). `shared`: the same tables once, with
  `agent_rid` leading every key and index (GIN via `btree_gin`), composite foreign keys with
  `ON DELETE SET NULL (col)`, RLS with `FORCE` on all 33 tables, queried as a non-owner role
  (`am_app`) with `SET LOCAL am.agent`.
- **Scales.** One database per scale: `s100`, `s1000`, `s5000` (`schema_per_agent`, schemas
  `am_a_<hash12>`, extensions in `am_shared`, registry in `am_registry`) and `sh5000` (`shared`,
  5,000 registry rows). The first 100 agents of every database hold 2,000 memories each (200
  entities, a mention per memory); in `sh5000` the other 4,900 agents hold 20 memories each.
- **Create-agent.** `BEGIN; CREATE SCHEMA; SET LOCAL search_path; <DDL>; INSERT registry; COMMIT`
  over one connection (storage §8.2). Bulk creation of the databases ran with `fsync = off`; the
  reported create times are 50 extra agents per database with `fsync = on`.
- **Hot query.** One request in the design's transaction shape: `BEGIN; SET LOCAL search_path TO
  am_a_<h>, am_shared` (shared: `SET LOCAL am.agent`); H1 (exact name), H16 (GIN `tsvector`,
  `websearch_to_tsquery` with two OR terms, status and validity filter, `ts_rank_cd`, top 10), H8
  (an entity's recent mentions); `COMMIT`. Two measurements per database: **first touch** (a fresh
  backend, each request to an agent it has not served yet; 100 agents in `s100`, 500 random ones
  otherwise) and **warm** (a fresh backend that first touches the 100 populated agents once, then
  3,000 requests among them: agent affinity, storage §8.1). Statements are sent unnamed, so every
  request parses and plans them; a per-connection statement cache would be re-planned after every
  `search_path` change anyway.
- **Backend memory.** `pg_backend_memory_contexts` (sum of all contexts, `CacheMemoryContext`, the
  count of `index info` contexts = index relcache entries) and the backend's `RssAnon` from
  `/proc`, after touching N schemas with the hot request, and after planning a query over **every**
  table of N schemas (`EXPLAIN SELECT * FROM t` for the 33 tables: what a sweep, a migration or a
  dump on one backend does).
- **pg_dump.** `pg_dump -Fc` of the whole database and `pg_dump -Fc -n <one schema>`, wall time,
  size and `pg_dump`'s max RSS; first with the default lock table
  (`max_locks_per_transaction = 64` × 40 connections), then with 5,000.
- **Migration.** Per schema: `BEGIN; pg_advisory_xact_lock(<agent hash>); SET LOCAL search_path;
  ALTER TABLE memories ADD COLUMN ...; UPDATE am_registry.stores ...; COMMIT`, all schemas in
  sequence on one connection; `shared`: one `ALTER TABLE`.

### 5.2 Catalog, disk and files (counts, measured while the machine was busy)

| Database | Agents | `pg_class` rows (tables / indexes / TOAST / sequences) | `pg_attribute` rows | `pg_depend` rows | Catalog bytes (`pg_catalog` tables + indexes) | Database size | Files in the database directory |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `s100` | 100 | 20,620 (3,369 / 12,268 / 3,041 / 1,801) | 118,943 | 99,403 | 86 MiB | 0.54 GiB | 21,206 |
| `s1000` | 1,000 | 202,420 (33,069 / 121,168 / 30,041 / 18,001) | 1,161,143 | 967,903 | 691 MiB | 2.13 GiB | 202,999 |
| `s5000` | 5,000 | **1,010,420** (165,069 / 605,168 / 150,041 / 90,001) | **5,793,143** | 4,827,903 | **3,426 MiB** | **9.20 GiB** | **1,010,869** |
| `sh5000` (`shared`) | 5,000 | 622 | 4,426 | 4,132 | 9 MiB | 0.41 GiB | 523 |

Per agent (slope from 1,000 to 5,000): **202 `pg_class` rows, 1,158 `pg_attribute` rows, 965
`pg_depend` rows, 0.68 MiB of catalog, 1.9 MiB of disk and 202 files for an empty agent schema**
(the 100 populated agents add ~0.3 GiB per database). The design's estimate (~185 relations, ~1,000
attributes per agent) is right; what it did not count is disk and files: 5,000 agents are a 9 GiB
database of a million files before any memory is stored.

### 5.3 Backend memory against schemas touched (counts)

One backend of `s5000` (no concurrent DDL), `out/pg_backend_s5000_hot.json` and
`out/pg_backend_s5000_alltables.json`:

| Schemas touched | Hot request (H1 + H16 + H8): all contexts / `CacheMemoryContext` / RSS anon | Every table planned: all contexts / `CacheMemoryContext` / RSS anon |
| --- | --- | --- |
| 0 | 1.9 / 1.0 / 3.7 MiB | 1.9 / 1.0 / 3.5 MiB |
| 100 | 33 / 24 / 36 MiB | 85 / 65 / 89 MiB |
| 500 | 152 / 113 / 148 MiB | 402 / 300 / 399 MiB |
| 1,000 | **286 / 210 / 288 MiB** | **779 / 584 / 788 MiB** |
| 2,000 | 568 / 420 / 572 MiB | 1,539 / 1,160 / 1,567 MiB |
| 5,000 | **1,407 / 1,054 / 1,432 MiB** | (stopped at 2,000) |

**About 0.28 MiB per schema** for the hot request (3 tables and their 29 indexes enter the relcache
and catcache: 29 `index info` contexts per schema) and **about 0.78 MiB per schema** when every
table is planned (91 index entries per schema). Nothing is evicted: the relcache has no size
bound, so a backend's memory is set by the number of distinct schemas it has touched. The design's
"hundreds of MB" for a backend touching every schema at 1,000 agents is confirmed (0.8 GiB), and at
5,000 agents one backend serving every agent reaches 1.4 GiB with the hot path alone.

A first attempt, measured while 5,000 schemas were being created in another database of the same
cluster, showed memory flat at 16 MiB with the number of index entries going up and down: consistent
with shared-invalidation queue overflows resetting the backend's caches. Bulk agent creation can
therefore flush other backends' caches across the cluster (not measured further).

### 5.4 Hot query, create, migrate, dump (timed)

These ran after the time box with no quiet window left: the 1-minute load was 2.4-3.4 at the start
of each step (other jobs), so absolute latencies are pessimistic; the comparison across scales,
which ran back to back under the same load, is the result.

| Database | Load | **First touch** request p50 / p95 (H16 alone) | **Warm** request p50 / p95 (H16 alone) | Backend after first touches (all contexts / RSS anon) |
| --- | --- | --- | --- | --- |
| `s100` (100 populated agents touched) | 3.36 | 72.7 / 110 ms (43.1 / 67.7) | 2.66 / 11.0 ms (1.47 / 8.31) | 32 / 35 MiB after 100 |
| `s1000` (500 agents touched, 10 % populated) | 3.03 | 33.5 / 86.0 ms (13.7 / 42.0) | 2.61 / 11.8 ms (1.40 / 8.69) | 151 / 148 MiB after 500 |
| `s5000` (500 agents touched, 2 % populated) | 2.48 | 29.9 / 76.4 ms (14.7 / 38.4) | **2.24 / 4.89 ms** (1.21 / 3.47) | 151 / 148 MiB after 500 |
| `sh5000` (`shared` + RLS, 500 agents touched) | 2.94 | **2.12 / 8.03 ms** (1.14 / 3.42) | **2.94 / 5.71 ms** (1.87 / 2.76) | 2 / 4 MiB |

| Operation | `s100` | `s1000` | `s5000` | `sh5000` (`shared`) |
| --- | --- | --- | --- | --- |
| Create one agent, `fsync = on`, 50 agents, p50 / p95 | 234 / 325 ms | 251 / 318 ms | 242 / 823 ms | **0.74 / 1.42 ms** (registry row) |
| Migrate every agent (`ADD COLUMN` + registry, advisory lock), per schema p50 / p95 | 4.8 / 36.8 ms | 4.1 / 9.6 ms | 2.8 / 12.1 ms | one `ALTER TABLE`: 21 ms |
| ... all agents, wall | 0.9 s | 4.9 s | **23.4 s** | 21 ms |
| `pg_dump -Fc` of the whole database, default lock table (64 × 40 connections) | ok | **fails** ("out of shared memory ... increase `max_locks_per_transaction`") | **fails** | ok |
| ... with `max_locks_per_transaction = 5000`: time, size, `pg_dump` max RSS | 5.0 s, 33 MB, 55 MiB (load 1.49) | 89 s, 127 MB, 510 MiB (load 6.4) | **did not finish in 7 min** (killed; load 6.9) | 4.0 s, 35 MB, 10 MiB |
| **`pg_dump -Fc -n <one agent>`**: time, `pg_dump` max RSS (330 KB dump) | 1.9 s, 35 MiB | **29.2 s, 198 MiB** | **156 s, 915 MiB** | (export stream instead) |

Earlier measurements of create-agent with `fsync = on` on a busier machine (load 7.4, `s100`):
395 / 504 ms p50 / p95 (`out/pg_create_s100_busy.json`); `strace` of one creation: **115
`fsync` + 2 `fdatasync`** (`out/pg_create_strace.txt`): Postgres 16 syncs each new index file
when it is built, so creation time is the disk's fsync latency × ~115, independent of the catalog
size (bulk creation with `fsync = off`: 91-125 ms p50 under load 7-10).

### 5.5 What the numbers say

1. **The query path does not degrade with the number of schemas.** Warm hot-request latency is
   flat from 100 to 5,000 agents (2.2-2.7 ms p50) and equal to `shared` with RLS (2.9 ms): catalog
   lookups are hashed and indexed, a million `pg_class` rows do not slow planning. The 1,000-agent
   threshold is not about latency.
2. **The first request a backend serves for an agent costs 30-73 ms** (building relcache and
   catcache entries for 3 tables and 29 indexes, plus cold data), 13-27× a warm request and 14×
   `shared`'s first touch. Each such touch then costs that backend 0.28 MiB forever (§5.3).
   Without agent affinity a 32-connection pool converges to every backend having touched every
   agent: **9 GiB of backend memory at 1,000 agents, 45 GiB at 5,000**. With affinity (each backend
   serves 1/32 of the agents): 9 MiB per backend at 1,000, 44 MiB at 5,000. Affinity is not a
   mitigation, it is a requirement of `schema_per_agent`.
3. **Per-agent dumps cost O(catalog), not O(agent).** `pg_dump -n` of one 330 KB agent took 1.9 s
   at 100 agents, **29 s at 1,000 and 156 s at 5,000** (with a 0.9 GiB `pg_dump` process): it reads
   the whole catalog to select one schema. Backing up every agent one by one (storage §12, "per
   agent `pg_dump -n`") is therefore O(N²): about 3 minutes at 100 agents, **8 hours at 1,000**,
   9 days at 5,000. The whole-database dump is no escape at 5,000: it took 89 s and 510 MiB at
   1,000 and did not finish in 7 minutes at 5,000. It also needs `max_locks_per_transaction` raised once the
   agents' tables outgrow the lock table (it passed at 100 agents and failed at 1,000 with 64 locks
   × 40 connections; it takes a lock per dumped table, 33 per agent).
4. **Creating an agent costs ~240 ms with `fsync = on`** (115 fsyncs), not "tens of milliseconds",
   at every scale; `shared` creates an agent in 0.7 ms. Creating schemas also floods the shared
   invalidation queue, which appeared to reset other backends' caches during bulk creation.
5. **Migrations are cheap at every scale** (2.8-4.8 ms per schema, 23 s for 5,000) for a
   metadata-only change; per-schema rewrites would scale with data, as in `shared`.
6. **Disk and files grow linearly and early**: 1.9 MiB and 202 files per empty agent; 2.1 GiB and
   203k files at 1,000; 9.2 GiB and a million files at 5,000 before any memory is stored.

### 5.6 Verdict on the threshold

**Confirmed: 1,000 agents per database stays as the `schema_per_agent` ceiling, and 5,000 is well
past it**; nothing breaks abruptly below 1,000 (every cost is linear), so the number is not moved,
but the conditions that make it hold become part of the layout rather than optional mitigations:

- agent-affinity pooling (each backend serves a fixed 1/k of the agents) and backend recycling by
  **schemas touched** (e.g. reconnect after 200 distinct schemas), not only by transaction count;
- maintenance sweeps (migrations, checks, dumps) on short-lived connections;
- `max_locks_per_transaction` ≥ 64 × agents / (`max_connections` + `max_prepared_transactions`)
  for whole-database dumps (33 tables per agent plus margin), set by the installer;
- **per-agent backup and move by the export stream (storage §14), not `pg_dump -n`**, above about
  100 agents;
- `shared` as the recommended layout whenever agents are created often (240 ms and a cluster-wide
  cache reset per creation against 0.7 ms), and always above 1,000.

## 6. Spec changes needed (described, not edited)

### 6.1 Storage (`docs/agent-memory-storage.md`)

| Where | Change |
| --- | --- |
| §7.0, last paragraph ("not power loss, which remains untested") | Replace with the S-7 result: power loss simulated with LazyFS, 60 faults with `synchronous = FULL` during savepoint-per-operation group commits, no acknowledged write lost, no partial batch, FTS consistent; `NORMAL` lost acknowledged suffixes (negative control). Still untested: metadata (directory fsync, WAL creation and truncation) and torn sectors, which need a block-level test (§6.3). The Turso entry criterion "a power-loss test passed" can reuse `spikes/fleet-durability` with the Turso schema |
| §7.1, durability per transaction class | Keep the rule and make it explicit: a transaction that carries an acknowledgement, an admin operation, an `ops_log` / idempotency row or a spool replay never commits with `NORMAL` (S-7: `NORMAL` loses the last commits on power loss, never atomicity) |
| §7.2, `stores.max_open` note ("3 connections × 3 files") | Measured: writer 3 FDs (`memory.db`, `-wal`, `-shm`); each reader +2 (the `-shm` mapping is shared per process); plus at most 1 deferred `memory.db` FD per store once one of its readers has closed while the writer is open (SQLite keeps it because POSIX locks are per process). Lower `max_open` from `(RLIMIT_NOFILE − reserve − 2 × global readers) / 4`. 256 stores + 64 readers ≈ 1,100 FDs |
| §7.2, page cache row | "256 MiB divided across open connections, min 2 MiB" cannot hold at 256 writers + 64 readers (the minimum alone is 640 MiB). Budget per store instead: writers of stores outside the most recent N get a small cache (256-512 KiB), readers come from the global pool with the larger share; and count the parsed schema (**~0.5 MiB per connection** for schema v1) in the RSS budget. Note that freed heap is not returned (RSS stayed at 559 MiB after closing 256 stores): use `malloc_trim` after evictions or an allocator that returns memory |
| §7.2, global readers (64) | With 256 open stores, 22-57 % of hit reads had to open a reader first. Either keep a reader with each of the most recently used stores (and size the global pool to match, e.g. 128-256) or let a read run on the writer connection when the lane is idle |
| §7.2, open cost row ("~1-3 ms, measured in P1") | Measured (S-7, 10k memories): warm 1.34 / 1.74 ms p50 / p95 (within), **cold 7.6 / 20.6 ms**; first request to a closed store warm +3.2 / 4.2 ms, **cold +21 / 76 ms**. State both; the cold case is the normal case for a fleet larger than RAM |
| §7.2, eviction / idle close | Run `wal_checkpoint(TRUNCATE)` and close off the request path (a closer thread): 0.8 ms p50 but up to 16 ms p95 |
| §7.3, collection window ("what arrives within 2 ms while more requests are queued") | Drop the window or make it 0 by default: natural group commit already forms batches of 10-53; the window cost 2 ms of latency and 3 % of throughput (§4.2) |
| §7.3, writer lanes and fsync | Split each commit into a CPU stage and a durability stage: lane threads (`min(cores, 8)`) run the batch and commit with `synchronous = NORMAL`; a durability stage makes the WAL durable (`fdatasync` per dirty store with many in flight, or one `syncfs` / `F_FULLFSYNC` per round across stores) and then sends the acknowledgements. With the fsync held by the lane thread, 100 agents writing at once got 730 acks/s and a 110 ms p50 / 292 ms p95 acknowledgement here (§4.3). Add: "a lane thread never waits on an fsync" |
| §7.3, engine capacity targets | Keep ≥ 2,000 / ≥ 10,000 acks/s as reference-runner targets, but specify the 100-agent bench as one writer per agent (no intra-lane batching), which is the case that needs cross-store durability batching; state the per-operation CPU of the full ingestion §3.1 path (~0.4 ms here) |
| §8.1, threshold | Keep 1,000 agents per database as the **hard ceiling** and add the conditions S-PG found necessary below it: agent-affinity pooling mandatory (not a mitigation), backend recycling by schemas touched (e.g. after 200 distinct schemas) as well as by transactions, `max_locks_per_transaction` ≥ 64 × agents / `max_connections` for `pg_dump`, maintenance sweeps on short-lived connections. Recommend `shared` from a few hundred agents when the pool cannot be sharded (§5.6) |
| §8.1, catalog cost table | Replace the estimates with the measured ones: per agent 202 `pg_class` rows, 1,158 `pg_attribute` rows, 0.68 MiB of catalog, 1.9 MiB of disk and 202 files; at 1,000: 202k relations, 0.7 GiB catalog, 2.1 GiB, 203k files; at 5,000: 1.01M relations, 3.4 GiB catalog, 9.2 GiB, 1.01M files; backend memory 0.28 MiB per schema touched (hot path), 0.78 MiB per schema when all tables are touched |
| §8.2, last bullet ("tens of milliseconds; measured in S-PG") | Measured with `fsync = on`: **~240 ms p50** (234 / 251 / 242 ms at 100 / 1,000 / 5,000 agents, p95 318-823 ms, load 2.5-3; 395 ms at load 7.5) against 0.7 ms for a `shared` agent; each creation issues ~115 fsyncs (Postgres 16 syncs every new index file at build), so it scales with the disk's fsync latency, not the catalog. Bulk agent creation also floods the shared invalidation queue (it appeared to reset other backends' caches) |
| §8.2, statement cache | A per-connection statement cache does not survive `SET LOCAL search_path` changes (Postgres re-plans when the search path differs), so with schema switching every request plans its statements; say so, and keep the 512-entry bound only for `shared` |
| §10.1, disk per memory | Measured 1.2 KB per memory for a 10k store without vectors and without the outbox and ops log (11.9 MB), 1.5 KB with them (14.8 MB); the 2.5 KB estimate is conservative. A 2,000 × 10k fleet is 24-30 GB without vectors (+31 GB with 384-dim f32 vectors) |
| §13, lazy migration | Measured (200 cold stores, 10k memories): **1.6 s per store** (p50; 2.3 s p95), of which `ALTER TABLE memories ADD COLUMN` 1.05 s and `quick_check` 0.50 s; `VACUUM INTO` backup +0.36 s and 11.3 MB per store; 2,000 stores ≈ 53 min sequential (+12 min of backups, +23 GB). On a `STRICT` table with CHECK constraints SQLite runs a `quick_check` of the table for every `ADD COLUMN`, so a "trivial" column on `memories` costs a full table check (O(n): ~10 s at 1M memories). State: the post-migration `quick_check` is skipped when the step already checked the table; the background migrator runs at low priority with a rate cap; a store answers `unavailable` for ~1-2 s (10k) to tens of seconds (1M) when it is migrated on first open |

### 6.2 Ingestion (`docs/agent-memory-ingestion.md`)

| Where | Change |
| --- | --- |
| §3.1 diagram ("commit (one fsync per batch)") | "commit (`NORMAL`), then the durability stage syncs the WAL (fsyncs shared across batches and stores), then ack" (storage §7.3 change) |
| §3.3, acknowledgement budget | Keep ≤ 5 ms on Linux NVMe as the target, but add the condition it was measured under: one fsync per batch with fsyncs in flight in parallel; on this VM the bare fsync had a 5.5 ms p95 and the 16-writer ack a 19 ms p95. Add a budget for the many-agents case: ack p95 ≤ 10 ms with 100 agents writing one at a time at the nominal load (100 agents × 20/s = 2,000/s) |
| §3.6, "Process crash" row | Add "and power loss" (S-7): committed `FULL`/synced transactions survive power loss; `NORMAL` background commits may be lost and their jobs re-run |
| §3.8, durability of side effects | Confirmed: a power cut drops the last `NORMAL` commits as a whole (S-7 negative control), never part of one |

### 6.3 Evaluation (`docs/agent-memory-evaluation.md` §5)

| Where | Change |
| --- | --- |
| Recovery and migration: "a power-loss test of the durability design" | Specify it: the LazyFS harness of S-7 (`scripts/run_powerloss.sh`): ≥ 50 clear-cache faults during savepoint-per-operation group commits with `FULL` and **zero** lost acknowledged operations, partial batches or FTS inconsistencies; the `NORMAL` negative control **must** lose acknowledged operations (else the harness is broken); the spool with and without the record fsync likewise. Plus a block-level test for metadata (`dm-log-writes` replayed at every flush) before P1b exit; macOS: a VM power-off test |
| Fleet | Add: report hit rate per Zipf exponent (0.8 / 1.0 / 1.2 gave 45 / 66 / 82 %); measure closed-store requests with the file **cold** (`posix_fadvise(DONTNEED)`) and warm separately; the fleet needs ~30 GB of disk without vectors (~60 GB with); count reader opens on hits; record FDs including deferred ones |
| Concurrency, "100 agents writing at once" | One writer per agent, open loop at 2,000 / 5,000 / 10,000 acks/s plus closed loop, latency from the scheduled arrival; report fsyncs in flight and batch size. Drop or re-justify the 2 ms collection window |
| Recovery and migration: "lazy migration of 2,000 stores" | Add per-step timing (open, step, `quick_check`, `foreign_key_check`, backup) and a 1M-memory store; a migration that adds a column to `memories` is the worst case (full table check) |
| S-PG | Mark done by S-7; keep as a regression bench in P4 with: hot-query p95 by first touch and warm per scale, backend memory per schema touched, `pg_dump` whole and `-n` per scale, create-agent time with `fsync` on, migration of all schemas |
| Reference runner | Note that the S-7 latencies are from a shared Firecracker VM with a virtio disk whose fsync p50 moved between 1 and 4 ms; every fsync-bound budget must be re-measured there before it is accepted or re-budgeted |

### 6.4 Implementation plan (`docs/agent-memory-implementation-plan.md`)

| Where | Change |
| --- | --- |
| Spike table, S-PG | Done by S-7 (this report): threshold confirmed as a ceiling with mandatory affinity and recycling (§5.6); remaining P4 work is the regression bench, not the spike |
| P1 / P1b store manager tasks | Add: durability stage separate from lane threads (fsyncs in flight / cross-store); closer thread for eviction and idle close; reader pool sized against `max_open`; RSS budget including parsed schemas; FD formula with deferred closes |
| CI matrix, "Crash and recovery" | Add the LazyFS power-loss suite on Linux runners with `/dev/fuse` (about 10 minutes for 60 + 20 + 60 + 20 faults) |
| Risk table, "Thousands of per-agent files exhaust descriptors or page cache" | Update with S-7: descriptors fine (≈ 1,100 at 256 open); the page cache is the real limit: a fleet larger than RAM makes closed-store requests 21 / 76 ms p50 / p95 cold; mitigation: re-budget cold opens, readers per MRU store, prefetch on open (`posix_fadvise(WILLNEED)` of the first pages and the FTS structure) to be measured |
| Risk table, "Postgres `schema_per_agent` catalog costs earlier than expected" | Likelihood "low" → "certain above ~1,000 agents; medium below": measured 1.4 GiB per backend at 5,000 schemas without affinity, whole-database `pg_dump` beyond the default lock table from ~190 agents (64 locks × 100 connections / 33 tables per agent), per-agent `pg_dump -n` 29 s at 1,000 |
| New risk | "Many agents writing at once are fsync-bound": high likelihood, high impact on the ack budget; mitigation: durability stage with fsyncs in flight / cross-store sync (§4.3) |

## 7. Caveats

- **A shared VM, mostly not quiet.** Other spikes ran CPU-heavy jobs (embedding, index builds) for
  most of the four hours; the 1-minute load was below 1.5 only in short windows between about 15:27 and 16:30. Steps
  measured in that window: spool bench, open cost, the three Zipf runs (load < 1.5 at their start,
  rising to 2-4 during the longer ones), lanes (a), and the first lanes (b) run. Everything else
  timed ran past the time box under load 2.4-12, flagged by the recorded `load1`: the other lanes
  (b) runs, the migration, and all Postgres timings. Counts and sizes (power-loss outcomes, FDs,
  RSS, catalog, backend memory, files) do not depend on load.
- **The disk is a virtio-blk device with a write-back cache in a Firecracker VM.** Its fsync
  latency moved between ~1 ms and ~4 ms p50 during the day (S-3 saw 0.2-0.3 ms on the same machine
  class earlier); whether the host honours flushes is unknown. Every fsync-bound number (acks,
  spool, eviction, create-agent) must be re-measured on the reference runner's NVMe. The page cache
  is the guest's, with 15 GB shared by several spikes.
- **LazyFS** simulates lost data, not lost metadata (§2.4), and drops whole pages. FUSE slows
  commits to 15-40 ms, so the power-loss runs exercise fewer, larger windows than a real disk.
- **Fleet content repeats every 50 stores** (templates copied with their own ids); stores leave out
  the outbox and ops-log rows (−2.9 MB each) and vectors; no mmap; one client thread. A 2,000-store
  fleet with those rows and 384-dim vectors would be ~60 GB, colder still.
- **The disk budget was exceeded twice**: Postgres with `fsync = off` and an 8 GB `max_wal_size`
  filled the shared disk once (the cluster was wiped and rebuilt with `max_wal_size = 1GB`), and the
  fleet plus the 5,000-schema database could not coexist, so the fleet was measured first, then
  deleted, and the Postgres databases rebuilt. All stores, the Postgres cluster and the LazyFS data
  were deleted at the end.
- **Postgres DDL is the spike's translation** of storage §7.4 under the §8.2/§8.3 rules
  (`scripts/pg_ddl.py`); the populated agents hold 2,000 memories, not 10k; first-touch requests at
  1,000 and 5,000 agents mostly hit empty schemas (planning cost without data), at 100 agents
  populated ones (hence 73 ms against 30 ms). Postgres 17 might change create-agent time (its bulk
  write path avoids an fsync per small index build); not measured.
- **LazyFS stayed mounted after Part 1** and kept its cache in memory: the cgroup OOM killer took
  it at 17:28 (3.7 GB anon RSS) while `pg_dump` of `s5000` was growing. For much of Parts 2-4 the
  OS page cache therefore probably had a few GB less RAM than an idle machine would, making the
  fleet colder (§3.4). No other process was killed.
- **The design doc changed during the spike** (round 7 added `ops_log.input_hash`); the spike uses
  the §7.4 DDL as read at the start, one nullable column apart.

## 8. Reproduction

Everything runs from `spikes/fleet-durability/` (a standalone Cargo project, not a workspace
member). `target/` and `data/` (LazyFS sources and build, the LazyFS mount, the fleet stores, the
Postgres cluster, dumps) are ignored by `.gitignore`; `out/` holds the raw results (tracked, small).

```sh
cd spikes/fleet-durability
cargo build --release                 # rusqlite =0.43.0 (SQLite 3.54.1), postgres =0.19.12, libc =0.2.191
apt-get install -y fuse3 libfuse3-dev postgresql-16 postgresql-16-pgvector time   # cmake, g++ assumed

# Part 1: power loss (needs /dev/fuse; counts only, no load gate)
scripts/lazyfs.sh build               # LazyFS 3edad01 + spdlog v1.10.0 via git
scripts/lazyfs.sh start               # mounts data/lazyfs/mnt over data/lazyfs/root
scripts/run_powerloss.sh              # 60 FULL + 20 NORMAL SQLite faults, 60 + 20 spool faults -> out/powerloss_*.txt
scripts/lazyfs.sh stop

# Parts 2 and 3: fleet (needs ~24 GB) and writer lanes; timed steps wait for load < 1.5
SPIKE_DEADLINE=$(date -d '+2 hours' +%s) scripts/run_fleet_lanes.sh
#   = fleet gen (50 templates) + fleet clone (2,000 stores) + fleet footprint + powerloss spool-bench
#     + fleet opencost + fleet run --zipf 0.8|1.0|1.2 + lanes (a) and (b) + fleet migrate
./target/release/fleet migrate --root data/fleet --from 1000 --stores 1200 --backup-sample 30   # the run reported in §3.5
scripts/run_lanes_b2.sh               # second (b) series + raw fsync probe (scripts/fsync_probe.py)

# Part 4: S-PG (needs ~13 GB with all four databases)
DBS="s100 s1000 s5000 sh5000" scripts/run_pg.sh setup    # bulk creation with fsync = off, then fsync = on
DBS="s100 s1000 s5000 sh5000" scripts/run_pg.sh counts   # catalog, disk, files, backend memory, pg_dump with 64 locks
DBS="s100 s1000 s5000 sh5000" scripts/run_pg.sh timed    # dumps, hot queries, migrations, create-agent samples
scripts/pg.sh stop

python3 tables.py                     # the tables of §3-§5 from out/
```

Files: `src/lib.rs` (schema and pragmas, the `remember` write path, text generator, stats, load
gate, page-cache probes), `src/bin/powerloss.rs`, `src/bin/fleet.rs`, `src/bin/lanes.rs`,
`src/bin/pgspike.rs`, `sql/store_v1.sql` (design DDL), `sql/store_v1_fts_triggers.sql`,
`sql/pg_schema_per_agent.sql`, `sql/pg_shared.sql` (generated by `scripts/pg_ddl.py`),
`scripts/*.sh`, `tables.py`.
