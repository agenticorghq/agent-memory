# P1b B9: exit benchmarks (A1b-5), PROVISIONAL

Every number here comes from a **shared 4-core VM**, not the 8-core NVMe reference runner (owner
decision D2, deferred). Bare `fdatasync` on this disk: p50 0.17 ms, p95 0.21 ms. Nothing here
accepts or rejects a budget; re-run on the reference runner. Code: `bench` at 480a809 (clean
build; no source changes in this package). Raw output: `fleet-*.md`, `capacity-*.md`,
`blocklevel-check.txt`; all numbers in `results.json`.

**Load.** The 1-minute load average was not below 1.5 at the start of every run: a docs-only
agent and a LazyFS mount shared the VM, and the bench's own threads (up to 100 clients) leave the
average high for several minutes after a run. Loads at the start are listed per table. The
capacity numbers are far below target for reasons that are not load (see Bottlenecks).

## A1b-5 status

| Item | Result (provisional) |
| --- | --- |
| Fleet of 2,000 agents within budgets, warm and cold opens separate | **Ran at full scale: 2,000 stores x 10,000 memories** (8.0 GB on disk, lexical only). Warm open p95 1.61 ms (budget +5 ms), cold open p95 5.17 ms (budget +25 ms): within. Hit rates 44 / 65 / 82 % match the LRU model and S-7. Request latency under the 4-client mix is not compared with the 25 ms recall budget (see notes). |
| One agent >= 2,000 acks/s, limits raised | **Missed: 352 to 413 acks/s** (about 5x short), cause found below. |
| 100 agents >= 10,000 acks/s, one writer each | **Missed: 323 to 447 acks/s** (about 25x short), two causes found below. |
| Block-level power-loss test (`dm-log-writes`) | **Blocked**: no `dmsetup`, no device-mapper in the kernel. |

## Fleet

Full scale (load 1.95 at start, 20,000 requests per exponent over 4 clients, 90 % recall and 10 %
`remember`, `max_open` 256, populate 1,314 s). The harness text claims "about 30 GB" at this size;
the measured size is 8.0 GB, because the stores hold no vectors and the estimate is a formula.

| s | hit rate | LRU model | opens | open p50 / p95 ms | request p50 / p95 ms | req/s | RSS MiB | fds | failed |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0.8 | 44 % | 45 % | 11,278 | 10.62 / 17.40 | 40.53 / 87.33 | 93 | 574 | 1,130 | 0 |
| 1.0 | 65 % | 65 % | 7,058 | 9.24 / 14.67 | 24.19 / 66.27 | 144 | 844 | 1,146 | 0 |
| 1.2 | 82 % | 82 % | 3,695 | 8.28 / 13.51 | 10.85 / 52.33 | 215 | 912 | 1,166 | 0 |

| open (100 stores) | open p50 / p95 / max ms | first recall p50 / p95 ms | budget (architecture 8) |
| --- | --- | --- | --- |
| warm (files in the page cache) | 1.15 / 1.61 / 3.28 | 3.63 / 5.65 | + <= 5 ms |
| cold (`posix_fadvise(DONTNEED)`; 278 of 300 drops took effect) | 2.09 / 5.17 / 6.04 | 7.86 / 10.94 | + <= 25 ms |

A smaller run (2,000 x 5,000, 5.5 GB, load 1.07) agrees: hit rates 44 / 65 / 81 %, warm open p95
1.62 ms, cold 2.73 ms (`fleet-2000x5000.md`).

Notes. The in-mix "open" column (8 to 17 ms) is the store manager's open inside a request, including
the eviction it forces; it is not the per-open cost of the warm/cold table, and it is outside the
two first-request budgets, which the second table measures. Request latency in the mix rises as the
miss rate rises and is dominated by the same per-request costs found under Bottlenecks (the
registry lookup and the pipeline-depth scan are on every request, including the 10 % `remember`
share); I did not isolate them in the fleet. RSS (parsed schemas included) and fds scale with the
open set (256 stores); RSS 0.9 GB at s = 1.2 on this run.

## Engine capacity (design A, rate limits off, commit pool 64, load at start in the title)

Run 1 (load 1.19, 20 s per cell, `capacity --designs a`), run 2 (load 2.64, 15 s per cell):

| load | design | run | acks/s | target | p50 ms | p95 ms | p99 ms | busy / failed |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 agent, 16 clients | a | 1 | 352 | 2,000 | 40.97 | 93.11 | 116.82 | 0 / 0 |
| 100 agents, 1 writer each | a | 1 | 367 | 10,000 | 324.22 | 457.95 | 523.34 | 0 / 0 |
| 1 agent, 16 clients | a | 2 | 405 | 2,000 | 34.95 | 82.41 | 108.28 | 0 / 0 |
| 100 agents, 1 writer each | a | 2 | 447 | 10,000 | 272.16 | 360.52 | 419.36 | 0 / 0 |
| 1 agent, 16 clients | b-files | 2 | 423 | 2,000 | 35.54 | 74.33 | 92.54 | 0 / 0 |
| 100 agents, 1 writer each | b-files | 2 | 530 | 10,000 | 241.32 | 411.40 | 473.67 | 0 / 0 |
| both | b-syncfs | 2 | refused | | | | | data root is not its own file system |

Design B shows the same ceiling, so the limit is not the commit design. A bare `fdatasync` of
0.17 ms would allow thousands of group commits per second per lane, and strace counted only about
25 fdatasync and 60 fsync per second during a run: **the disk is not the bottleneck.**

## Bottlenecks (evidence)

Method: `time -v` (CPU), `strace -c -f`, and gdb stack sampling (no `perf` on this VM), then local
experiments (patches reverted, the tree is unchanged; numbers are experiments, not results).

1. **`backpressure::admit` runs `Reads::pipeline_depth` on every write.** It executes
   `SELECT count(*) FROM memories WHERE stage < 4` and
   `SELECT state, count(*) FROM pipeline_jobs GROUP BY state` (`store-sqlite/src/read.rs`, called
   from `core/src/runtime/backpressure.rs:87`). Both are O(backlog). The bench runs no pipeline, so
   every acknowledged memory stays pending and the scan grows through the run; in production the same
   cost appears whenever the pipeline lags. With one client the single lane did 526 acks/s at
   1.8 ms and 1.2 ms of CPU per ack; 17 of 25 gdb samples were in `pipeline_depth`. Skipping it:
   one agent 492 to 3,426 acks/s (target 2,000, would pass).
2. **mmap promotion churn drops reader connections.** `StoreManager::promote` keeps mmap on the 32
   most recently used stores; with 100 agents round-robin every request promotes its store and
   demotes another, and `SqliteStore::tune` then calls `readers.drain_idle()`. Each request's next
   `store.read()` reopens a connection and re-parses the schema, and hundreds of threads sit on
   SQLite's global malloc mutex (about 1,000 of the gdb samples in `pthread_mutex_lock`,
   `sqlite3InitCallback`, `sqlite3Close`). Skipping promotion alone: 100 agents 350 to 2,104 acks/s.
3. **Every request does a registry query under one lock.** `StoreManager::active` calls
   `record()` which runs `SqliteRegistry::store_by_agent` on one registry connection; 551 of about
   790 client-thread samples were in it with bottlenecks 1 and 2 removed. With 1 and 2 removed
   together: 1 agent 3,244 and 100 agents 3,547 acks/s (still 2.8x short of 10,000; the registry lock
   is the next serial point, and 4 cores cap CPU-bound work).

Proposed fixes (not made here, no behaviour change in this package): (a) keep pipeline depth as a
counter maintained at intake and stage completion, or read it from a bounded cache refreshed every
few hundred ms; (b) only call `drain_idle` when a store's mmap setting actually needs the readers
to reopen, or raise `mmap_stores` above the hot set, or apply mmap lazily to new readers; (c) cache
the `StoreRecord` in the manager's entry (invalidate on registry changes) so the hot path does not
touch the registry. Re-measure after each; the 10,000 acks/s target also needs the reference
runner's cores.

## Block-level power loss

`bench blocklevel check` (exit 3): `dmsetup` not on PATH and no device-mapper in `/proc/devices`
(`CONFIG_BLK_DEV_DM`, `CONFIG_DM_LOG_WRITES`). It needs the reference runner (D2). Nothing ran and
nothing was worked around. LazyFS was not touched.

## Scale and extrapolation

The fleet ran at the full reference scale (2,000 x 10,000 memories), lexical only; vectors would
roughly double the disk (evaluation 5) and are not measured. No extrapolation was needed for the
fleet except that the 30 GB estimate in the harness text is 8.0 GB measured. Capacity cells were
the full cells, so the miss is measured, not extrapolated.
