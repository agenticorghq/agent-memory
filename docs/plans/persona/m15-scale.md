# M15 · Archive scale and local performance

**All six archive runs passed 44/44 checks, matching M14.** Each
reuses a single settled SQLite server history. The primary evidence
was complete in all 17 ranked checks at 100k with vectors on. Repeating
a history at different sizes tests sensitivity to scale. The
[conversation results](m15-independent.md) measure a separate risk.

The [reference measurements](m15-verification.md) in this report
use M14 `92a84b2` and M15 `ae9e0d1`. The earlier runs had different
background load. The archive inputs matched by hash, but the timings
are descriptive. For causal comparisons use the [alternating
trials](m15-service.md), which used a freshly built M14 baseline.

## Archive cost

Each process peak includes construction and model startup. Disk
values sum the SQLite database, WAL and shared memory at the largest
observed sample. Each timing cell gives p50 / p95 / p99 in milliseconds
on 31 Recall calls. The p99 here is the maximum of a small sample.

| Records | Vectors | Peak MiB M14 / M15 | Disk MiB M14 / M15 | M14 Recall | M15 Recall |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1k | Off | 32.2 / 34.7 | 6.6 / 6.6 | 3.35 / 9.86 / 17.88 | 2.51 / 4.33 / 11.13 |
| 10k | Off | 74.3 / 77.0 | 23.7 / 23.7 | 3.67 / 9.41 / 57.06 | 2.77 / 5.79 / 52.51 |
| 100k | Off | 405.5 / 411.6 | 378.7 / 378.7 | 5.37 / 35.55 / 56.64 | 2.98 / 30.18 / 41.15 |
| 1k | On | 283.1 / 285.4 | 8.6 / 8.6 | 24.57 / 47.93 / 50.20 | 18.75 / 28.79 / 29.40 |
| 10k | On | 339.4 / 344.3 | 44.2 / 44.1 | 35.47 / 111.09 / 212.14 | 18.64 / 29.91 / 38.40 |
| 100k | On | 793.9 / 799.7 | 785.3 / 766.1 | 56.40 / 123.81 / 132.16 | 25.08 / 58.65 / 62.75 |

At 100k with vectors, eight historical requests reported
`vector_as_of` and had a 2.48 ms median. The 23 current requests
had a **27.55 ms median and 62.75 ms p99**. No request in that run
reported a late vector. Recall used 76 tokens at the median and 423
at p95. The process exceeded 512 MiB by 288 MiB, even though the
daemon stayed within that limit on both final arrival schedules.
The sample-based disk readings can miss short peaks during a
checkpoint. Do not infer a storage reduction from the difference.

## Local Recall by query length

These engine tests used 10,000 records and 500 calls per cell.
Cold queries need new embeddings. Warm requests repeat queries.
The local model may truncate long inputs according to its normal
limit. Values are p50 / p95 / p99 in milliseconds.

| Input tokens | M14 cold | M15 cold | M15 warm | M15 cold vector late |
| ---: | ---: | ---: | ---: | ---: |
| ≤8 | 25.4 / 35.6 / 73.3 | 17.6 / 22.4 / 30.2 | 4.5 / 5.1 / 6.9 | 1 |
| 16 | 29.6 / 50.7 / 86.0 | 20.3 / 26.5 / 29.0 | 5.0 / 5.8 / 7.0 | 0 |
| 32 | 49.0 / 79.8 / 86.0 | 33.0 / 41.6 / 46.1 | 6.3 / 8.6 / 10.5 | 3 |
| 64 | 54.9 / 78.1 / 81.8 | 38.4 / 47.3 / 52.7 | 6.8 / 8.5 / 10.0 | 0 |
| 128 | 56.0 / 78.1 / 81.6 | 35.3 / 44.5 / 48.3 | 6.5 / 7.9 / 10.1 | 0 |
| 512 | 57.8 / 81.8 / 85.1 | 33.6 / 44.0 / 48.7 | 10.2 / 18.1 / 22.5 | 0 |

All warm groups met both targets with no late vectors. Cold medians
exceeded 25 ms from 32 tokens upward. A second 70-call probe at 32
tokens measured 30.1 ms median encoder execution and 35.8 ms total.
Reader checkout was below the 0.1 ms reporting resolution at the
median. Encoder work remains the largest measured component on
these isolated calls.

## Retrieval controls

At 10k, 300 SQLite lexical queries per class gave p95 of 11.25 ms
for frequent terms alone, 1.14 ms for mixed terms and 0.75 ms for
rare terms. The M14 reference measured 14.18, 3.06 and 2.22 ms.
Frequent-only queries still exceed the 3 ms budget. On 100,000
Natural Questions passages and 3,452 judged queries the default
lexical shape scored nDCG@10 of 0.5297 and Recall@10 of 0.7432.
Unwindowed BM25 scored 0.5335 and 0.7505. The 0.38-point nDCG gap
passed the one-point limit. Binary-code mean Recall@50 at 10k was
0.9953 on 1,000 Natural Questions queries.

| Rendered 10k request | M14 p50 / p95 / p99 | M15 p50 / p95 / p99 | Mean bytes, both |
| --- | ---: | ---: | ---: |
| 1,000 tokens, k 20 | 31.4 / 59.3 / 88.2 | 20.4 / 29.6 / 42.2 | 757 |
| 12,000 tokens, k 200 | 33.9 / 51.0 / 70.1 | 19.8 / 27.0 / 30.5 | 4,145 |
| 1,000 tokens, k 20, fast reranker | 63.5 / 97.5 / 111.2 | 37.3 / 49.4 / 78.1 | 757 |
| 12,000 tokens, k 200, fast reranker | 62.4 / 93.6 / 114.2 | 38.5 / 52.3 / 63.2 | 4,145 |

The cross-encoder increased median time by about 17–19 ms. These
300-call cells measure cost. Reply size alone cannot establish
whether reranking improved quality.

## CLI and daemon at 100k

The local client ran 200 serial calls per group. All completed.
M15 reported no late or unavailable vectors. These p50 / p95 / p99
times include transport, in milliseconds.

| Operation | M14 | M15 |
| --- | ---: | ---: |
| Context | 3.52 / 5.18 / 8.87 | 1.99 / 2.45 / 6.07 |
| Context with unchanged pinned content | 3.61 / 8.36 / 13.66 | 2.01 / 2.40 / 2.88 |
| Brief | 3.65 / 6.16 / 11.16 | 2.04 / 2.56 / 3.37 |
| Brief with unchanged pinned content | 3.93 / 6.83 / 10.50 | 2.06 / 3.94 / 14.16 |
| Cold Recall | 47.33 / 77.71 / 209.04 | 30.06 / 43.51 / 71.94 |
| Warm Recall | 28.52 / 49.09 / 120.40 | 17.37 / 25.79 / 55.95 |
| Capture | 7.37 / 22.74 / 51.21 | 3.92 / 6.42 / 15.27 |

The unchanged pinned content reduced transmitted Context from 131 to
47 tokens and Brief from 140 to 48 on both versions. Mean Recall
pack size was 711.2 tokens on M14 and 711.3 on M15. The candidate
daemon reached 385.9 MiB. Across 50 client invocations, median peak
client memory was 2,236 KiB on M14 and 2,348 KiB on M15.

The separate Remember test used 100 calls per transport and store
size. All 400 calls completed. At 100k the M15 p99 was 14.76 ms over
a Unix socket and 37.08 ms over loopback TLS. The fleet test exercised
20 stores with eight open and two clients. All three 1,000-request
runs completed, with 325–446 requests per second and peak reported
memory of 82 MiB. See the [scoreboard](m15-scoreboard.json) for the
10k CLI timings, fleet hit rates and the 12 fusion measurements.
