# M15 · Concurrent reads and durable writes

**More long requests completed with their vector results.** Under the
[scheduled load](m15-verification.md) that count rose from 1,642 to
1,683 of 1,800. Both builds completed every request. Median Recall
time changed by less than a millisecond on both lists. The long
Recall p99 and both Capture p99 values got worse. The service still
misses the latency targets.

## Release binaries and workload

Compare M14 `b819dde` and M15 `ae9e0d1` on the same two-CPU worker.
Each trial used an independent copy of the same 100,000-record
SQLite store, with the index and Granite 384 model warmed. The shipping
CLI used loopback TLS. Eight workers received 25 scheduled arrivals
per second for 40 seconds. Every trial mixed 600 Recall, 300 Context
and 100 Capture operations. The two query lists had 10 and 20 words
per request. Order alternated between M14 first, M15 first and M14
first. We ran no compilation, crash loop or archive loading during
the measurements.

All 12,000 attempts count. Times run from scheduled arrival to CLI
completion. Pooled p50 / p95 / p99 are milliseconds, indexed by
`floor(n × q)` from zero.

| Operation | M14 | M15 |
| --- | ---: | ---: |
| Short Recall | 32.01 / 50.23 / 86.96 | 31.86 / 51.41 / 83.88 |
| Short Context | 3.79 / 7.73 / 21.89 | 3.74 / 7.47 / 25.41 |
| Short Capture | 4.61 / 9.79 / 30.05 | 4.68 / 9.88 / 36.81 |
| Long Recall | 53.72 / 92.51 / 115.63 | 53.59 / 96.41 / 118.16 |
| Long Context | 4.51 / 12.19 / 27.52 | 4.08 / 10.99 / 28.19 |
| Long Capture | 5.42 / 15.57 / 35.10 | 5.23 / 18.36 / 43.44 |

| Trial | M14 Recall p50 / p99 | M15 Recall p50 / p99 | Late vectors M14 / M15 |
| --- | ---: | ---: | ---: |
| Short 1 | 31.52 / 77.48 | 30.14 / 73.37 | 0 / 1 |
| Short 2 | 30.13 / 75.58 | 31.80 / 83.88 | 1 / 1 |
| Short 3 | 33.31 / 100.42 | 34.23 / 103.72 | 6 / 4 |
| Long 1 | 52.24 / 108.61 | 60.44 / 138.13 | 52 / 64 |
| Long 2 | 54.94 / 124.61 | 45.64 / 111.21 | 61 / 25 |
| Long 3 | 53.64 / 111.07 | 55.08 / 114.60 | 45 / 28 |

## Reliability and resources

| Measurement | M14 short | M15 short | M14 long | M15 long |
| --- | ---: | ---: | ---: | ---: |
| Failures out of 3,000 | 0 | 0 | 0 | 0 |
| Recall without vector degradation out of 1,800 | 1,793 | 1,794 | 1,642 | 1,683 |
| Recall over 75 ms | 30 | 28 | 309 | 267 |
| Capture over 15 ms out of 300 | 7 | 7 | 16 | 18 |
| Peak daemon RSS in MiB | 509.8 | 505.0 | 522.0 | 477.0 |
| Largest sampled WAL in MiB | 3.95 | 3.95 | 4.05 | 4.04 |

The first long trial had more late vectors on M15. The next two
improved. There were no unavailable-vector flags. Both candidate
daemon peaks were within 512 MiB. The WAL was sampled at CLI launch
and completion, so it could have grown larger between observations.

Capture p99 increased on both lists. In long trials the reported
server p99 rose from 17 to 22 ms while the p99 delay before CLI
launch fell from 9.98 to 7.42 ms. The longest M15 Capture spent 89 of
98 ms in the server. Another took 57 ms end to end with only 2 ms
reported by the server. Neither queueing nor the write operation
alone explains every slow call. There are only 300 Capture attempts
per cell. Report the tail risk even though no write failed.

## Why the admission policy changed

A separate complete schedule on the `a4ef046` pilot used the same
protocol. That build yielded the reader during every cold encode,
giving up overlap with lexical search. Before the final comparison
it was replaced with a nonblocking check for reader contention.

| Pilot pair | M14 Recall p50 / p99 | Pilot p50 / p99 | Late vectors M14 / pilot | Reader timeouts M14 / pilot |
| --- | ---: | ---: | ---: | ---: |
| Short | 38.40 / 160.69 | 44.13 / 265.48 | 59 / 103 | 0 / 1 |
| Long | 51.15 / 108.45 | 67.16 / 263.51 | 120 / 275 | 0 / 1 |

The baseline also varied between schedules. The final paired trials
support a smaller rate of vector degradation on this load. They do
not establish a general speedup or a busy-error improvement. The
blocked-reader tests exercise contention directly.

## Durable throughput

Design A used a pool of 64 on the same virtual disk. Each case ran
for ten seconds per trial. Values are acknowledged writes per second.
The single agent has 16 clients. Each of the 100 agents has one.

| Load | M14 trials | M15 trials | M14 median | M15 median | Target |
| --- | --- | --- | ---: | ---: | ---: |
| Single agent | 3,290, 2,869, 2,975 | 3,009, 2,938, 2,833 | 2,975 | 2,938 | 2,000 |
| 100 agents | 1,744, 1,393, 1,842 | 1,727, 1,787, 1,840 | 1,744 | 1,787 | 10,000 |

There were no busy or failed writes. Both builds met the single-agent
target. The 100-agent median reached only 18% of the goal. Separate
five-second M15 trials with pools of 4, 16, 32 and 64 reached 2,045,
1,843, 2,167 and 2,435 respectively. The short trials supply no
evidence that resizing the pool alone can close this gap. Disk flush
p95 varied from 0.37 to 4.00 ms in the paired trials. Small differences
in acknowledgement rate should be treated cautiously.
