# M18 · Latency, memory under concurrent load, and durable capacity

[Results](m18-results.md) · [Architecture](m18-architecture.md) ·
[Scale](m18-scale.md) · [Verification](m18-verification.md)

**M18 eliminated all `174` late vectors across 3,600 scheduled Recall
calls, cut Recall p99 by `61.5%` (short) and `44.8%` (long), brought
Capture p99 under `15 ms` on both schedules, reduced warm daemon peak
RSS by `29.9 MiB`, and scaled 100-agent writes to `10,574 acks/s` on
`/dev/shm` (`5,065 acks/s` on virtual overlayfs).**

## Scheduled arrivals (12,000 calls, paired Linux ARM64)

We alternated frozen Linux ARM64 M17 (`59fc8f2`) and M18 (`a416015`)
across three trials per schedule (`short`: 10-word queries; `long`:
20-word queries) on the same isolated 2-vCPU Linux 6.18.58 container and
fixed indexed 100k fixture (`M17` first in trials 1 and 3, `M18` first in
trial 2). Each trial executed 600 Recall, 300 Context, and 100 Capture
requests at 25 calls/s over loopback TLS with the real local Granite 384
encoder and full hybrid retrieval. All 12,000 requests completed with
zero failures and zero unavailable vectors. Percentiles use zero-based
index `floor(n × q)` via [`tools/m17/summarize.py`](../../../tools/m17/summarize.py).

| Request (pooled 3 trials, ms) | M17 | M18 | Delta (p50 / p99) |
| --- | ---: | ---: | ---: |
| Short Recall (1,800 calls) | 38.59 / 82.81 / 106.78 | **27.49 / 35.77 / 41.06** | **−28.8% / −61.5%** |
| Short Context (900 calls) | 3.74 / 8.35 / 11.06 | **3.59 / 5.66 / 6.89** | −4.0% / −37.7% |
| Short Capture (300 calls) | 5.12 / 10.46 / 21.56 | **4.93 / 7.35 / 11.13** | −3.7% / **−48.4%** |
| Long Recall (1,800 calls) | 48.90 / 90.66 / 106.99 | **34.10 / 45.44 / 59.10** | **−30.3% / −44.8%** |
| Long Context (900 calls) | 4.16 / 8.45 / 13.51 | **3.63 / 5.93 / 8.46** | −12.7% / −37.3% |
| Long Capture (300 calls) | 5.96 / 13.36 / 17.33 | **4.89 / 7.77 / 10.45** | −17.9% / **−39.7%** |

### Per-trial breakdown

| Trial | M17 Recall p50 / p99 | M18 Recall p50 / p99 | Late vectors M17 / M18 | Capture p99 M17 / M18 | Daemon peak MiB M17 / M18 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Short 1 | 44.84 / 114.00 | 28.53 / 41.26 | 40 / **0** | 21.56 / 21.39 | 363.9 / 323.6 |
| Short 2 | 35.36 / 57.04 | 28.36 / 42.75 | 0 / **0** | 105.47 / 11.13 | 342.3 / 324.2 |
| Short 3 | 36.96 / 109.98 | 25.91 / 40.92 | 12 / **0** | 25.06 / 8.01 | 348.6 / 323.7 |
| Long 1 | 56.90 / 106.56 | 34.84 / 50.69 | 65 / **0** | 17.33 / 10.03 | 359.3 / 324.2 |
| Long 2 | 44.74 / 96.57 | 32.68 / 50.63 | 12 / **0** | 18.52 / 10.45 | 356.2 / 334.0 |
| Long 3 | 45.84 / 119.67 | 34.88 / 65.79 | 45 / **0** | 15.00 / 68.43 | 361.6 / 326.9 |

* **Tail elimination on Recall:** M18 recorded **`0 / 3,600`** Recall
  requests over `75 ms` (worst single call `58.78 ms` short, `73.63 ms`
  long) versus **`361 / 3,600`** on M17 (`110` short, `251` long; worst
  `158.98 ms`). Inside the engine, pooled Recall p50 / p99 fell from
  `34 / 97 ms` to `24 / 36 ms` (short) and from `44 / 98 ms` to
  `30 / 51 ms` (long).
* **Capture tail recovery:** Calls over `15 ms` fell from `14 / 600` on
  M17 (`5` short, `9` long) to `2 / 600` on M18 (`1` short, `1` long).
  Engine Capture p99 dropped from `9 / 7 ms` to `4 / 5 ms`.
* **Why it got faster:**
  1. [`granite.rs`](../../../crates/agent-memory-embed/src/granite.rs)
     replaces per-layer heap allocations and rayon dispatch overhead for
     short queries with a single reused activation arena, BF16-pair SIMD
     dot products, L1-tiled `fused_glu`, and SIMD attention.
  2. [`RecallConfig::default()`](../../../crates/agent-memory-core/src/read/recall/mod.rs)
     enables `embed_first = true`, starting the local embedding on the
     embedder thread before opening the lexical/SQLite path so both
     branches overlap cleanly.
  3. [`lanes.rs`](../../../crates/agent-memory-core/src/runtime/lanes.rs)
     executes foreground commits inline (eliminating channel/wakeup jitter
     and isolating foreground `Capture`/`Remember` from background
     ingestion batches), while `CommitPool` replaces mutex-serialized
     slot tracking with a lock-free atomic concurrency permit (`SeqCst`
     waiter handoff).
  4. [`store_manager.rs`](../../../crates/agent-memory-core/src/runtime/store_manager.rs)
     uses an `RwLock` + atomic access/version hot path, `CodeIndex`
     caches loaded state on a fast path, and `WriterSlot` caches
     `synchronous = FULL` rather than re-issuing `PRAGMA synchronous` on
     every transaction.

## Durable write capacity

All runs keep `synchronous = FULL`, `journal_mode = WAL`, and full
`Engine::handle` execution (`0` failed writes across all cells). Bare
container overlayfs `fdatasync` p50 measured `0.28–0.54 ms`, which bounds
absolute disk throughput on this virtual disk.

### 10-second `pool = 64` paired trials

| Storage & Load | Design | M17 acks/s (p50 / p99 ms) | M18 acks/s (p50 / p99 ms) | Delta |
| --- | --- | ---: | ---: | ---: |
| Overlayfs · 1 agent, 16 clients | `a` | 5,053 (2.35 / 14.55) | **5,141** (2.30 / 15.07) | +1.7% |
| Overlayfs · 1 agent, 16 clients | `b-files` | 4,675 (2.31 / 14.05) | **4,728** (2.25 / 13.46) | +1.1% |
| Overlayfs · 100 agents, 1 each | `a` | 4,175 (19.63 / 74.50) | **5,065** (17.65 / **49.76**) | **+21.3% (−33.2% p99)** |
| Overlayfs · 100 agents, 1 each | `b-files` | 4,139 (21.75 / 68.56) | **4,951** (18.07 / **51.32**) | **+19.6% (−25.1% p99)** |
| `/dev/shm` tmpfs · 100 agents | `a` | 7,241 (8.14 / 83.53) | **10,574** (**0.16** / 84.75) | **+46.0%** (clears 10k) |
| `/dev/shm` tmpfs · 100 agents | `b-files` | 7,895 (6.58 / 67.59) | **10,376** (**0.17** / 90.42) | **+31.4%** (clears 10k) |

### 5-second 100-agent pool sweep (overlayfs)

| Pool | M17 `a` / `b-files` (acks/s) | M18 `a` / `b-files` (acks/s) |
| ---: | ---: | ---: |
| 4 | 3,073 / 3,993 | **3,236 / 4,304** |
| 16 | 3,923 / 4,179 | **4,769 / 4,859** |
| 32 | 4,229 / 4,173 | **4,655 / 5,203** |
| 64 | 4,266 / 3,414 | **4,971 / 5,250** |

M18 outperformed M17 at every pool size (`4, 16, 32, 64`) on both designs
`a` and `b-files`. Removing virtual-disk sync latency (`/dev/shm` tmpfs)
shows the engine itself clears **`10,574 acks/s`** for 100 concurrent
agents on 2 vCPUs (vs `7,241` on M17). Dedicated NVMe verification on
the reference runner remains required before accepting the `10,000 acks/s`
hardware budget.
