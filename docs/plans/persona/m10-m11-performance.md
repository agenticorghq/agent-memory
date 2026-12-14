# M10 and M11 · CPU and memory measurements

The measured candidate is `9ad0007`. The paired comparison used the
previous M8/M9 binaries and the same synthetic 100,000-memory database
image for each run. Counts and limits are in the [verification plan](m10-m11-verification.md).
Keep the short mixed workload as the primary performance gate.

## Scheduled arrivals on the original query list

Each build served 3,000 scheduled operations across three fresh trials.
A new CLI process called the daemon over pinned TLS on loopback every
40 ms. The client measured time from the scheduled start, including any
delay waiting to issue the call. Eight workers could overlap. A shuffled
trial used 600 Recall, 300 Context and 100 Capture calls with the same
seed on both builds (42, 43 and 44). The short queries are from the
[M5 timing list](m5-results.md#paired-100k-loopback-measurement).
The store has synthetic vectors and the query encoder uses the pinned
Granite 384 model. Trial order was earlier/candidate, candidate/earlier
and earlier/candidate. All 6,000 calls completed and no embedding model
was unavailable.

| Operation | Earlier p50 / p95 / p99, ms | Candidate p50 / p95 / p99, ms |
|---|---:|---:|
| Recall | 26.21 / 35.61 / 44.92 | 27.23 / 36.66 / 51.10 |
| Context | 3.08 / 4.71 / 8.36 | 3.16 / 4.63 / 9.70 |
| Capture | 3.91 / 5.46 / 8.14 | 4.05 / 6.28 / 14.29 |

**Recall missed the 25 ms median target.** The median was higher in
all three paired blocks. Block differences were +1.90, +1.23 and
+0.06 ms. The mean paired difference was +1.07 ms. With only three
blocks this is a description of these trials. Both builds met the pooled
Recall p99 target of 75 ms. The candidate had three late vector results
versus two on the earlier build. Capture stayed below 15 ms at the
pooled p99 but exceeded that threshold at the p99 in two individual trials.
Eight candidate Recall requests exceeded 75 ms, up from five. The
slowest took 112.21 ms. Both builds had two Captures over 15 ms.

The median server-reported Recall duration rounded to 23 ms on both
versions. Its p99 rose from 39 to 46 ms. Median delay before the client
started moved from 0.187 to 0.194 ms. Median reply length held at 721
estimated tokens. These observations locate a tail regression within the
server. They do not isolate the cause of the median difference.

**Daemon peak RSS met the 512 MiB target.** Linux `VmHWM` by trial
went from 541.1, 546.7 and 542.7 MiB to 479.5, 446.4 and 456.3 MiB.
These values cover the daemon, including the model and resident database
pages. The benchmark process that grows a new archive has a different
memory footprint.
See the [scale and write measurements](m10-m11-scale.md) for the
separate serial tests, archive sizes and multi-agent results.

## Encoder width

The [query width example](../../../crates/agent-memory-embed/examples/query_width.rs)
runs real Granite 384, rotates the order of the lengths and excludes
the Recall cache. The table gives the median of three per-run medians,
each from 40 warmed calls. Width includes special tokens.

| Encoder tokens | Earlier, ms | Candidate, ms |
|---:|---:|---:|
| 8 | 9.89 | 9.35 |
| 16 | 12.60 | 12.35 |
| 24 | 16.64 | 16.30 |
| 25 | 27.45 | 21.01 |
| 32 | 30.55 | 22.82 |
| 33 | 30.84 | 25.25 |
| 34 | 30.95 | 25.86 |
| 35 | 31.62 | 30.98 |

The standalone process peaked at 389.7–394.8 MiB on the earlier build
and 281.2–281.3 MiB on the candidate. The load path now decodes the
tokenizer before allocating the encoder. The query kernel uses bounded
tiles through 34 tokens on eligible CPUs. Both the general path and the
document path remain available. Neither the query cap nor the model
changed.

## Follow-up measurement design

Tokenizing the original list showed **all** 600 Recall requests in each
trial used 12–20 encoder tokens. None reached the newly accelerated
range. The short-query result above stands. To test whether the
isolated improvement reaches the full service, run a separate workload
after the scheduled suites. For each of the 1,000 ten-word query lines,
append the line 500 places ahead, wrapping at the end. Use the same
first 600 positions, three schedules and build order. The existing
32-token content cap still applies. Under the pinned tokenizer, 555 of
these 600 longer queries reach 25–34 tokens. The other 45 use 23 or
24 tokens. Report all 600 together as an exploratory test. Do not mix
these trials into the primary performance gate.

### Diagnostic for failed requests

The first pair of longer trials recorded 35 failed operations on
M8/M9 and 28 on M10/M11. The original timing client retained elapsed
time, success and degradation flags, but omitted error codes. Preserve
those runs in full. After all three pairs, repeat the first schedule
once on each query list and each build, recording the response error
code for failures. Use seed 42, 25 arrivals/s, the same store image
and the same eight-worker client. Run short M10/M11, short M8/M9,
long M8/M9, long M10/M11 in that order. This gives a nearby check of
short-query performance on a shared VM and a way to identify errors
if they recur. It cannot retroactively identify the cause of an
earlier failure. Keep the four diagnostic runs out of both comparisons.

## Longer-query results

**Fewer vector delays, still unreliable at this rate.** Across three
pairs, 892 of 1,800 candidate Recall attempts succeeded without a
reported vector problem (49.6%), up from 444 (24.7%). The candidate
had a lower median in each pair. The pooled p99 rose by 60 ms.
Every attempt counts in the time distribution, including errors.

| Operation | Attempts per build | M8/M9 p50 / p95 / p99, ms | M10/M11 p50 / p95 / p99, ms | Failed earlier / candidate |
|---|---:|---:|---:|---:|
| Recall | 1,800 | 99.17 / 354.25 / 588.44 | 89.95 / 345.59 / 648.48 | 50 / 38 |
| Context | 900 | 13.57 / 134.05 / 294.29 | 9.07 / 99.25 / 289.85 | 22 / 19 |
| Capture | 300 | 15.97 / 128.47 / 284.13 | 12.83 / 116.56 / 245.45 | 0 / 0 |

* **Vector completion.** Late vector results fell from 1,306 to 870.
  None of these overlapped with failed operations. Neither build
  reported unavailable vectors. These flags describe service delivery.
  The synthetic workload has no labels for answer quality.
* **Waiting.** The candidate's p99 delay before starting Recall was
  109.64 ms. Its p99 server duration was 498 ms. Queueing alone cannot
  explain the result. Among successful candidate Recall calls, p50
  was 89.15 ms and p99 was 577.58 ms. These include degraded calls.
* **Memory.** The earlier daemon peaked at 577.2, 571.8 and 661.8 MiB.
  The candidate peaked at 519.6, 497.3 and 557.7 MiB. Two of its three
  trials exceeded 512 MiB on this workload.

The short and longer query runs took place at different times on a
shared worker. Pairing controls the input and schedule within each
workload. It cannot attribute the entire difference between workloads
to query length. Neither the isolated encoder improvement nor the
longer-query median offsets the primary regression.

## What failed under load

The [diagnostic design](#diagnostic-for-failed-requests) was frozen at
`2d2c1f4`. Each row below is one extra trial of 1,000 scheduled calls,
including 600 Recall requests. All 56 failed requests returned `busy`.
None of the 400 Captures failed.

| Workload and build, in run order | Recall p50 / p95 / p99, ms | Late vectors | Busy Recall | Busy Context |
|---|---:|---:|---:|---:|
| Short M10/M11 | 36.88 / 61.90 / 102.75 | 5 | 0 | 0 |
| Short M8/M9 | 83.52 / 275.65 / 550.89 | 202 | 6 | 1 |
| Longer M8/M9 | 125.42 / 411.72 / 579.11 | 515 | 22 | 4 |
| Longer M10/M11 | 119.36 / 404.10 / 540.82 | 461 | 9 | 14 |

Even the short workloads were slower in this block than in the primary
runs. A single block on a shared VM cannot separate host variability
from changes in service demand. The failure codes apply only to these
additional trials. The original measurements remain unchanged.

### SQLite reader contention

A final, candidate-only check replayed the longer list under seed 43.
It compared each `busy` response message directly with the
[reader checkout error](../../../crates/agent-memory-core/src/storage.rs#L66).
This diagnostic used the same image, 25 arrivals/s and eight client
workers. It was outside the paired trials. **Every one of 142 failures
matched the 100 ms reader timeout.** There were 98 failed Recall calls
out of 600 and 44 failed Context calls out of 300. All 100 Captures
completed. A further 471 Recall calls reported a late vector.
Recall took 222.95 / 866.16 / 1,179.69 ms. Its p99 delay before client
start was 509.78 ms. This was the most congested run, so the magnitude
should be treated as an overload observation.

The [SQLite reader pool](../../../crates/agent-memory-store-sqlite/src/readers.rs)
can report the same error at the per-store and global limits.
[Recall](../../../crates/agent-memory-core/src/read/recall/mod.rs#L145)
opens its snapshot before starting the vector branch and can hold a
reader while waiting for the embedding. The diagnostic identifies
where requests failed. It cannot say which limit was reached or how
much of the hold time went to embedding, SQLite or other work.

Measure checkout wait, connection hold time, embedding queue time and
compute time separately. Test bounded query preparation before reader
checkout where the privacy and cache keys permit it. Compare against
reserving capacity for Context. Each candidate must retain a single
consistent evidence snapshot, check deletion and policy at delivery,
and count queueing from the original arrival. Increasing the timeout
alone could move failures into the latency tail.

## Distance scan in isolation

An isolated harness used the two revisions' unchanged `popcount.rs`
files and the same filtering, histogram and tie logic. It checked the
exact ordered shortlist for 16 synthetic queries under two filters
on 100,000 six-word codes, keeping 640 candidates. The dense filter
admitted about 30/32 rows and the sparse filter about 1/32.
For timing, build order alternated over 14 batches of 16 lookups.
The table gives the median batch time per lookup, in milliseconds.

| Admitted rows and queries | M8/M9 | M10/M11 |
|---|---:|---:|
| Dense, repeated | 0.535 | 0.420 |
| Dense, different | 0.744 | 0.578 |
| Sparse, repeated | 0.627 | 0.472 |
| Sparse, different | 0.602 | 0.517 |

The measured median savings were below 0.2 ms in every case. The
batch ranges overlap. The [code-index tests](../../../crates/agent-memory-core/src/runtime/codes/tests/oracle.rs)
check exact distances and output against an independent implementation.
For end-to-end decisions use the service results above.
