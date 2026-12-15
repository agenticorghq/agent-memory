# M16 · Implementation and evaluation plan

[Architecture](m16-architecture.md) · [Starting revision](m15-results.md)

## 1. Pin the experiment before writing the reader

Start from M15 `fa0c51e`. The tested implementation was `ae9e0d1`.
Verify identical app, crate, protocol and lockfile sources. Keep the
seven audit manifests intact. For the disclosed M15 comparison use
only the [previously registered repair](m15-verification.md) with
SHA-256 `79caede439db4fdcf00abf62a0134823e39537acceda7d6b1fecfddb011704c3`.
Retain all 40 histories with first iteration, fixed scoring, budgets,
Granite 384, server, SQLite, settled mode, four personas and seed 42.
Keep M13 `0644076` / `c6ff401` as a second reference for recall.

Have a separate author create four new histories without access to
the reader or the results. Preflight chronology, setup identities
and generator shape on a disposable export. Seal the fixture and
scorer digests before integrated scoring. Authoring and preflight
must not involve exploratory Recall on the new questions.

For passage learning use [SQuAD 2.0](https://rajpurkar.github.io/SQuAD-explorer/)
by Rajpurkar and colleagues. Source files stay outside the repository.
The following hashes are SHA-256.

* `train-v2.0.json` — `68dcfbb971bd3e96d5b46c7177b16c1a4e7d4bdef19fb204502738552dede002`
* `dev-v2.0.json` — `80a5225e94905956a6446d296ca1093975c4d3b3260f1d6c8f68bc2ab77182d8`

Train and choose cutoffs on separated portions of training only.
Use development articles for an external check. Report retrieval and
false supports separately. Keep every persona history, public transfer
question, answer, identity, ID and label out of training. Never use a
dataset tag as a feature. Do not copy any dataset passages into code.

## 2. Parallel work with separate file ownership

The coordinator owns dispatch, score combination, calibration policy,
projection, local telemetry, integration tests, the release builds,
diff review, measurements and publication. Start these independent
assignments after the design and this protocol are committed.

| Assignment | Ownership under `recall/decision` unless specified | Contract and negative tests |
| --- | --- | --- |
| Local model | `relevance.rs` and `tools/m16` | Stable Rust feature extractor and scorer for a question and passage. Deterministic trainer, reproducible coefficients and held-out comparisons. No answer key at inference. |
| Episode support | `message.rs` and its tests | Examine a complete eligible message and its author, using local role metadata. Check changed speaker, negation, attribution, time, incomplete value and wording changes. |
| Scoped support | `assertion.rs` and its tests | Bind a direct named action or preference to the same person, requested topic and circumstance. Reject reversal, wrong object, condition, uncertain and incomplete claims. |
| Conversation | `recollection.rs` and its tests | Isolate self-contained prior discussion passages with distinctive anchors. Refuse missing details in related statements, role confusion, unrelated objects and sensitive claims. Only qualified context. |
| Evaluation | Separate `m16-independent/scenes.rs` and manifest | Four fresh histories from the unchanged contract. Run disposable preflight including `audit-identity-preflight.rs`. No reader work. |
| Independent challenge | `agent-memory-testkit/tests` | End-to-end synthetic positive and counterfactual checks covering scope, trust, omission, quotations and packing. No test expectations derived from reader output. |

Use `super::` imports inside the new sibling modules. The coordinator
supplies declarations. Keep each Rust file below 800 lines. Avoid a
second general English parser. Expose small functions that can reject
an unsafe proposal independently of the model. For the first pass,
use `relevance::score(query, passage) -> f32` and a documented cutoff,
`message::supports(query, snippet, user_role) -> bool`,
`assertion::supports(query, names, memory) -> bool` and
`recollection::passages(query, memory) -> Vec<String>`. Inputs are
borrowed. Only the coordinator resolves multiple candidates. Unit tests
must include minimal pairs where overlap alone gives the wrong result.

## 3. Integration decisions

1. Recheck only an unresolved eligible question. Preserve successful
   decisions, explicit disqualifications, conflicts, policy exclusions
   and structured property constraints. Bind names to the same
   eligible set used for the initial decision. Keep complete quotes
   attached to the original source through both rendering paths.
2. Bound all ranking work and compare distinct alternatives. Drop a
   proposal when the role or value is unclear. Keep separate counters
   for support, qualified context and abstention. Inspect the 16 missing
   M15 excerpt checks with an isolated observer. Distinguish source
   availability, generation, selection and final packing.
3. Reproduce the trainer and run focused tests with no model, ordinary
   model, tiny budgets and competing alternatives. Run both 1,920-case
   matrices, the 108 wording checks, the 40 histories and 35 public
   questions. Review every gained or lost check, including any
   unsupported evidence on either response surface. Compare the
   integrated decision with one that omits learned ranking. Keep
   experiments that fail their guardrails out of production.
4. Freeze engine, model and executable digests before opening the new
   histories. Run M13, M15 and M16 on the same fixtures, restore the
   ordinary audit and verify it. First-run results stand even where
   later corrections warrant a separately reported replay.

## 4. Decision and publication

* Compare 669/720 M13 supported Recall and 607/720 M15. Require zero
  unsupported returns on the 440 disclosed probes and all new probes,
  including contextual returns. Compare primary and episode completeness,
  false abstention, conflict, erasure, rules, shared tokens and actual
  delivered status. Separate public contextual leads from unqualified
  complete evidence. No gains from changing the scoring contract.
* Keep the independent minimum at 173/176 with complete execution,
  no unsafe exposure, missing rules, conflict, privacy or date errors.
  Disclose uncertainty from only four new histories. Report any
  engineering gain below these thresholds without declaring release.
* Run locked workspace tests, code generation, opt-in and conformance
  suites, crash checks, extraction replay, lexical, vector, dates,
  fusion, reranking, archive and CLI benchmarks through 100k. Follow
  the [M15 workload](m15-service.md) for alternating paired trials
  with fixed arrivals and durable write capacity. Retain the same
  limits and record nonzero exits, host exclusions and sample sizes.
* Publish the measured scorecard, caveats, failures and next decision.
  Keep all implementation commits on `codex/persona-memory-m1-m2`.
  Do not merge or deploy during measurement.

## 5. Design review before calibration trials

The first separated training calibration retained 95% of positive
passages at the lower cutoff but admitted almost 97% of unanswerable
questions there. A related passage commonly omits the requested
detail. Apply the lower floor only *after* independent direct support.
Use a higher threshold or corroborating local semantic retrieval
for qualified conversation. Measure the effect of replacing learned
scores by unweighted admission on the same permitted candidates.

One obstruction in the independently written tests is whether a
stated preference belongs to the requested class. Before adding any
special vocabulary, test a compact, general noun hierarchy generated
offline from [Princeton WordNet 3.0](https://wordnet.princeton.edu/).
Pin the distribution archive at SHA-256
`640db279c949a88f61f851dd54ebbb22d003f8b90b85267042ef85a3781d3a52`.
Use tagged single-word noun senses and bounded direct hypernym paths.
No broad approximate string matching or benchmark vocabulary as
input. Carry the license, generator and negative checks with any
shipped data. Do not use a class alone to infer ownership, an action
or the truth of a claim. Measure size and retain only if useful.
