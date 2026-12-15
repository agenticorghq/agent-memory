# M14 · Archive size and engine cost

The M13 and `92a84b2` M14 binaries each passed all 44 checks on
every archive size, with vectors both off and on. Each run used one
settled SQLite server history. The fixture hashes matched between
versions at each size and vector setting. Repeating one history with
more records tests scaling. It gives no additional independent
evidence of language generalization.

## Memory and disk

Process peaks include archive construction and model initialization.
Disk peaks are the largest sampled combined size of SQLite's database,
WAL and shared memory files. All sizes below are MiB. The [live
service measurements](m14-service.md) cover a separate workload.

| Records | Vectors | M13 process | M14 process | M13 disk | M14 disk |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1k | Off | 32.8 | 32.2 | 6.6 | 6.6 |
| 10k | Off | 74.1 | 74.3 | 23.7 | 23.7 |
| 100k | Off | 407.7 | 405.5 | 376.0 | 378.7 |
| 1k | On | 283.5 | 283.1 | 8.6 | 8.6 |
| 10k | On | 339.9 | 339.4 | 44.2 | 44.2 |
| 100k | On | 796.0 | 793.9 | 785.3 | 785.3 |

The 100k runs overlapped other jobs to different degrees. M13
also ran at lower scheduling priority. Do not compare archive wall
times as a speedup. At 100k the vector-on process exceeded 512 MiB
in the runs that included construction. Allow headroom when building
a large archive, even if a steady-state daemon stays below that limit.

## Recall inside M14 archive runs

These are descriptive p50 / p95 / p99 timings in milliseconds across
31 Recall operations per run. Eight were historical requests with
`vector_as_of` degradation. The others used the current snapshot.
With vectors disabled, 23 requests reported `vector_unavailable`.
Preserving the historical boundary takes precedence over serving
a current vector result.

| Records | Vectors off | Vectors on |
| ---: | ---: | ---: |
| 1k | 3.3 / 9.9 / 17.9 | 24.6 / 47.9 / 50.2 |
| 10k | 3.7 / 9.4 / 57.1 | 35.5 / 111.1 / 212.1 |
| 100k | 5.4 / 35.5 / 56.6 | 56.4 / 123.8 / 132.2 |

At 100k with vectors on, current reads had a 62.84 ms median.
The eight historical reads had a 2.62 ms median. Nine of the 31
requests exceeded 75 ms. Both builds signaled one unverified event
span. Mean Recall tokens fell from 143.2 to 120.8 with vectors, and
stayed at 81 without them.

## Lexical retrieval at 10k

Each row measures 300 questions against SQLite. The table shows
p50 / p95 / p99 in milliseconds. The p95 target is at most 3 ms.

| Term frequency | M13 | M14 | M14 mean hits |
| --- | ---: | ---: | ---: |
| Frequent | 10.28 / 18.05 / 30.38 | 8.41 / 14.18 / 60.07 | 50 |
| Mixed | 0.65 / 1.61 / 3.84 | 1.07 / 3.06 / 5.15 | 45.5 |
| Rare | 0.68 / 1.15 / 1.74 | 0.99 / 2.22 / 3.41 | 50 |

The frequent-term p95 decreased but its p99 grew. Only the rare-term
workload met the target on M14. These are single runs. The lexical
index and candidate generation paths were unchanged.

## What occupies a read connection

The local 10k diagnostic uses a SQLite store with 2,000 real stored
embeddings and small perturbations of those embeddings for the
remaining rows. It uses the real model to encode queries. In the
branch breakdown each cell is the p50 / p95 in milliseconds over
70 cold calls in the default configuration.

| Token class | Entire call | Query encoding | Reader held | Reader wait |
| --- | ---: | ---: | ---: | ---: |
| ≤8 | 24.0 / 37.4 | 19.0 / 30.1 | 23.9 / 37.3 | 0.0 / 0.1 |
| 16 | 28.4 / 46.8 | 22.4 / 36.9 | 28.4 / 46.8 | 0.0 / 0.0 |
| 32 | 46.0 / 79.9 | 39.9 / 74.1 | 46.0 / 79.8 | 0.0 / 0.0 |

The read connection was held for nearly the entire local call.
An independent 500-call diagnostic by length measured the following
times. The columns give p50 / p95 / p99 in milliseconds. There
were zero late vectors on the warm passes.

| Token class | Cold | Warm | Cold vectors late |
| --- | ---: | ---: | ---: |
| ≤8 | 25.4 / 35.6 / 73.3 | 7.4 / 11.1 / 14.6 | 3/500 |
| 16 | 29.6 / 50.7 / 86.0 | 7.3 / 11.7 / 18.0 | 8/500 |
| 32 | 49.0 / 79.8 / 86.0 | 9.3 / 15.1 / 22.5 | 25/500 |
| 64 | 54.9 / 78.1 / 81.8 | 8.7 / 13.3 / 19.1 | 19/500 |
| 128 | 56.0 / 78.1 / 81.6 | 11.9 / 19.0 / 24.7 | 21/500 |
| 512 | 57.8 / 81.8 / 85.1 | 15.0 / 21.9 / 31.5 | 73/500 |

These are local engine times. Under the [scheduled load](m14-service.md)
the daemon also has competing requests. Moving encoding outside
the read transaction is a testable hypothesis. The data do not
isolate the cause of the extra timeouts on M14.

## Rendered reads and alternate budgets

The separate 10k scale run used real sentence embeddings, 1,000
entities and 300 calls per cell. The timing columns give p50 / p95 /
p99 in milliseconds. Each byte count is the mean reply size.

| Tokens, k | Reranker | M13 times | M14 times | M13 bytes | M14 bytes |
| --- | --- | ---: | ---: | ---: | ---: |
| 1,000, 20 | Off | 33.9 / 56.1 / 81.0 | 31.4 / 59.3 / 88.2 | 6,530 | 757 |
| 12,000, 200 | Off | 38.5 / 61.4 / 74.6 | 33.9 / 51.0 / 70.1 | 63,988 | 4,145 |
| 1,000, 20 | Fast | 60.8 / 101.6 / 126.6 | 63.5 / 97.5 / 111.2 | 6,530 | 757 |
| 12,000, 200 | Fast | 71.7 / 97.7 / 115.5 | 62.4 / 93.6 / 114.2 | 63,988 | 4,145 |

The substantially smaller M14 responses may reflect rejected evidence.
Use the [quality assessment](m14-results.md) to compare token counts
only on requests that succeeded on both builds.

## CLI and multiple stores

The separate serial CLI test used 200 calls per group against a 100k
store over loopback TLS. The warm pass repeated the cold queries.
Cells give p50 / p95 / p99 in milliseconds. There were no failed
requests in these groups. The [fixed-arrival test](m14-service.md)
shows the effect of concurrent calls.

| Operation | M13 | M14 |
| --- | ---: | ---: |
| Cold Recall | 45.52 / 101.43 / 232.17 | 47.33 / 77.71 / 209.04 |
| Warm Recall | 23.83 / 45.91 / 72.35 | 28.52 / 49.09 / 120.40 |
| Context | 4.45 / 8.96 / 27.59 | 3.52 / 5.18 / 8.87 |
| Capture | 7.89 / 17.45 / 46.58 | 7.37 / 22.74 / 51.21 |

Cold Recall flagged late vectors on ten M13 calls and three M14
calls. Context tokens were 131 full and 47 for a delta on both
versions. Over 50 launches each, peak CLI RSS reached 2,264 KiB
on M13 and 2,240 KiB on M14.

The separate Remember test sent 100 calls per transport and store
size. All completed. At 100k the Unix socket p99 was 165.27 ms
on M13 and 282.29 ms on M14. TLS p99 was 314.62 and 119.87 ms
respectively. The first M13 launch could not find the default build
paths and exited 1, leaving the dependent probes without a store.
The rerun explicitly selected the pinned CLI and daemon. All three
steps completed. The M14 run used explicit paths from the start.

The multi-store benchmark used 20 agents with 1,000 memories each,
eight open stores, two clients and 1,000 requests per distribution.
For Zipf exponents 0.8, 1.0 and 1.2, M13 handled 154, 182 and 220
requests/s. M14 handled 173, 210 and 212 requests/s. All six cells
reported zero failures. See the [scoreboard](m14-scoreboard.json)
for the complete tables and workload identities.
