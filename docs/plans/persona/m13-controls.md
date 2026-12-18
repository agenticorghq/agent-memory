# M13 · What the controls establish

The [protocol](m13-verification.md) fixes the builds and comparison.
This review covers previously seen examples. After the file split,
`0644076` reproduced the `bcecf07` pass results and rankings for the
first 704 checks and both matrix reports byte for byte. The full
comparison below uses `0644076`. The [first independent
comparison](m13-independent.md) measures generalization separately.

## What actually improved over M12?

| Previously disclosed histories | M12 | M13 | Gains | Losses |
|---|---:|---:|---:|---:|
| Original 16 | 704/704 | 704/704 | 0 | 0 |
| M8/M9 | 167/176 | 167/176 | 0 | 0 |
| M10/M11 | 173/176 | 173/176 | 0 | 0 |
| M12 | 161/176 | 167/176 | 6 | 0 |
| All 28 | 1,205/1,232 | 1,211/1,232 | 6 | 0 |

This is a gain of 0.49 percentage points, from 97.81% to 98.30%.
All six gains were on the most recently disclosed set. Three
missing-property probes now produce abstentions. One linked question
now returns both required sources. One lookup for the previous day
now returns the intended action. One disagreement now returns both
reports with a conflict flag. Across these histories M13 still missed
14 temporal checks, four conflicts, two ambiguities and one link.

| Across the same 28 histories | M12 | M13 |
|---|---:|---:|
| Required primary evidence complete at ten | 456/476 | 459/476 |
| Negative Recall probes exposing evidence | 3/308 | 0/308 |
| Explicit UTC day differences among displayed pairs | 1/36 | 8/36 |
| Mandatory rules present | 140/140 | 140/140 |
| Privacy and erasure checks | 112/112 | 112/112 |
| Tokens on 487 common positive Recall successes | 103,378 | 103,354 |

The original 16 histories had no room for a higher pass count.
The [new histories](m13-independent.md) gained only one pass and the
evidence matrix below recovered none. The 98.30% regression score
does not estimate accuracy on a new user's history.

## Connecting two facts

[GraphRAG local search](https://github.com/microsoft/graphrag/blob/main/docs/query/local_search.md)
uses relationships to find relevant passages. For personal memory the
useful test is whether those passages actually support the connection.
Knowing someone owns a set of keys and knowing where that person's
spare bicycle is parked does not tell us where the keys are.

The [Rust implementation](../../../crates/agent-memory-core/src/read/recall/decision/linked.rs)
indexes eligible mentions in both directions for one request. It reuses
the batch already fetched to determine subject scope. The linked search
has at most 24 ranked rows, restricted to fully visible untyped facts
of at most 400 bytes. It considers at most two other entities per
anchor and fetches their names in one batch. Implicit references need
a unique bridge. The request must identify the object, and the second
source must support its location. Competing pairs cause abstention.
This special handling covers certain location follow-ups in English.
It is a limited form of two-step reasoning. A missing candidate or
unrecognized expression can still block a supported answer.

The [public API tests](../../../crates/agent-memory-testkit/tests/evidence_linked.rs)
exercise both stores, including missing and competing pairs, object
substitutions, plans and differences between an author and a payer.
Historical reads stay outside the current alias lookup. No new durable
index needs to be updated when an agent forgets someone.

## What a perfect regression score hides

Fit, confirm, former held-out and original audit passed 176/176 each
on both builds with the server, SQLite and Granite. The fixture
digests, checkpoints and expectations matched. First iterations only.

| Across these 16 histories | M12 | M13 |
|---|---:|---:|
| Required evidence complete in the first ten hits | 272/272 | 272/272 |
| Negative Recall probes exposing evidence | 0/176 | 0/176 |
| Explicit UTC day differences | 1 | 6 |
| Related observations with order and interval unverified | 27 | 22 |
| Witness, arithmetic or warning inconsistencies | 0 | 0 |
| Tokens on the same 288 successful positive Recall calls | 60,724 | 60,706 |

I checked the six calculations against the actions and dates in the
two rendered sources. Four share a template. The extra five verified
pairs represent a narrow gain. Preserve `event_span_unverified` on
the others. The timestamp of a report can be different from the date
of the event. The pass count alone does not measure duration coverage.

## Changing the evidence behind the same question

The [matrix](m8-m9-paired.md) uses 480 question texts in 36 groups.
Both stores matched M12 case by case. Both processes exited 1.

| Expected outcome | In memory | SQLite |
|---|---:|---:|
| Abstain | 960/960 | 960/960 |
| Supply supported evidence | 925/960 | 925/960 |
| Correct, including any requested duration | 1,885/1,920 | 1,885/1,920 |

All 192 requested date projections were correct on each store. All 35
misses were refusals on supported property questions. Only 61 of 96
present properties passed. All 288 missing, split and wrong-subject
controls passed. Two alternate phrasings failed in all 12 domains and
a third failed in 11. Expanding the link search alone cannot resolve an
unrecognized property. A useful next test would vary the requested
property independently of its owner and the form of the value.

## Other configurations

With two iterations of the four fit histories, both stores passed all
checks and reported zero ranking changes. Reopened SQLite retained
176/176 with vectors. The single-history server checks passed 44/44
without vectors, including immediate reads on both stores. Reopening
SQLite without vectors also passed 44/44. Without the server, two hook
checks were unsupported on each store and the other 42 passed. Invalid
sizes returned exit 2. These checks do not add independent histories.
