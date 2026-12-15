# M13 · Paired service and durable write measurements

**No demonstrated Recall speedup.** All 12,000 calls completed.
Neither build reproduced the reader timeouts observed during M12.
The long list exceeded the Recall target on both versions. The two
short-list M13 trials that exceeded 75 ms at p99 illustrate why a
pooled result alone is insufficient.

The [protocol](m13-verification.md) fixes the builds and workload.
On the recovered worker, each trial started from the same 100k store.
We used the shipping CLI, loopback TLS, a warmed Granite model and
index, eight workers and 25 scheduled arrivals per second. Each trial
had 600 Recall, 300 Context and 100 Capture requests. Both builds
received the same schedules. We alternated M12 then M13, M13 then
M12 and M12 then M13. We used the original short list and the
separate longer list, with three trials each. These comparisons
use fresh measurements of both builds on the same worker. Differences
from earlier absolute timings on another run cannot be assigned to
a code change.

## Latency and resource use

Times are milliseconds from scheduled arrival to client completion.
Each cell gives p50 / p95 / p99 across all three trials. The estimator
takes the sorted element at zero-based index `floor(n × q)`, following
the earlier reports.

| List and operation | M12 | M13 |
|---|---:|---:|
| Short Recall | 26.10 / 35.59 / 61.17 | 26.20 / 35.49 / 61.70 |
| Short Context | 2.99 / 4.50 / 15.90 | 3.07 / 4.62 / 8.38 |
| Short Capture | 3.79 / 5.67 / 22.03 | 3.89 / 6.10 / 16.36 |
| Long Recall | 38.37 / 56.78 / 83.19 | 38.48 / 59.26 / 86.86 |
| Long Context | 3.05 / 5.69 / 9.69 | 3.17 / 6.24 / 12.69 |
| Long Capture | 3.88 / 7.39 / 17.67 | 3.96 / 7.78 / 28.75 |

| Trial measure | Short M12 | Short M13 | Long M12 | Long M13 |
|---|---:|---:|---:|---:|
| Recall p99 in trial order, ms | 66.3, 57.7, 58.0 | 81.8, 84.0, 49.3 | 88.2, 82.0, 82.7 | 87.3, 86.9, 86.9 |
| Recall calls over 75 ms | 12 | 12 | 35 | 49 |
| Late vectors / 1,800 | 6 | 4 | 13 | 16 |
| Successful Recall with no reported vector degradation | 1,794 | 1,796 | 1,787 | 1,784 |
| Failed calls / 3,000 | 0 | 0 | 0 | 0 |
| Peak daemon RSS in trial order, MiB | 453.2, 481.0, 507.3 | 456.6, 454.3, 446.5 | 474.0, 456.6, 460.5 | 485.4, 473.4, 515.9 |

There were no unavailable-vector reports. On the long list, both
builds reported 77 ms server-side p99 for Recall. The scheduling wait
at p99 was 4.01 ms for M12 and 4.68 ms for M13. Percentiles of
components cannot be added to reconstruct the client percentile.

The short-list Capture tail improved. Its evaluation is sensitive
to the estimator with only 300 calls per build. Nearest-rank p99 was
15.75 versus 12.76 ms. The original estimator is still above the
15 ms target for M13. Long-list Capture worsened under both estimators.
The largest M13 daemon peak exceeded the 512 MiB limit by 3.9 MiB.

The [reader tests](../../../crates/agent-memory-testkit/tests/reader_pressure.rs)
use a blocked encoder to check release of the final Recall slot,
fresh evidence, privacy changes and explicit deadlines. Releasing
a slot also delays lexical work on contended cold reads. The paired
service runs do not establish how often that path ran or how much it
contributed. With zero checkout failures on both builds, the earlier
16 failures cannot be counted as 16 fixes.

## Durable acknowledgments

Each pair used new stores with the default durable design, pool 64,
and 10 seconds per case. The first case has 16 clients on one agent.
The second has one writer on each of 100 agents.

| Load | M12 trials, per second | M13 trials, per second | M12 median | M13 median | Target |
|---|---:|---:|---:|---:|---:|
| One agent | 4,038, 4,636, 2,724 | 3,415, 2,977, 2,610 | 4,038 | 2,977 | 2,000 |
| 100 agents | 2,609, 2,689, 1,323 | 2,241, 2,812, 1,885 | 2,609 | 2,241 | 10,000 |

All paired writes completed without busy or failed acknowledgments.
The one-agent rate was lower on each M13 run. The 100-agent median
fell even though M13 was faster in two paired blocks. Virtual disk
results varied considerably. The five-second diagnostic sweep for
100 agents gave M13 rates of 2,789, 2,839, 2,838 and 2,465/s at
pool sizes 4, 16, 32 and 64. No tested size came close to 10,000/s.
Write ordering, commit durability and receipt semantics were unchanged.
Repeat on the reference storage host before choosing a pool size.
