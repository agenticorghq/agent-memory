# Regression evidence for M8 and M9

The earlier [first evaluation of M7](m7-audit-results.md) is unchanged.
Once its misses were public, those histories became development material.
This comparison reuses M7's recorded runs and pairs them with `8620d9e`.
Each row has four histories, 44 checks per history and 68 primary ranking
checks. For each pair, the ordered history hashes, expected outcomes,
engine mode, seed, model and scoring procedure match. Count iteration
zero only. Real Granite embeddings ran through a SQLite server.

| Histories | M7 passed | M8/M9 passed | M7 NDCG@10 | M8/M9 NDCG@10 | Mean Recall tokens, M7 → M8/M9 |
|---|---:|---:|---:|---:|---:|
| Fit | 176 | 176 | 0.960 | 0.982 | 197.6 → 162.0 |
| Confirmation | 176 | 176 | 0.949 | 0.960 | 214.2 → 174.8 |
| Former held-out | 176 | 176 | 0.930 | 1.000 | 219.5 → 180.7 |
| Disclosed M7 audit | 144 | 164 | 0.825 | 0.965 | 261.6 → 199.0 |
| **Previously seen checks** | **672/704** | **692/704** | | | |

All 20 changed outcomes were gains. Repeated fit runs on both stores
had no changes in rank order. The reopened SQLite run passed 176/176.
On each store, immediate and settled server checks with vectors disabled
passed 44/44. The in-process variant completed 42 checks per store,
passing 42. The two unsupported operations stay outside that denominator.

## What happened on the disclosed audit

| Measure | M7 | M8/M9 |
|---|---:|---:|
| Temporal checks, including known revision | 28/36 | 36/36 |
| Complete primary evidence at 10 | 60/68 | 68/68 |
| Precision / Recall at 10 | 0.302 / 0.882 | 0.665 / 1.000 |
| MRR / F1 at 10 | 0.800 / 0.401 | 0.947 / 0.727 |
| Empty positive packs | 8 | 0 |
| Correct abstentions on negative Recall | 24/44 | 36/44 |
| Structured or rendered evidence on negative Recall | 20/44 | 8/44 |
| Abstention precision | 0.75 | 1.00 |
| Missed mandatory rules | 0 | 0 |
| Median / p95 Recall tokens | 256 / 495 | 84 / 495 |

The 12 remaining failures include eight unsupported answers, two
ambiguous questions treated as resolved and two disagreements treated
as consistent. All eight prohibited hits were topical distractors in
absence tests. No private or erased source was among those hits.
Abstention precision reached 1.00 because each refusal was appropriate.
The engine still failed to refuse eight requests. Median pack size fell
while the long end of the distribution held steady.

## Regressions caught during development

- Immediate reads exposed a gap between a durable receipt and background
  linking. A past read can now bind a name on the saved version even if
  no node ID existed then. A later alias cannot retroactively establish
  that binding.
- A fact's wording can differ from its predicate. Exact incoming questions
  can use a matching predicate and object from the same triple. Reversing
  a relationship does not establish a state claim about the other party.
- An early property guard reduced complete evidence on the fixed 30
  positive LongMemEval-S questions from 28 to 23. An aggregate can require
  several observations. A date mentioned in a later account may also
  answer a date inquiry. Preserve retrieval in those cases. An explicit
  interval still requires two cited endpoints. A state duration is
  distinct from a count of observations.

See the [public API tests](../../../crates/agent-memory-testkit/tests/evidence_time.rs)
and [paired stress checks](m8-m9-paired.md). The [evaluation contract](m8-m9-verification.md)
reserves a different set of four histories for the independent score.
