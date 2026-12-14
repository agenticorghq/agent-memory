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
seed on both builds. Trial order was earlier/candidate, candidate/earlier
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
