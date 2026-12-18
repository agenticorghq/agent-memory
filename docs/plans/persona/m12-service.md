# M12 · Read isolation and durable throughput

**The mixed workload misses the release targets.** No Context call
failed in these tests on either build. The candidate had 16 more
failed Recall calls than the baseline, all on the long list. The
short list also missed both Recall latency gates. All numbers below
are from paired reruns on the same shared two-core VM. Use those
reruns for comparisons. The earlier published measurements describe
a different run of the worker.

## Scheduled arrivals at 100k

Each cell gives pooled p50 / p95 / p99 in milliseconds, including
the wait for a client worker. Each row covers three paired trials per
build. Each operation has its own denominator.

| Query list | Operation | Attempts per build | M10/M11 | M12 |
|---|---|---:|---:|---:|
| Short | Recall | 1,800 | 31.37 / 46.82 / 82.39 | 32.74 / 51.12 / 90.17 |
| Short | Context | 900 | 3.79 / 7.23 / 20.87 | 3.91 / 8.55 / 27.55 |
| Short | Capture | 300 | 4.73 / 8.75 / 38.28 | 4.89 / 10.50 / 54.53 |
| Long | Recall | 1,800 | 56.35 / 107.19 / 162.39 | 63.12 / 160.41 / 311.62 |
| Long | Context | 900 | 4.99 / 20.21 / 46.40 | 5.59 / 33.19 / 89.91 |
| Long | Capture | 300 | 6.64 / 21.05 / 52.17 | 7.36 / 49.16 / 99.27 |

| Reliability | Short M10/M11 | Short M12 | Long M10/M11 | Long M12 |
|---|---:|---:|---:|---:|
| Failed requests / 3,000 | 0 | 0 | 0 | 16 |
| Recall exceeding 75 ms | 23 | 40 | 447 | 672 |
| Capture exceeding 15 ms | 6 | 9 | 28 | 61 |
| Late vectors | 10 | 9 | 238 | 435 |
| Unavailable vectors | 0 | 0 | 0 | 0 |
| Successful Recall without reported vector degradation | 1,790 | 1,791 | 1,562 | 1,349 |
| Peak daemon RSS in trial order, MiB | 538.4, 456.7, 482.6 | 457.2, 450.0, 487.3 | 525.6, 495.5, 526.9 | 522.8, 508.4, 528.6 |

All 16 failures were `busy` responses with the 100 ms reader
checkout error. They occurred in the third long trial. The long
Recall p99s were 123.45, 246.62 and 161.61 ms on M10/M11 and 108.20,
191.88 and 362.34 ms on M12. The first two pairs favor M12 at p99.
The last pair dominates the pooled regression. The earlier
[diagnostic](m10-m11-performance.md#sqlite-reader-contention) observed
Context failures that the baseline did not reproduce here. We have
no measured reduction in Context failures from this comparison.

On M12 the long Recall p99 for waiting to issue a call was 34.78 ms,
and the reported server duration p99 was 235 ms. Adding percentiles
from different requests would misstate total latency. In the separate
10k test with 70 cold calls per variant, the 32-token baseline variant
had a median of 31.9 ms inside the encoder and 38.0 ms holding the
reader. Median reader hold times for the ≤8 and 16 token groups were
17.6 and 20.9 ms. Reading the revision during privacy validation
avoids another checkout. The long snapshot still spans the embedding work.

### Measurement details

* The [two frozen query lists](m10-m11-performance.md#follow-up-measurement-design)
  use 12–20 and 23–34 encoder tokens respectively. Each trial starts
  with a fresh copy of the same synthetic 100k SQLite store, a warm
  index and the real pinned Granite 384 query encoder. Each call
  launches the release CLI over pinned loopback TLS.
* Seeds 42, 43 and 44 each shuffle 600 Recall, 300 Context and 100
  Capture calls. The client schedules a call every 40 ms with eight
  workers. Order is previous/current, current/previous, previous/current.
  The two builds saw the same operation sequence in every pair.
  Keep the lists separate and retain all scheduled attempts.
* As in M10/M11, the sorted observation at zero-based index
  `floor(q × n)` gives each percentile. Nearest-rank short M12 p99s
  for Recall and Capture were 89.92 and 44.05 ms. The gate decisions
  stay the same. Peak RSS is Linux `VmHWM` for the daemon, excluding
  the client and the separate archive builder.

## Durable writes

The SQLite writer reuses transaction, savepoint and revision
statements and borrows receipt data. It still uses WAL, FULL
synchronization and the same commit and acknowledgment ordering.
This test measures `Remember` through `Engine::handle`, with rate
limits disabled. It uses design A, commit pool 64 and 10 seconds per
cell on fresh stores. The three pairs use the same alternating order
as the mixed test.

| Load | M10/M11 acknowledgments/s | M12 acknowledgments/s | Medians | Target |
|---|---:|---:|---:|---:|
| One agent with 16 clients | 3,095, 2,749, 2,343 | 2,560, 2,763, 3,386 | 2,749 → 2,763 | 2,000 |
| 100 agents with one writer each | 1,322, 1,219, 1,476 | 1,419, 1,314, 1,769 | 1,322 → 1,419 | 10,000 |

There were no busy or failed writes. Throughput on 100 agents rose
in all three pairs. Median throughput rose 7.3% and reached only
14.2% of the target. Bare `fdatasync` p95 varied from 0.44 to 0.72 ms.
The last candidate run had faster storage than its paired baseline.
Treat these rates as provisional until repeated on the reference NVMe
host. Keep each agent's durability boundary intact.

A separate five-second sweep with 100 agents produced 1,720, 1,626,
1,455 and 1,260 acknowledgments/s on M12 at pool sizes 4, 16, 32
and 64. The previous build produced 2,417, 1,451, 1,468 and 1,301.
The M12 p99 at 64 reached 914.93 ms in this sweep. Each setting ran
only once per build. The earlier four-second pilot and RAM-backed
diagnostics also moved in different directions. The pilot and sweep
do not justify a new default. Only the disk trials measure durable
acknowledgments.

## Follow-up test of the reservation

After observing the long-list failure, we varied only the per-store
Recall admission limit in `PoolShared::admits`. Both builds had four
total readers per store, the same global cap and one 100 ms deadline.
The test design published in `d8f2fec`
specified the longer list and three more pairs in the order four/three,
three/four, four/three. The CLI stayed fixed. The three-reader daemon
and the restored ordinary build both matched the original candidate
binary byte for byte. Code generation passed again.

| Follow-up measure | All four available to Recall | Three available to Recall |
|---|---:|---:|
| Failures / 3,000 | 0 | 0 |
| Recall p50 / p95 / p99, ms | 41.90 / 69.96 / 93.88 | 42.07 / 63.64 / 88.98 |
| Context p99, ms | 20.52 | 16.80 |
| Capture p99, ms | 28.79 | 41.68 |
| Late vectors / 1,800 | 41 | 22 |
| Successful Recall without reported vector degradation | 1,759 | 1,778 |
| Peak daemon RSS, MiB | 497.9 | 524.8 |

Neither condition reproduced the original checkout failures. The
identical candidate binary encountered 435 late vectors in the main
long test and 22 in this follow-up. Load on the shared worker can
change substantially between runs. The reservation preserves an
ordinary slot in the per-store pool under the tested saturation
conditions. Its overall service benefit remains uncertain. Keep the
16 timeouts in the release comparison. Repeat on controlled hardware
with reader and encoder tracing before promoting either policy.
