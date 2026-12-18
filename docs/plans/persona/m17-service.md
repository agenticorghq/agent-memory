# M17 · Latency and memory under concurrent load

**The largest observed daemon shrank by 22%.** On long queries
median Recall improved by 2.66 ms and 10 fewer calls missed their
vector deadline. The long tail still exceeded 75 ms in all three
trials. Capture p99 rose on both schedules.

## Scheduled arrivals

Use the paired rerun here for the comparison. The [original M16
trials](m16-service.md) had different outliers. We alternated
M16 `1737097` and M17 `a490083` on two CPUs. M16 went first in
pairs one and three. Each trial started from its own copy of the
same indexed 100k store, with the Granite 384 model warmed up.
No archive, build or recovery workload ran concurrently.

The [timing fixture](../../../crates/agent-memory-testkit/src/latency_store.rs)
embeds 2,000 documents and fills the remaining index with perturbed
copies. Every query uses the real local encoder. The query words come
from the documentation vocabulary. Use these inputs to compare cost
at fixed work. [Quality](m17-quality.md) uses separate histories.

The release CLI made one loopback TLS request per process. Eight
workers received 25 scheduled calls per second over 40 seconds.
Each trial included 600 Recall, 300 Context and 100 Capture requests,
in the same order across builds within each pair. The two query lists
contained 10 or 20 words per request. Each cell below pools three
trials. All 12,000 requests completed. Times include scheduling delay
and measure through CLI exit. We report p50 / p95 / p99 in ms with
zero-based index `floor(n × q)`, as in [M15](m15-service.md).

| Request | M16 rerun | M17 |
| --- | ---: | ---: |
| Short Recall | 25.72 / 35.44 / 65.65 | 25.32 / 35.71 / 60.91 |
| Short Context | 2.87 / 4.03 / 10.74 | 2.98 / 4.19 / 10.55 |
| Short Capture | 3.61 / 5.56 / 15.94 | 3.71 / 5.11 / 31.50 |
| Long Recall | 38.69 / 60.90 / 88.38 | 36.03 / 55.69 / 88.43 |
| Long Context | 3.03 / 6.30 / 13.80 | 3.04 / 5.91 / 12.35 |
| Long Capture | 3.79 / 7.64 / 12.59 | 3.77 / 8.43 / 25.32 |

Both M17 Recall medians missed the 25 ms target. The pooled short
p99 cleared 75 ms, though the first trial exceeded it. The daemon
reported 48 and 79 ms p99 inside the engine, down from 56 and 80 ms.
M17's slowest long request took 158.95 ms end to end.

| Trial | M16 Recall p50 / p99 | M17 Recall p50 / p99 | Late vectors M16 / M17 | Daemon peak MiB M16 / M17 |
| --- | ---: | ---: | ---: | ---: |
| Short 1 | 26.25 / 71.34 | 25.88 / 83.32 | 1 / 3 | 450.1 / 358.9 |
| Short 2 | 25.41 / 70.81 | 24.81 / 56.04 | 1 / 0 | 422.4 / 358.0 |
| Short 3 | 25.45 / 61.38 | 25.07 / 62.23 | 0 / 0 | 432.3 / 350.7 |
| Long 1 | 40.43 / 88.59 | 35.40 / 82.32 | 8 / 1 | 446.4 / 365.6 |
| Long 2 | 38.29 / 89.09 | 36.95 / 91.00 | 6 / 3 | 481.1 / 374.4 |
| Long 3 | 37.61 / 87.74 | 35.40 / 88.43 | 5 / 5 | 459.7 / 371.9 |

Short Recall calls over 75 ms increased from 8 to 9. Long calls over
75 ms fell from 47 to 40. Late vectors count as degraded answers.
Neither build had unavailable vectors or a reader timeout. The
largest daemon high-water mark went from 492,600 to 383,436 KiB.
Every M17 process was below 512 MiB and smaller than its paired
baseline. These measurements cover a warm daemon including the
model. Large [secure cleanup](m17-memory.md) is a separate workload.

## Where Capture lost time

Five of 300 M17 Captures on each schedule exceeded 15 ms, compared
with five short and two long on M16. At this sample size p99 is
the third slowest call. Using nearest rank instead gives M17 p99
of 16.93 and 18.97 ms, still above the target. The corresponding
engine p99 values were 7 and 4 ms using the original convention.

* Four of the ten slow M17 calls exceeded 15 ms inside
  [engine dispatch](../../../crates/agent-memory-core/src/dispatch/mod.rs).
  The longest took 89.6 ms overall and 84 ms in dispatch. The WAL
  grew over that interval. One other slow dispatch saw an unchanged
  WAL size. File length cannot identify a checkpoint or a slow flush.
* The same consecutive pair of Captures at scheduled indices 199
  and 200 in the second trial reproduced a stall on both builds
  and schedules. The first call finished within 5 ms in all four
  runs. The second took 28–56 ms, including 24–51 ms in dispatch.
  No earlier CLI was still running when the second call was due.
* In five of the ten slow M17 calls a previous request had not
  finished by scheduled arrival. Three spent over 15 ms **outside**
  both the initial scheduling delay and timed engine dispatch.
  The latter interval includes process startup, transport, server
  queueing and teardown. No M17 Capture waited 15 ms to start.

Separate the queue, writer acquisition, transaction, sync and reply
times in the next trace. Replay the consecutive writes with normal
background work. These data do not establish which phase caused
the delay. The acknowledgement still requires a durable transaction.

## Durable capacity

Design A used pool 64 for three paired trials lasting ten seconds per
load. One agent had 16 clients. Each of 100 agents had one client.
Values are acknowledged writes per second.

| Load | M16 trials | M17 trials | M16 median | M17 median | Target |
| --- | --- | --- | ---: | ---: | ---: |
| One agent | 4,367, 3,971, 2,017 | 2,579, 3,089, 4,793 | 3,971 | 3,089 | 2,000 |
| 100 agents | 2,225, 2,178, 2,263 | 2,555, 2,560, 2,221 | 2,225 | 2,555 | 10,000 |

No writes failed or returned busy. Disk sync p95 ranged from
0.25 to 0.43 ms in the paired trials. Single-agent throughput
cleared its target in all three M17 trials despite a lower median.
The 100-agent median reached 25.6% of target. A separate five-second
100-agent sweep with pools 4, 16, 32 and 64 reached 2,379, 1,473,
2,240 and 2,358 on M17 and 1,965, 2,425, 2,372 and 2,383 on M16.
The variation across trials precludes choosing a pool from this sweep.
