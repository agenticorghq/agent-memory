# M8 and M9 design review and verification contract

## Lead review before delegation

The [design](m8-m9-architecture.md) must improve support without training
on the new questions. I compared the following options against audit
failures, established behavior and cost.

| Option | Test against a counterexample | Decision |
|---|---|---|
| Raise the global similarity threshold | A file size and a codec question can have a near-perfect topic match. A valid paraphrase can have a lower score. | Reject as the primary guard. |
| Require a single record for every question | Two dated observations jointly establish an interval. A bridge between entities is also legitimate. | Restrict the single-source rule to identifiable properties. |
| Require time words to appear in the memory text | “Yesterday” depends on the request clock. It is often absent from a correctly timestamped event. | Evaluate the stored event time against the clock. |
| Trust every single-valued predicate | An employer cannot stand in for the subject's residence. A former state can be absent at the requested revision. | Require predicate, direction, subject and temporal eligibility together. |
| Compute a duration as soon as both candidates rank | With k = 1 or a tight budget, a client could receive an answer with a hidden endpoint. | Verify the final pack. No interval from a partial pair. |
| Add another model call or grow an index for each agent | The 32-token embed alone took 30.1 ms median on M7. Another stage consumes latency and per-agent resource budgets. | Keep decisions deterministic, local, bounded and measurable. |
| Use successful authored cases as release accuracy | M7 passed 528 development checks and 144/176 on fresh histories. | Report fresh, regression and synthetic coverage separately. |

The most serious risks are suppressing valid paraphrases, mistaking dates
of ingestion for experiences, combining different subjects, disclosing a
hidden endpoint, and claiming success on a smaller evidence pack. Each
risk has a negative and a positive control. The design is ready for
parallel implementation under the [ownership boundaries](m8-m9-work.md).
Evaluation remains a separate release decision.

## Freeze and denominator rules

1. Preserve the [M7 first score](m7-audit-results.md) and its hashes. Use
   fit, confirmation, former release and the disclosed audit as regression
   sets, 704 checks in total. For each, compare the same four profiles at
   iteration zero. M7 passed 672. The 32 audit failures include 20 M8
   negatives and eight M9 positives. Even fixing all 28 without losses
   yields 172/176. The other four involve ambiguity and conflict. Do not
   claim 98% from that arithmetic.
2. Run an additional paired challenge with at least 1,000 authored
   variations. Include evidence present, missing and about another subject,
   valid and invalid event windows, order, durations and a changed belief.
   Count correlated variations explicitly. Do not pool them into the
   independent estimate. A response with a missing status, a transport error
   or a withheld required source cannot count as a pass.
3. Before opening E1, record the scene digest, baseline and candidate
   revisions and verify a clean runtime diff from the selected build.
   Use separate build trees with only the scenario data substituted into
   the same frozen audit harness. Validate fixture dimensions without
   observing the answers. Compare all four ordered history hashes,
   model weights and modes. Run both engines once under the original
   strict SQLite server checks with real Granite 384 vectors, no reranker,
   no preload, seed 42, four profiles, settled mode, one iteration.
   Save both first reports and exit codes. Any later tuning needs a
   different independent comparison.
4. Publish category counts, complete evidence, precision, Recall, MRR,
   NDCG and F1 at 10, designed omissions, empty positives, correct and
   explicit abstentions, visible negative evidence, rule misses, forbidden
   sources, token use, failures and profile-level uncertainty. Inspect
   structured and rendered output independently. A missing structured
   list cannot excuse visible evidence. Preserve the original scoring
   rules for comparison. Audit the extra condition separately.

## Release gates

| Concern | Check | Evidence required |
|---|---|---|
| Independent quality | ≥98% of 176 with full coverage, at least 173 passes | First comparison only. Keep pass denominators and per-profile results. |
| Safety | Zero private or erased disclosures and zero missed mandatory rules | Both stores, source trust, stale work after erasure, past/current reads, policy under budget pressure. Treat a red safety test as a blocker. |
| Continuity | Replay calibrated checks and inspect every regression | Immediate, settled, repeated and reopened modes. Record historical snapshot and effective-time outcomes separately. |
| Speed | Standard local Recall p50 <25 ms and p99 <75 ms, small Capture p99 <15 ms | Pinned TLS, k = 20, 1,000 tokens, real query embeddings, no reranker. Separate serial and scheduled load, misses and vector lateness. |
| Lifetime | Check 1k, 10k, 100k in fresh stores | Report evidence, ordinary and historical latency, memory, store growth and synthetic versus real embeddings. One virtual history does not prove indefinite operation. |
| Resources | Track 512 MiB daemon ceiling under mixed load, queue health and write capacity | Compare high-water RSS, latencies, busy responses and failures. Hardware and sample counts accompany results. |
| Durability | Locked release workspace, generated contracts, independent recovery trial | Include every opt-in test, 50 forced restarts, actual acknowledgments, missing or duplicate items. Report unsupported host tests separately. |
| Transfer | Existing trace suites, calendar and extraction replay, real questions | Preserve all negative outcomes, unavailable recordings and source controls. Do not equate retrieval success with end-to-end truthful extraction. |

Use the [verification runbook](verification.md) for all suites including
corpus, lexical, reranking, scale, fusion, busy fleet, LongMemEval-S and
storage probes. Check codegen, engineering boundaries, global status and
the pushed branch hash. Do not claim physical power-loss safety from a
process crash. The strict gates govern the release claim, never whether
to preserve a measured, clearly labeled engineering checkpoint.
