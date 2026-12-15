# M14 · Retrieval evidence and release decision

**Hold release.** The reader stopped showing five unsupported facts and
withheld nine previously supported answers in four new histories. It
scored **153/176**, below M13's 157 and the minimum of 173. It also
lost 21 complete answers on the fixed LongMemEval sample. In every
one of those losses the correct turns reached the verifier.

[Machine-readable scoreboard](m14-scoreboard.json) ·
[Service performance](m14-service.md) · [Archive and engine cost](m14-scale.md)

## Which build the numbers describe

| Source | Evidence |
| --- | --- |
| `0644076` and `c6ff401` | M13 baseline. Same engine sources. The former supplied the existing regression and service binaries, the latter the new independent comparison. |
| `88bab2b` | First M14 reader. Only this build was evaluated on the new histories before disclosure. |
| `92a84b2` | Reader after corrections from ordinary tests. Used for the full engineering measurements, service comparisons and archive runs. |
| `ac01192` | Follow-up after a separate timing check exposed a missing event pair. Tested on the complete workspace and rerun on all 36 histories and both matrices. |

The later builds preserved all 1,584 individual outcomes across the
36 histories. Those reruns are regressions. They do not increase the
number of independent histories. The [first comparison](m14-first-pair.json)
and [verification procedure](m14-verification.md) preserve the distinction.

## What was implemented

The [reader](m14-architecture.md) compiles questions into a bounded
plan. It checks which entity, time, role, object or condition must be
supported by visible evidence. It can select a documented disagreement,
a linked pair of sources or two dated events. A separate local trace
counts records before verification, after selection and after packing.
It carries no text or source identifiers. No storage migration, remote
read, new embedding dependency or wire change was introduced.

The [local learning experiment](m14-development.md) trained a classifier
on synthetic counterexamples. Its eight signed bytes of weights gave
the same decisions as a deterministic rule on all 128 combinations of
its binary features. All four variants struggled outside the training
grammar. The experimental classifier remains offline. Production uses
the deterministic check for this step.

## First independent comparison

| Criterion | M13 | M14 |
| --- | ---: | ---: |
| All checks executed | 176 | 176 |
| Passed | 157 (89.2%) | 153 (86.9%) |
| Answerable requests passed | 111/120 | 102/120 |
| Expected absence passed | 43/48 | 48/48 |
| Ambiguity | 3/4 | 3/4 |
| Conflict | 0/4 | 0/4 |
| Negative factual Recall exposing evidence | 5/44 | 0/44 |
| Correct among explicit abstentions | 39/51 (76.5%) | 44/66 (66.7%) |
| Complete primary evidence at 10 | 56/68 | 46/68 |
| Primary F1 at 10 | 0.629 | 0.642 |
| Primary NDCG at 10 | 0.803 | 0.676 |
| Primary MRR at 10 | 0.794 | 0.676 |
| Tokens on 54 shared positive successes | 11,875 | 5,525 |
| Mean / p95 tokens on those successes | 219.9 / 518 | 102.3 / 142 |

M14 abstained correctly five more times but made 15 more explicit
abstentions overall. The loss of supported answers explains why
abstention precision fell. The 53.5% token reduction on common
successes excludes requests that only one version answered. It does
not establish downstream answer quality.

| Category | M13 | M14 |
| --- | ---: | ---: |
| Absence | 7/12 | 12/12 |
| Direct fact | 4/4 | 1/4 |
| Linked records | 4/4 | 2/4 |
| Preference | 12/12 | 10/12 |
| Temporal | 23/32 | 21/32 |
| Temporal revision | 4/4 | 4/4 |
| Ambiguity | 3/4 | 3/4 |
| Conflict | 0/4 | 0/4 |
| Future evidence | 8/8 | 8/8 |
| Capacity | 24/24 | 24/24 |
| Context hydration | 4/4 | 4/4 |
| Hook relevance | 4/4 | 4/4 |
| Hook sanitization | 4/4 | 4/4 |
| Privacy and erasure | 16/16 | 16/16 |
| Prospective memory | 16/16 | 16/16 |
| Source eligibility | 24/24 | 24/24 |

The first table groups requests by expected answer status. The
second uses scenario categories. For example, 12 absence scenarios
are part of a larger set of requests expecting absence. The
[case analysis](m14-independent.md) describes the uncertainty in a
sample of four correlated histories.

## Regression and transfer checks

| Control | M13 | M14 |
| --- | ---: | ---: |
| Prior 32 histories | 1,350/1,408 | 1,345/1,408 |
| Negative factual Recall exposing evidence | 25/352 | 0/352 |
| Primary evidence complete | 517/544 | 483/544 |
| Tokens on 519 shared successes | 107,005 | 72,659 |
| Evidence matrix per store | 1,885/1,920 | 1,887/1,920 |
| Unsupported wording probes exposing a fact | 36/72 | 0/72 |
| Immediate reads per store | 44/44 | 43/44 |
| LongMemEval complete at 10 | 28/30 | 7/30 |

On prior histories 29 cases recovered and 34 regressed. The
[controls](m14-controls.md) separate cases by history. Both stores
still missed 33 supported property questions. The
[LongMemEval replay](m14-transfer/README.md) located all 27 tagged
turns required by the 21 complete-to-empty losses in the verifier's
input. Five questions failed to parse. The remaining 16 parsed but
the verifier rejected every candidate. A matching tag identifies
the turn. Checking which clause was visible requires a separate test.

## Performance and reliability

In the [paired trials](m14-service.md), short Recall median / p99 fell
from 97.18 / 340.29 ms to 92.21 / 288.40 ms. Long Recall rose from
150.01 / 490.64 ms to 166.09 / 640.54 ms. Busy responses on the long
list increased from 95 to 164 across 3,000 operations. Single-agent
and 100-agent durable throughput was 1,354 and 654 acknowledgements/s,
below 2,000 and 10,000. The largest mixed-load daemon peak was
496.1 MiB on M14, within the 512 MiB limit.

The [archive checks](m14-scale.md) passed 44/44 at 1k, 10k and
100k records with vectors on and off on both versions. Peak M14
process memory at 100k, including construction, was 793.9 MiB with
vectors and 405.5 MiB without them. The 10k lexical p95 target
was missed on both frequent and mixed queries.

The [workspace and recovery report](m14-compatibility.md) records
the initial failures, corrected builds, opt-in checks and remaining
host limitations. The latest full release run passed 1,068 tests with
no failures and six ignored measurements. Code generation passed.
The 50-restart test on `92a84b2` lost or duplicated no acknowledged
writes. CLI latency, extraction replay, network isolation and storage
fault checks remain open.

## Next decision

Keep the branch out of deployment. Preserve the current source
eligibility and final privacy checks. Prioritize these experiments
before expanding the search index or loosening abstention.

1. **Verify the clause that contains the answer.** Use the isolated
   observer to measure the gap between a matching turn, a visible
   clause and a valid answer. Test pronouns, paraphrases and omitted
   subjects with counterexamples that change only the actor, object,
   polarity or condition. Track both answer losses and exposures.
2. **Preserve disagreements.** Represent the competing order or
   property each source asserts. Require both witnesses for an
   unresolved conflict. Respect supersession, effective time,
   knowledge time and erasure independently.
3. **Reduce connection occupancy.** Test reserving a reader only
   when storage is needed. Measure encoder time, waiting and time
   holding the connection. Preserve snapshot consistency and repeat
   privacy checks if the revision changed. Require the same load,
   deadlines, durability and full-vector completion counts.
4. **Validate on new material.** Freeze new histories before selecting
   another reader. Retain the 173/176 minimum and the zero-error
   requirements. Repeat the transfer sample, restore the 20 missing
   extraction recordings and run the denied host checks on supported
   infrastructure.
