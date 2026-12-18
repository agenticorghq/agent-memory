# M10 and M11 · release assessment

**Hold release.** Four new histories produced **156 passes in 176
checks**. The minimum was **173**. The daemon met its memory budget,
but the primary Recall median rose to **27.23 ms**. Keep the candidate
on the engineering branch. A host should still check the cited sources
before using an answer to change a plan, preference or commitment.

| Measure | M8/M9 | M10/M11 | Decision |
|---|---:|---:|---|
| First run on four new histories | 154/176 | 156/176 | Below 98% |
| Negative Recall requests returning unsupported evidence | 10/44 | 7/44 | Must be zero |
| Disagreements correctly flagged | 0/4 | 0/4 | All four require review |
| Mandatory rule checks | 20/20 | 20/20 | Passed on these histories |
| Privacy and erasure checks | 16/16 | 16/16 | Passed on these histories |
| Known checks across 20 histories | 846/880 | 872/880 | 27 gains and one loss |
| Controlled questions per storage backend | 1,885/1,920 | 1,885/1,920 | 35 supported answers withheld |
| Mixed Recall p50 / p95 / p99 at 100k, ms | 26.21 / 35.61 / 44.92 | 27.23 / 36.66 / 51.10 | Median above 25, p99 below 75 |
| Mixed small Capture p99, ms | 8.14 | 14.29 | Below 15 pooled, above in two candidate trials |
| Maximum mixed daemon RSS, MiB | 546.7 | 479.5 | Below 512 on all three candidate trials |
| Durable acknowledgments/s for one agent | 3,055 | 5,177 | Above provisional target of 2,000 |
| Durable acknowledgments/s for 100 agents | 1,949 | 2,168 | Below provisional target of 10,000 |

The release comparison uses the [architecture](m10-m11-architecture.md)
and [verification plan](m10-m11-verification.md) published before
implementation. The integrated engine is `9ad0007`. The earlier engine
was `8620d9e`, with the independent comparison built at `a244a22`.
Both new milestones affect the evidence an agent sees, so their results
are measured together. The [scoreboard](m10-m11-scoreboard.json)
includes denominators, per-category results, paired changes, timings,
build hashes and execution failures.

## What changed for a long-running host

* **Evidence.** Recall now checks whether a value belongs to the
  requested property in a local observation. It compares aligned
  accounts and keeps competing witnesses together when it recognizes
  disagreement. A pack that would show just one side can withhold both.
  Policy still applies when the fact is missing.
* **Time.** Protocol 1.3 adds `event_span_unverified`. Two relevant
  observations can be useful without establishing an order or interval.
  Use only a structured `event_span` with both cited sources for UTC
  calendar arithmetic. See the [host guide](m10-m11-host.md).
* **Local cost.** Loading the tokenizer earlier reduces transient
  allocation overlap. The CPU encoder extends its short-query path
  through 34 tokens on eligible machines. The 384-bit scan retains
  exact distance and ordering checks. The model, content limit, data
  format, durability settings and privacy checks remain in place.
  No new runtime dependency or migration is required.

## Why the score is still too low

The [known checks](m10-m11-regression.md) reached **99.09%**.
The [new histories](m10-m11-independent.md) reached **88.64%**.
They measure different things. Do not combine their denominators or
treat the 176 correlated checks as independent people.

On the first evaluation, three unsupported answers disappeared and
one previously successful linked question lost its evidence. The net
gain came from one history. The remaining 20 misses were seven
unsupported answers, four missed disagreements, eight temporal
abstentions and one linked question. All four disagreements already
had both sources in the first three results.

| Category | Known M8/M9 | Known M10/M11 | New M8/M9 | New M10/M11 |
|---|---:|---:|---:|---:|
| Missing detail | 43/60 | 60/60 | 2/12 | 5/12 |
| Ambiguity | 15/20 | 19/20 | 4/4 | 4/4 |
| Disagreement | 15/20 | 19/20 | 0/4 | 0/4 |
| Linked facts | 20/20 | 20/20 | 4/4 | 3/4 |
| Time | 153/160 | 154/160 | 24/32 | 24/32 |
| Remaining eleven categories | 600/600 | 600/600 | 120/120 | 120/120 |

The missing-detail category is a subset of the 44 negative Recall
checks in each four-history suite. Other negatives test source, time
and privacy restrictions. Full per-category counts are in the scoreboard.

Of 46 explicit abstentions, 37 were correct. On the 63 answerable
Recall requests both builds passed, both used 13,514 estimated tokens.
Lower average token use across the whole new set partly reflects lost
evidence. The [paired controls](m10-m11-checks.md) also show how often
a change of property name causes a false abstention.

## Performance and reliability

The [paired traffic study](m10-m11-performance.md) is the decision
workload. All original queries fell below the newly accelerated width.
The [longer-query follow-up](m10-m11-performance.md#longer-query-results)
exposed a further limit. With 25 arrivals per second, **57 of 3,000
operations failed** and **870 of 1,800 Recall calls** reported late
vectors. Only 892 Recall attempts succeeded without a reported vector
problem. Peak daemon RSS rose above budget in two trials.

In a [separate overload diagnostic](m10-m11-performance.md#sqlite-reader-contention),
142 reads failed while waiting for a SQLite reader, including 44
turn-start Context requests. The diagnostic identified a failure mode
that affects the agent's ability to recover its operating context.
The earlier paired trials recorded no error messages, so their failures
cannot be attributed to this cause from the data available.

In the [scale tests](m10-m11-scale.md), one familiar history retained 44/44
checks at every size up to 100k, both with and without embeddings.
This tests interference from a large archive. It tells us little about
new people or novel requests.

The locked release workspace passed **945 tests**. Each of the five
opt-in tests also passed when run separately. Generated files matched.
Across 50 forced process kills, the test observed zero lost or duplicate
acknowledgments among 123,050 writes to nine agents. The [control
report](m10-m11-checks.md) lists skipped trace checks, hardware limits
and transfer tests. Physical power loss, block faults and isolated
network tests still require a suitable host. All 20 legacy extraction
jobs lacked replay data. A separate replay of 13 saved responses
preserved the previous validator results, including weak citation
support. Keep automatic personal updates under review.

## Next engineering decisions

1. **Check the proposition before accepting an answer.** Model the
   subject, property, unit, action, polarity and qualifying context of
   each claim. Compare both witnesses and test a change of wording
   against removal of the requested value. Require independent evidence
   for each part of a linked request. Preserve the existing snapshot
   and eligibility checks.
2. **Separate finding events from certifying an interval.** Evaluate
   endpoint identity and action matching on paraphrases, reversed order,
   future plans, repeated actions and missing endpoints. Require two
   unambiguous dated witnesses before computing an interval.
3. **Protect turn-start Context under load.** Measure how long Recall
   holds a SQLite reader while waiting for query embeddings. Test
   bounded preparation and reader capacity for Context on both query
   lists. Alternate builds on identical stores. Repeat durable write
   and fault tests on reference storage before changing batching.
4. **Freeze another independent evaluation before iterating.** The
   176 questions in this report are now disclosed. Keep them for
   regression tests and evaluate transfer on different histories.
   Require complete extraction replay data and inspect job failures
   even when the command exits successfully.
