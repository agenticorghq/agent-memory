# M15 · Memory retrieval and concurrent reads

**Hold release.** M15 recovered two answers across 1,584 known
checks. It changed no outcomes on four new histories. The first
comparison was incomplete. A separate replay after repairing four
identity strings left both readers at 129/176, well below the 173
required. Under concurrent load more long requests got their vector
results in time, but the slowest Recall and Capture requests took
longer.

[Architecture](m15-architecture.md) · [Plan and gates](m15-plan.md) ·
[Reproduction](m15-verification.md) · [Scoreboard](m15-scoreboard.json)

## What changed

The reader can follow a local reference within a bounded quotation,
distinguish speakers and separate a stated preference from a claim
about a particular object. Related passages can carry the
[`conversation_context_only` warning](../../agent-memory-interfaces.md)
with an ambiguous status. A caller must still establish the fact.
The episode reader checks the recorded user role, which cannot
independently authenticate a speaker. Event comparisons check the
participants, location and dates of both occurrences. Opposing
orders require separate accounts.

SQLite releases a reader during cold embedding when capacity is
tight. An isolated request can still run lexical search alongside
the encoder. A warm request retains a single checkout. The policy
keeps the existing deadlines, privacy checks and revision validation.
No schema, protocol, model or dependency changed.

## What the evidence supports

| Evaluation | M14 | M15 |
| --- | ---: | ---: |
| 36 previously seen histories | 1,498/1,584 (94.57%) | 1,500/1,584 (94.70%) |
| Four new histories, original input | 101 passed, 144/176 ran | 101 passed, 144/176 ran |
| Same four after identity repair | 129/176 | 129/176 |
| Evidence matrix, each of two stores | 1,887/1,920 | 1,887/1,920 |
| Public positive questions with all target turns at ten | 7/30 | 8/30 |
| Same public measure excluding context warnings | 7/30 | 7/30 |

### New histories

The [first comparison](m15-independent.md) used the frozen M14
`b819dde` and M15 `ae9e0d1` engines. Four setup errors blocked 28
further checks per build. The original fixture lacked the namespace
on each person identifier. The [repair](m15-identity.patch) affected
only those four strings. The replay preserved all 144 overlapping
outcomes and rankings. It cannot replace a complete blind evaluation.

Both readers missed 47 checks on the replay. **44 misses were
abstentions.** Two answers lacked the required source and one
dispute appeared as ambiguity. Neither reader supplied the complete
set of conversation excerpts on any of the 16 checks that required
them. Each withheld evidence on all 44 unsupported factual requests.
All 12 checks after erasure passed. A [preflight](audit-identity-preflight.rs)
now catches the setup error before scoring.

### Previously seen cases

The nine groups use one iteration each. The M14 reference `ac01192`
has identical production and test sources to `b819dde`. The only
changes were two recoveries on the disclosed M14 histories. The
first retrieved the historical preference for a phone call. The
second connected a bakery's flour supplier to its sack return point.
No previous success became a failure.

| Measure on disclosed histories | M14 | M15 |
| --- | ---: | ---: |
| Preferences | 106/108 | 107/108 |
| Linked records | 24/36 | 25/36 |
| Complete primary evidence at ten | 529/612 | 531/612 |
| Correct / all explicit abstentions | 396/481 (82.33%) | 396/479 (82.67%) |
| Evidence exposed on unsupported factual requests | 0/396 | 0/396 |
| Missing required rules | 0/180 | 0/180 |
| Total tokens on 576 shared positive Recall successes | 78,575 | 78,575 |

Of M15's 84 remaining failures, 41 concern time, 15 direct facts,
11 conflicting accounts and 11 linked records. Both stores matched
the prior matrix case by case, including all 192 date projections.
The [public sample](m15-transfer.md) gained one relevant passage
about a preferred brand. It cannot prove which brand the person owns.
Of the 30 positive questions, 21 still returned no turns. Two of five
negative questions returned memories on each build.

## Cost and reliability

The [paired trials](m15-service.md) used fresh release builds,
100,000 records, eight workers and 25 scheduled arrivals per second.
All 12,000 requests completed across both builds. The following
percentiles include wait time and transport.

| Concurrent workload | M14 | M15 |
| --- | ---: | ---: |
| Short Recall p50 / p99, ms | 32.01 / 86.96 | 31.86 / 83.88 |
| Long Recall p50 / p99, ms | 53.72 / 115.63 | 53.59 / 118.16 |
| Long Recall with late vectors | 158/1,800 | 117/1,800 |
| Short / long Capture p99, ms | 30.05 / 35.10 | 36.81 / 43.44 |
| Single-agent durable writes/s | 2,975 | 2,938 |
| 100-agent durable writes/s | 1,744 | 1,787 |

Long requests had fewer late vectors in two of three pairs. Neither
build met the concurrent Recall targets of 25 ms median and 75 ms p99
or the Capture target of 15 ms p99. The single agent exceeded 2,000
durable writes per second. The 100 agents fell short of 10,000.

In the [serial CLI test](m15-scale.md) at 100k, warm M15 Recall met
both targets at 17.37 / 55.95 ms. Cold Recall met the p99 target
at 71.94 ms but exceeded the median target at 30.06 ms.
All six archive runs passed 44/44 on the same history. The largest
vector run peaked at 799.7 MiB including construction. Peak daemon
memory under the two arrival schedules stayed within 512 MiB.
Frequent-term lexical queries still took 11.25 ms p95 against 3 ms.

The [workspace and recovery checks](m15-checks.md) passed 1,111
tests plus all six default exclusions run separately. Fifty forced
process terminations lost or duplicated no acknowledged writes.
Network isolation, block faults, power loss and 20 missing extraction
recordings remain unverified.

## Next decision

Start with the 16 missing excerpts. For each required source, record
whether ingestion retained its speaker and statement, retrieval found
it, verification accepted the claim and the final pack kept the
witness. Use counts and reason codes without private text. Pair
each recovery with a different speaker, denial, wrong time or erased
source. Require fresh histories before revising the quality claim.

Profile encoder queueing and write flush time on the same alternating
schedules. Track Capture and Context alongside Recall so a change
that helps one operation cannot hide delays in another.
