# M16 · Concurrent Recall, Capture and writes

**Short Recall improved in the pooled sample. Long Recall and
Capture still exceed their limits.** The count of late vectors
across both schedules was 24 on each build. Both completed every
request. The results do not establish an overall speedup.

## Workload

We alternated M15 `ae9e0d1` and M16 `1737097` in three pairs per
schedule on the same two-CPU worker. M15 went first in pairs one and
three. Each trial started with a separate copy of the same indexed
100,000-record SQLite store. We warmed the Granite 384 model and
used the release CLI over loopback TLS. Eight workers received 25
scheduled requests per second for 40 seconds. No build, archive
load or recovery test ran alongside these trials.

Each trial scheduled 600 Recall, 300 Context and 100 Capture calls.
The short and long query lists used 10 and 20 words respectively.
Each cell covers three trials, with 1,800 Recall, 900 Context or 300
Capture requests. All 12,000 scheduled requests are accounted for.
The clock starts at scheduled arrival and stops at CLI completion.
Times are p50 / p95 / p99 in milliseconds, indexed from zero by
`floor(n × q)`, following the [earlier protocol](m15-service.md).

| Operation | M15 rerun | M16 |
| --- | ---: | ---: |
| Short Recall | 26.10 / 35.80 / 74.49 | 25.79 / 34.02 / 69.95 |
| Short Context | 2.94 / 4.84 / 15.59 | 2.91 / 4.44 / 20.63 |
| Short Capture | 3.62 / 8.15 / 38.32 | 3.62 / 5.05 / 41.78 |
| Long Recall | 38.16 / 58.60 / 91.09 | 38.40 / 58.94 / 90.49 |
| Long Context | 2.92 / 6.67 / 14.02 | 2.98 / 6.71 / 18.57 |
| Long Capture | 3.71 / 7.37 / 21.14 | 3.78 / 7.82 / 27.15 |

The Recall limits are 25 ms at the median and 75 ms at p99. Both
M16 medians exceeded the limit. The pooled short p99 cleared the
limit but two individual trials missed. The long p99 exceeded the
limit in all three trials. The worst long M16 call took 188.76 ms.
The server reported short and long Recall p99 of 55 and 80 ms. The
client figures include scheduling, process startup and transport.

| Trial | M15 Recall p50 / p99 | M16 Recall p50 / p99 | Late vectors M15 / M16 |
| --- | ---: | ---: | ---: |
| Short 1 | 26.10 / 77.25 | 25.72 / 82.07 | 4 / 2 |
| Short 2 | 26.50 / 71.38 | 26.52 / 75.98 | 1 / 2 |
| Short 3 | 25.82 / 82.32 | 25.02 / 61.37 | 4 / 0 |
| Long 1 | 38.65 / 95.11 | 38.45 / 93.33 | 3 / 11 |
| Long 2 | 39.01 / 109.96 | 39.38 / 94.00 | 9 / 6 |
| Long 3 | 36.92 / 85.26 | 37.71 / 82.75 | 3 / 3 |

M16 exceeded 75 ms on 15 short and 43 long Recall requests.
M15 exceeded it on 17 and 48. No reader timed out, and no vectors
were unavailable. All nine late short vectors on M15 and four on
M16 count as degraded responses. Long requests went from 15 late
vectors to 20. The M15 baseline itself ran faster than in its original
assessment, which measured 83.88 and 118.16 ms Recall p99. Use the
paired rerun for comparisons.

Capture exceeded 15 ms four times on the short M16 schedule and
five times on the long schedule. With only 300 requests per cell,
a few observations dominate p99. Even with the nearest-rank
definition, M16 took 39.74 ms and 18.73 ms at p99. The server
reported 17 and 12 ms respectively. The current reader made no
change to durable write scheduling.

The largest daemon high-water marks on short and long schedules
were 444.0 and 492.9 MiB for M15. M16 recorded 456.2 and 512.6 MiB.
One M16 trial exceeded 512 MiB by 656 KiB. That trial reached
524,944 KiB. The process measurement includes the store and model.

## Durable write capacity

Design A used a pool of 64. Each case ran for ten seconds in each
of three paired trials. A single agent had 16 clients. Each of the
100 agents had one client. Values are acknowledged writes per second.

| Load | M15 trials | M16 trials | M15 median | M16 median | Target |
| --- | --- | --- | ---: | ---: | ---: |
| One agent | 1,975, 4,427, 3,570 | 3,920, 3,587, 2,694 | 3,570 | 3,587 | 2,000 |
| 100 agents | 2,270, 1,861, 2,352 | 1,928, 2,329, 2,118 | 2,270 | 2,118 | 10,000 |

There were no busy responses or failed writes. Disk flush p95 ranged
from 0.22 to 0.32 ms. The single-agent median cleared its target.
The 100-agent median reached 21.2% of the target and was 6.7% lower
than the rerun of M15. Single five-second M16 trials with pools of 4,
16, 32 and 64 reached 3,203, 2,632, 2,132 and 2,483 writes per second.
M15 reached 3,089, 2,536, 2,094 and 2,323. Variation between runs
is large. These measurements do not identify an optimal pool size.
