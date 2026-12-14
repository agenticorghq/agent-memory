# M13 · What the controls establish

The [protocol](m13-verification.md) fixes the builds and comparison.
This review covers previously seen examples. It measures the combined
candidate `bcecf07` against M12. It cannot isolate the effect of any
one algorithm.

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
