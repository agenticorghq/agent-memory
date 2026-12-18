# M17 · Archive scale and local performance

[Service trials](m17-service.md) · [Memory trace](m17-memory.md) ·
[Reproduction](m17-verification.md)

## Scaling one history

All six SQLite server configurations passed 44/44 on both readers.
All 17 primary-evidence checks found the full required set at ten.
These results repeat one settled history at different archive sizes.
The [four independent histories](m17-quality.md) measured generalization
and yielded a lower score. We matched fixture digests across builds.

Times cover 31 Recall requests per row, in milliseconds at nearest-rank
p50 / p95 / p99. Here p99 is the slowest request. Each build ran once
per cell. Comparisons use the [M16 scale run](m16-scale.md), collected
separately. Small differences in these results can reflect run variation.

| Records | Vectors | Peak RSS MiB M16 / M17 | SQLite MiB M16 / M17 | M16 Recall | M17 Recall |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1k | Off | 32.7 / 33.1 | 6.5 / 6.6 | 2.63 / 6.79 / 10.85 | 2.21 / 4.49 / 9.38 |
| 10k | Off | 74.6 / 63.0 | 23.5 / 39.3 | 2.23 / 3.85 / 36.41 | 2.27 / 3.68 / 37.85 |
| 100k | Off | 406.4 / 343.7 | 378.7 / 377.5 | 2.48 / 7.89 / 37.74 | 2.93 / 7.22 / 37.64 |
| 1k | On | 283.2 / 284.1 | 8.6 / 8.7 | 13.69 / 20.32 / 20.73 | 16.25 / 27.02 / 34.20 |
| 10k | On | 341.5 / 294.0 | 44.2 / 79.1 | 18.26 / 23.97 / 38.41 | 19.20 / 36.13 / 39.58 |
| 100k | On | 795.0 / 731.3 | 766.1 / 785.3 | 23.31 / 52.57 / 54.43 | 21.71 / 51.64 / 56.49 |

At 100k with vectors, 23 current Recall requests took 24.61 / 51.64 /
56.49 ms on M17 and 25.36 / 52.57 / 54.43 ms on M16. Eight historical
reads reported `vector_as_of` and took 1.99 ms at the median, down
from 2.30 ms. Neither run had late vectors. The 31 requests used 76
tokens at p50, 423 at p95 and 452 at p99 on both builds. M17's
smaller vector workloads took longer at all three percentiles.

RSS includes the benchmark and embedded server. The 100k vector
peak fell by 63.7 MiB yet exceeded 512 MiB by 219.3 MiB. In the
last seconds, [anonymous RSS grew by 400 MiB](m17-memory.md).
The separate warm daemon used less memory throughout the paired
[scheduled trials](m17-service.md).

The SQLite columns give the largest sampled sum of the database,
WAL and shared-memory file. M16 used a 750 ms sample interval.
M17 sampled every 100 ms at 1k and 10k and every 250 ms at 100k.
Both observers can miss brief peaks, particularly at smaller sizes.
The 100k M17 vector sample included a 400.8 MiB database and a
383.8 MiB WAL. Allow space for both during maintenance. The
different sample rates prevent attributing changes in file peaks
to the new storage settings alone.

## Query length and encoder cost

Each cell used 500 requests against 10k memories. Cold requests
needed a new embedding. Warm requests repeated the queries.
The input lengths precede any encoder truncation. Times are p50 /
p95 / p99 in milliseconds. There were zero late vectors across the
6,000 M17 calls. M16 had one late vector in the longest cold class.

| Input tokens | M16 cold | M17 cold | M16 warm | M17 warm |
| ---: | ---: | ---: | ---: | ---: |
| ≤8 | 14.4 / 17.4 / 19.5 | 13.4 / 16.6 / 19.0 | 3.9 / 4.4 / 4.8 | 4.1 / 4.5 / 5.1 |
| 16 | 17.5 / 21.2 / 23.8 | 16.5 / 22.2 / 26.2 | 4.1 / 5.0 / 6.8 | 4.5 / 5.0 / 5.8 |
| 32 | 29.6 / 35.9 / 46.6 | 26.2 / 31.2 / 36.2 | 5.4 / 6.5 / 8.1 | 5.8 / 6.4 / 6.8 |
| 64 | 33.3 / 39.4 / 51.2 | 30.1 / 34.2 / 37.7 | 5.8 / 6.5 / 7.4 | 5.7 / 6.5 / 7.3 |
| 128 | 33.9 / 40.9 / 44.7 | 31.1 / 37.2 / 41.0 | 6.1 / 7.2 / 8.8 | 6.3 / 6.9 / 8.2 |
| 512 | 34.6 / 38.7 / 47.1 | 29.0 / 39.4 / 45.4 | 8.4 / 10.8 / 12.3 | 8.5 / 9.5 / 11.8 |

Cold medians improved in all six classes. Warm medians increased in
five. In the separate 70-call branch probe at 32 tokens, median
embedding time fell from 25.4 to 22.1 ms. Total median latency
fell from 29.4 to 26.3 ms. Reader wait was under 0.1 ms at the
median. Lexical work overlapped embedding, so adding component
medians would overstate elapsed time. The machine supports AVX-512.
These timings cannot predict the benefit on other processors.

## Retrieval and reranking

All seven 10k scale checks passed. The default candidate budget
achieved mean binary-code Recall@50 of 0.9963 for 1,000 held-out
sentences and 0.9953 for 1,000 Natural Questions queries.
On 100,000 passages and 3,452 judged queries the default lexical
search achieved 0.5297 nDCG@10 and 0.7432 Recall@10. Unwindowed
BM25 scored 0.5335 and 0.7505. This matched M16 and passed the
one-point nDCG allowance.

A separate SQLite lexical test issued 300 queries per class against
10k memories. The frequent-term workload improved from 11.62 to
7.80 ms at p95 but still exceeded its 3 ms budget. Mixed and rare
terms passed at 0.65 and 0.57 ms, down from 0.75 and 0.59 ms.

The table covers text rendering on the 10k store, with 300 calls per
cell. Each build shows p50 / p95 / p99 in ms. Mean response sizes
were unchanged. These timing queries have no answer labels.

| Request | M16 | M17 | Mean bytes |
| --- | ---: | ---: | ---: |
| 1,000 tokens, k 20 | 15.5 / 20.8 / 46.0 | 15.2 / 20.5 / 33.0 | 757 |
| 12,000 tokens, k 200 | 17.6 / 23.8 / 65.1 | 18.0 / 24.2 / 39.2 | 4,145 |
| 1,000 tokens, k 20, fast reranker | 33.6 / 42.8 / 48.3 | 32.2 / 46.8 / 58.4 | 757 |
| 12,000 tokens, k 200, fast reranker | 34.7 / 44.4 / 55.9 | 34.6 / 45.6 / 76.8 | 4,145 |

The fast cross-encoder raised median latency by about 17 ms on
M17. Fusion and packing took 1.00 / 1.65 / 2.60 ms across 1,200
calls at 10k and 100k, up from 0.96 / 1.38 / 1.87 ms. Worst case
increased from 3.35 to 11.35 ms. Neither build reported a late
branch in this test.

## Serial CLI and fleet

Each latency cell covers 200 sequential CLI calls in ms at p50 /
p95 / p99 on a 100k store. The daemon and vector index were warm.
Cold Recall uses new queries and warm Recall repeats them.

| Request | M16 | M17 |
| --- | ---: | ---: |
| Context | 1.80 / 2.62 / 5.88 | 1.68 / 2.11 / 5.39 |
| Context with unchanged pins | 1.62 / 1.83 / 2.11 | 1.73 / 1.95 / 2.33 |
| Brief | 1.70 / 1.88 / 5.65 | 1.77 / 1.97 / 2.11 |
| Brief with unchanged pins | 1.73 / 1.94 / 2.35 | 1.76 / 1.97 / 7.87 |
| Cold Recall | 24.52 / 30.54 / 37.74 | 22.95 / 29.68 / 32.91 |
| Warm Recall | 13.39 / 15.71 / 18.53 | 13.83 / 16.93 / 40.55 |
| Capture | 3.51 / 8.30 / 17.57 | 3.57 / 5.01 / 17.26 |

Both builds met the two Recall targets in this serial 100k run with
no late vectors. Neither cleared 15 ms p99 for Capture. On the 10k
M17 run, three cold requests had late vectors and cold and warm
p99 reached 110.28 and 96.77 ms. Capture reached 32.12 ms. A smaller
store did not guarantee shorter tails on this host.

At 100k, unchanged pins reduced Context transmission from 131 to 47
tokens and Brief from 140 to 48. Recall packs averaged 711.4 tokens
on M16 and 711.3 on M17. Serial daemon peaks were 387.6 and 339.0
MiB. A separate 50-invocation test per build recorded median client
peaks of 2,344 and 2,236 KiB respectively.

Remember completed all 400 calls. At 100k the Unix socket p99 fell
from 17.04 to 13.20 ms. Loopback TLS p99 rose from 17.15 to 22.21 ms.
Each transport used 100 calls per size. Durability timings reflect
this host's virtual disk.

The lexical fleet workload used 20 stores, eight open at a time,
two clients and 1,000 requests per access distribution. M17 handled
269, 334 and 476 requests per second at Zipf exponents 0.8, 1.0 and
1.2 with zero errors. M16 ranged from 347 to 426. Peak reported
memory went from 85.7 to 82.7 MiB.
