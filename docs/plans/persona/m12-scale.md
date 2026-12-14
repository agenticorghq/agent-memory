# M12 · Scale and verification

The candidate is `facc733`. Except for the [paired service tests](m12-service.md),
these timings compare one M12 run with retained M10/M11 observations
on shared hardware. Differences can include changes in CPU and storage
load. Timings are in milliseconds unless marked otherwise.

## Growing a history

Each size used a new server-backed SQLite process with the same
synthetic history and ordinary scoring. The six fixture digests matched
the prior run. Each engine passed **44/44 at every size and vector
setting**. No case exposed forbidden evidence or missed a rule.
These runs exercise the same history at different sizes. They add
no independent histories to the quality score.

| Memories | Vectors | Recall p50 / p95 / p99 M10/M11 | Recall p50 / p95 / p99 M12 | M12 wall, s | M12 peak, MiB |
|---:|---|---:|---:|---:|---:|
| 1,000 | Off | 2.33 / 4.77 / 9.79 | 2.95 / 6.23 / 11.45 | 4.6 | 32.1 |
| 10,000 | Off | 2.13 / 4.25 / 38.62 | 3.42 / 6.36 / 49.91 | 68.7 | 74.1 |
| 100,000 | Off | 3.70 / 10.49 / 41.48 | 3.98 / 27.99 / 46.22 | 1,461.3 | 406.4 |
| 1,000 | On | 13.38 / 19.97 / 20.74 | 19.63 / 26.88 / 49.30 | 29.5 | 283.1 |
| 10,000 | On | 16.99 / 27.85 / 38.36 | 23.83 / 39.40 / 46.14 | 283.4 | 340.0 |
| 100,000 | On | 23.02 / 50.78 / 53.51 | 25.67 / 54.35 / 71.41 | 2,346.5 | 794.5 |

The archive process builds the history and runs the checks. Its wall
time includes ingestion and settling. At 100k its peak RSS increased
from 793.5 to 794.5 MiB with vectors. The largest observed combined
SQLite database, WAL and shared memory file sizes were 763.7 MiB
with vectors and 378.7 MiB without. These are transient file samples.

The p99 of 31 Recall calls is the maximum. At 100k with vectors, 23
calls used the current view and eight reported `vector_as_of` for a
historical view. Their separate medians were 27.95 and 2.17 ms.
The historical reads lower the pooled median. Mean estimated tokens
across the 31 calls rose from 143.1 to 143.3. The median remained
80 and p99 remained 452. None exceeded 75 ms in the archive process.
The [concurrent service](m12-service.md) exceeded that limit.

## Serial calls through the shipping CLI

Two synthetic stores each received 200 calls per operation. The
model and index were warm. The first Recall pass used distinct
queries and the second reused them. All 2,800 M12 calls across
the seven operation variants and two sizes succeeded.

| Operation at 100k | M10/M11 p50 / p95 / p99 | M12 p50 / p95 / p99 |
|---|---:|---:|
| Recall, first pass | 38.09 / 58.21 / 88.76 | 28.71 / 40.15 / 54.70 |
| Recall, repeated | 21.17 / 35.49 / 60.27 | 16.80 / 25.56 / 65.14 |
| Context | 3.97 / 6.84 / 11.25 | 2.20 / 3.64 / 6.68 |
| Capture | 8.48 / 21.44 / 29.61 | 5.97 / 15.80 / 27.56 |

Mean Recall tokens at 100k stayed at 721.4. Context used 131 tokens
in full and 47 with the matching tag. Brief used 140 and 48.
Serial daemon peak RSS was 294.2 MiB at 10k and 385.0 MiB at 100k.
A separate Linux `wait4` probe measured 50 client processes per build
against the warmed M12 daemon. Median peak client RSS was 2,232 KiB
for M10/M11 and 2,224 KiB for M12.

## Remaining performance checks

* At 10k, frequent-only lexical queries took 11.44 ms p95 against
  a 3 ms target, up from 7.14 ms. Mixed and rare-only p95s were 0.73
  and 0.64 ms. Each class used 300 queries.
* At 10k the rendered 1,000-token, k=20 run took 28.9 ms p95 with
  no reranker and 47.3 ms with the fast reranker. The 12,000-token,
  k=200 run took 34.3 and 56.0 ms respectively. The separate
  model speed test took 462.9 ms for 20 pairs.
* Fusion and packing over both sizes and six query classes took
  1.10 / 1.63 / 3.36 ms at p50 / p95 / p99. One call was late.
  These timings exclude the rest of the operation.
* The 100k Remember test made 100 calls per transport. Local socket
  p99 was 11.51 ms and loopback TLS p99 was 16.79 ms. Both transports
  also completed all 100 calls at 10k. The 20-store fleet test
  with eight open stores reported zero failures at each of three
  Zipf exponents and 307 to 430 requests/s.

## Verification record

The first workspace run exhausted disk space during model copying.
It recorded 692 passes, 290 failures and five ignored tests. The
locked release rerun after reclaiming scratch space used the same
source, model requirement and single test thread. **982 passed, zero
failed and five were ignored.** All five passed in their explicit
runs, including the [50-kill recovery test](m12-controls.md#recovery).
The model reload test and code generation check passed. The CLI
budget test measured a stripped size of 1,657,208 bytes and warm
stub p95s of 4.15 ms over the local socket and 4.64 ms over loopback
TLS. Stub timings exclude retrieval.

The independent evaluation, property tests, legacy extraction replay,
network namespace, device and power-loss controls have separate
outcomes. See the [independent review](m12-independent.md) and
[control results](m12-controls.md) before making a release decision.
