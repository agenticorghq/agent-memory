# M13 · Release assessment

**Hold release.** M13 passed one additional check on four new
histories. It missed 37, including every conflict and 25 cases where
the agent needed to say it did not know. On previously seen histories
it recovered six cases with no losses. There was no meaningful
improvement in median Recall latency.

| Matched checks | M12 | M13 | Change |
|---|---:|---:|---:|
| First run on four new histories | 138/176 (78.4%) | 139/176 (79.0%) | +1 |
| New negative Recall probes with unwanted evidence | 25/44 | 25/44 | 0 |
| New conflicts identified | 0/4 | 0/4 | 0 |
| New supported checks | 111/120 | 112/120 | +1 |
| All 28 previously disclosed histories | 1,205/1,232 | 1,211/1,232 | +6 |
| Verified durations among 36 displayed pairs on earlier histories | 1 | 8 | +7 |
| Evidence matrix, each store | 1,885/1,920 | 1,885/1,920 | 0 |

The [design](m13-architecture.md) and [protocol](m13-verification.md)
preceded the measurements. The candidate `0644076` includes the
file split in `7725a6f`. The baseline uses the M12 runtime from
`facc733` and the M12 source at `dee96bc` for the new histories.
The application and crate sources match between those M12 revisions.
The [earlier checkpoint](m13-checkpoint.md) describes the interrupted
first run. We rebuilt the revised code and repeated the comparisons.

## What the gains mean

The [six recoveries](m13-controls.md) came from the four histories
first disclosed in M12. Three prevented unrelated answers, one linked
two facts, one recognized a disagreement and one resolved a date.
The initial 704 checks were already perfect. Their score also gives
no extra credit for calculating a day difference when two supporting
observations already suffice. On the [four new histories](m13-independent.md)
only a relative-date lookup improved. The paired results cannot
establish a general gain from four histories.

The new negative failures were the largest problem. Seventeen were
visible in structured evidence and eight more in rendered text.
Four post-erasure reads returned unrelated evidence. The checks found
no designated erased record or text in those responses. All 20
mandatory rule checks passed. There were 13,739 estimated tokens on
63 positive Recall successes common to both builds, exactly the same
cost in each.

The [wording probe](m13-independent.md#a-controlled-test-of-wording)
reproduced one failure on both builds with vectors off. When a store
held a fact about a walnut sideboard, `walnut bench` produced no
answer. Adding a question mark returned the sideboard as supporting
evidence. The same effect occurred in all six object pairs. The
retrieval system needs a stronger check that the source establishes
the requested object and property before calling an answer supported.

## Service behavior

The [paired trials](m13-service.md) used both versions on the same
worker. All 12,000 scheduled calls completed. Reader failures did
not recur on the baseline, so a reduction cannot be attributed to
the new reader policy. Context and Capture tails improved on the
short list and worsened on the long list.

| Measure | M12 | M13 | Target |
|---|---:|---:|---:|
| Short Recall p50 / p99, ms | 26.10 / 61.17 | 26.20 / 61.70 | <25 / <75 |
| Long Recall p50 / p99, ms | 38.37 / 83.19 | 38.48 / 86.86 | <25 / <75 |
| Capture p99 short / long, ms | 22.03 / 17.67 | 16.36 / 28.75 | <15 each |
| Peak daemon RSS short / long, MiB | 507.3 / 474.0 | 456.6 / 515.9 | ≤512 each |
| One agent durable acknowledgments/s | 4,038 | 2,977 | ≥2,000 |
| 100 agents durable acknowledgments/s | 2,609 | 2,241 | ≥10,000 |

A separate single-reader trace at 10k measured median total times
of 14.6, 16.9 and 28.2 ms for up to 8, 16 and 32 tokens. Encoding
took 10.8, 12.9 and 23.8 ms respectively. Median checkout wait was
below the trace's 0.1 ms resolution in each class. Reducing reader
occupancy under contention does little for a cold, uncontended call
that spends most of its time encoding the query.

## Verification

The locked release workspace passed 1,013 tests with zero failures
and five ignored. Code generation passed. The file-size test and
the reader tests for an in-flight write, changed privacy epoch and
deadline all passed. Separate runs passed the model reload, CLI
budget, reranker timing and both latency tests.

All three regular trace runs passed 7,238 checks and skipped 61.
Extended S7, S10 and S11 passed 82, 54 and 122 checks. In-memory S10
passed all 54. An initial missing-model run stopped because the
workspace setting required a model. After removing that setting
only for the intended no-model control, all 54 passed.

Calendar controls retained 72/72 dates and 24/24 abstentions. In
the fixed LongMemEval sample both builds found complete evidence at
ten on 28/30 positives and returned material on 4/5 negatives.
All 13 saved conversation extractions matched M12. The separate
offline extraction replay still lacks 20 recordings. M13 correctly
returned exit 1 after reporting those failures. Network namespace
creation was denied. Block-device fault injection and LazyFS
power-loss tests require another host.

## Follow-up during M14

The resumed M13 archive runs used the preserved `0644076` benchmark.
At 1k, 10k and 100k memories each vector-on and vector-off history
passed 44/44. At 100k the process peaked at 796 MiB with vectors and
408 MiB without them, including construction. Peak observed combined
database, WAL and shared memory sizes were 785.3 and 376.0 MiB.
Other jobs shared the worker. The two large builds took 15,158 and
7,674 seconds and cannot establish comparative speed.

The 50-cycle restart check on the M13 source completed 215,566
presence checks across nine agents. None of the 187,667 acknowledged
writes was missing or duplicated. The storage fault controls above
remain unverified. These results leave the release decision unchanged.
