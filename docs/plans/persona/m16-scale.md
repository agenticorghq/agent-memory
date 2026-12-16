# M16 · Archive scale and local measurements

[Release assessment](m16-results.md) · [Scheduled traffic](m16-service.md) ·
[Reproduction](m16-verification.md) · [Scoreboard](m16-scoreboard.json)

## Same history at three archive sizes

M15 and M16 each passed 44/44 in all six configurations. All 17
primary-evidence checks had the required references at ten on both
100,000-record vector runs. These six trials repeat one settled
SQLite server history. They test how the reader handles a growing
archive. The [independent evaluation](m16-quality.md) uses different
histories and reached only 148/176.

Each row represents 31 Recall requests per build. Latencies are
nearest-rank p50 / p95 / p99 in milliseconds. With 31 requests, p99
is the slowest call. Peaks are MiB, listed as M15 / M16. Process
peaks include the benchmark and its embedded server. Disk values sum
the SQLite database, WAL and shared memory at the largest observed
sample. Sampling can miss brief peaks.

| Records | Vectors | Process peak | Disk peak | M15 Recall | M16 Recall |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1k | Off | 34.7 / 32.7 | 6.6 / 6.5 | 2.51 / 4.33 / 11.13 | 2.63 / 6.79 / 10.85 |
| 10k | Off | 77.0 / 74.6 | 23.7 / 23.5 | 2.77 / 5.79 / 52.51 | 2.23 / 3.85 / 36.41 |
| 100k | Off | 411.6 / 406.4 | 378.7 / 378.7 | 2.98 / 30.18 / 41.15 | 2.48 / 7.89 / 37.74 |
| 1k | On | 285.4 / 283.2 | 8.6 / 8.6 | 18.76 / 28.79 / 29.40 | 13.69 / 20.32 / 20.73 |
| 10k | On | 344.3 / 341.5 | 44.1 / 44.2 | 18.64 / 29.91 / 38.40 | 18.26 / 23.97 / 38.41 |
| 100k | On | 799.7 / 795.0 | 766.1 / 766.1 | 25.08 / 58.65 / 62.75 | 23.31 / 52.57 / 54.43 |

At 100k with vectors enabled, the eight historical requests reported
`vector_as_of` and took 2.30 ms at the median on M16. The 23 current
requests took **25.36 ms at the median and 54.43 ms at p99**. The
M15 values were 27.55 and 62.75 ms. No vector was late in either
run. The full Recall set used 76 tokens at the median and 423 at p95
on both builds. The M16 process exceeded 512 MiB by 283 MiB.

An interruption during the first 100k vector load left no scored
report. We discarded that temporary store and repeated the run from
an empty store with the same executable. Only the completed attempt
and its disk samples are included. All six fixture digests matched
M15. Archive timings come from separate runs under different host
conditions. Use the [paired service trials](m16-service.md) for a
direct latency comparison.

## Query length and embedding cost

Each cell used 500 requests over 10,000 records. Cold requests require
a new embedding. Warm requests repeat queries. Values are p50 / p95 /
p99 in milliseconds. The encoder may truncate long inputs at its
configured limit.

| Input tokens | M15 cold | M16 cold | M16 warm | M16 late cold vectors |
| ---: | ---: | ---: | ---: | ---: |
| ≤8 | 17.6 / 22.4 / 30.2 | 14.4 / 17.4 / 19.5 | 3.9 / 4.4 / 4.8 | 0 |
| 16 | 20.3 / 26.5 / 29.0 | 17.5 / 21.2 / 23.8 | 4.1 / 5.0 / 6.8 | 0 |
| 32 | 33.0 / 41.6 / 46.1 | 29.6 / 35.9 / 46.6 | 5.4 / 6.5 / 8.1 | 0 |
| 64 | 38.4 / 47.3 / 52.7 | 33.3 / 39.4 / 51.2 | 5.8 / 6.5 / 7.4 | 0 |
| 128 | 35.3 / 44.5 / 48.3 | 33.9 / 40.9 / 44.7 | 6.1 / 7.2 / 8.8 | 0 |
| 512 | 33.6 / 44.0 / 48.7 | 34.6 / 38.7 / 47.1 | 8.4 / 10.8 / 12.3 | 1 |

All warm groups met both Recall targets and had no late vectors.
Cold medians exceeded 25 ms at 32 tokens and above. In a separate
70-call baseline at 32 tokens, the median encoder execution time was
25.4 ms against a total of 29.4 ms. Median reader wait was below
0.1 ms. Overlap between operations means the component medians
cannot be added to recover end-to-end latency.

## Retrieval and reranking

The seven 10k scale checks passed. At the default number of candidates,
mean binary-code Recall@50 was 0.9963 for 1,000 held-out sentences
and 0.9953 for 1,000 Natural Questions queries. On 100k passages and
3,452 judged queries, default lexical retrieval scored 0.5297 nDCG@10
and 0.7432 Recall@10. Unwindowed BM25 scored 0.5335 and 0.7505.
The 0.38-point nDCG difference was within the one-point allowance.

A separate SQLite lexical test applied a tighter 3 ms p95 budget,
with 300 queries per class. Frequent terms alone exceeded it at
11.62 ms, versus 11.25 on M15. Mixed terms took 0.75 ms and rare
terms 0.59 ms, versus 1.14 and 0.75 on M15.

The following requests rendered text. Each cell reports 300 calls
in milliseconds, p50 / p95 / p99. Mean response sizes matched.

| 10k request | M15 | M16 | Mean bytes |
| --- | ---: | ---: | ---: |
| 1,000 tokens, k 20 | 20.4 / 29.6 / 42.2 | 15.5 / 20.8 / 46.0 | 757 |
| 12,000 tokens, k 200 | 19.8 / 27.0 / 30.5 | 17.6 / 23.8 / 65.1 | 4,145 |
| 1,000 tokens, k 20, fast reranker | 37.3 / 49.4 / 78.1 | 33.6 / 42.8 / 48.3 | 757 |
| 12,000 tokens, k 200, fast reranker | 38.5 / 52.3 / 63.2 | 34.7 / 44.4 / 55.9 | 4,145 |

The fast cross-encoder added 17–18 ms to M16 median latency.
These calls measure cost. They provide no answer-quality labels.

Fusion and packing took 0.96 / 1.38 / 1.87 ms on M16 across 1,200
calls at 10k and 100k. No call was late. M15 measured 1.23 / 2.22 /
4.19 ms and two late calls. The [isolated verification
measurements](m16-checks.md) cover a smaller part of each request.

## CLI and daemon

Each cell used 200 serial requests through the local client. Times
are p50 / p95 / p99 in milliseconds including transport, with
100,000 records in the store. All requests completed, with no late
or unavailable vectors at this size.

| Operation | M15 | M16 |
| --- | ---: | ---: |
| Context | 1.99 / 2.45 / 6.07 | 1.80 / 2.62 / 5.88 |
| Context with unchanged pinned content | 2.01 / 2.40 / 2.88 | 1.62 / 1.83 / 2.11 |
| Brief | 2.04 / 2.56 / 3.37 | 1.70 / 1.88 / 5.65 |
| Brief with unchanged pinned content | 2.06 / 3.94 / 14.16 | 1.73 / 1.94 / 2.35 |
| Cold Recall | 30.06 / 43.51 / 71.94 | 24.52 / 30.54 / 37.74 |
| Warm Recall | 17.37 / 25.79 / 55.95 | 13.39 / 15.71 / 18.53 |
| Capture | 3.92 / 6.42 / 15.27 | 3.51 / 8.30 / 17.57 |

Cold and warm Recall cleared both targets in this serial 100k run.
Capture remained above 15 ms at p99. On the separate 10k store, both
M15 and M16 reported three late vectors on cold Recall. M16 p99 was
87.05 ms for cold Recall and 44.06 ms for Capture. Performance under
[concurrent load](m16-service.md) also remained outside target.

At 100k, unchanged pinned content reduced Context transmission from
131 to 47 tokens and Brief from 140 to 48. Mean Recall packs measured
711.3 tokens on M15 and 711.4 on M16. Peak daemon memory was 385.9
and 387.6 MiB. A separate paired run of 50 client invocations each
measured the same median peak of 2,348 KiB.

All 400 Remember calls completed. At 100k the Unix socket p99 went
from 14.76 to 17.04 ms, and loopback TLS went from 37.08 to 17.15 ms.
Each transport used 100 calls per size. Disk measurements depend
on this virtual host.

The fleet test used 20 stores, eight open at a time and two clients.
Across three workloads of 1,000 requests each, there were no failures.
Throughput ranged from 347 to 426 requests per second on M16, with
peak reported memory of 85.7 MiB. M15 measured 325–446 requests per
second and 82 MiB.
