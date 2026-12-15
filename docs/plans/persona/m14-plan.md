# M14 · Implementation sequence and acceptance tests

[Architecture](m14-architecture.md) · Baseline `c6ff401` ·
[Prior measurements](m13-results.md)

## 1. Establish controls

* Resume the interrupted M13 archive measurement using the preserved
  binaries. Keep concurrent work out of timing comparisons. Verify
  existing digests. Preserve all prior evidence and scoring rules.
* An independent author writes four fresh histories using only the
  existing fixture contracts. Freeze the fixture and harness hashes,
  validate shape and chronology in a disposable tree and build the
  baseline without running the independent comparison. No access by
  implementers to that input, labels or outcome during development.
* Review the entry points in `recall/mod.rs` and `decision.rs`. The
  old short-label check can be skipped by punctuation, any episode
  hit, scope alone or vector score. A rejected specialized operator
  must not escape through one of those paths. Record counts at
  eligibility, proof, and packing on the existing opt-in trace so a
  retrieval miss can be separated from verification or budget loss.
  Use controlled tests for each stage. A nonempty shortlist alone
  cannot establish presence of the intended source.

## 2. Parallel work with explicit interfaces

The coordinator owns wiring, final review and all workspace builds.
Keep files below 800 lines. Avoid new dependencies and changes to
public messages. Each worker supplies adversarial unit controls with
its change. Existing test expectations are frozen.

1. **Coordinator.** Add `decision/plan.rs`. Expose `Plan::compile(&str)`,
   `Plan::question()` and `Plan::factual()` and use the same plan for
   subject spotting and proof dispatch. Keep direct state, linked,
   temporal, conflict and property checks ahead of generic support.
   Add a bounded conditional preference operator. Audit visibility
   through `Decision::apply`, packing, deadlines and final validation.
   Exercise corrections, conditions, past and current reads.
2. **Local model.** Own `decision/learned.rs` and `tools/m14/`. Provide
   `pub(super) fn supports(query: &str, observation: &str) -> bool`
   on an already bounded pair. Share the actual feature extraction
   with a reproducible offline Rust trainer. Evaluate disjoint
   families of predicates, objects and question phrasing against
   a documented deterministic rule. Include role swaps, missing
   modifiers, negation, paraphrase and distractors. Report precision,
   recall, confusion counts, size, CPU cost and quantization loss.
   No benchmark data, network, runtime fitting or stored user text.
3. **Single-source proof.** Own `decision/ground.rs` and its children.
   Supply `pub(super) fn select(query: &str, names: &[String], rows:
   &[&Memory], snippets: &[(usize, &Snippet)]) -> Decision`. Inputs
   are authorized and scoped. Return only supporting IDs and snippet
   indices via `Decision::selected`. Test required anchors within a
   source, shared modifiers, wrong object, punctuation, snippets and
   same-topic nonanswers. Allow `super::learned::supports` only on a
   plausible uncertain pair after mandatory constraints. Keep open
   retrieval outside this operator.
4. **Rival reports.** Own `decision/reports.rs` and children. Bind
   comparable claims to the same owner, facet, event and qualifiers.
   Return only the two conflicting witnesses, retain explicit
   supersession, and test compatibility and unknowns. Keep existing
   entry points and avoid conflict based on dissimilar wording alone.
5. **Temporal reasoning.** Own `recall/chronology.rs` and children.
   Validate action, object and occurrence separately. Keep relative
   windows and ambiguous dates conservative. Recover supported
   paraphrases and pairs when both legs are present. Test reversed
   direction, clauses, proposed events, timezone boundaries and
   unrelated dates. Preserve the existing `Selection` contract.
6. **Attributes.** Own `decision/attribute.rs` and children plus
   `property.rs`. Use grammatical roles and value types to match
   paraphrased attributes. Reject values attached to another
   object, plan or owner. Preserve compatible detail and snippet
   support and existing interfaces. Cover minimally different
   positive and negative examples.

## 3. Integration decisions

Review the code and tests for each workstream, then run combined
controls on both stores. Compare model-enabled decisions to the
symbolic path on controlled inputs. If the model does not improve
the precision and recall tradeoff or violates the budget, leave it
experimental and report that outcome. Measure a label, a full
question with the same object, a wrong object with the same modifier,
a paraphrase, an unrelated snippet and a budget-truncated proof.
Repeat with scoped and unscoped inputs where supported. Test
trust-off, historical, erased, suppressed and text-only responses.
Verify no evidence from a withheld answer is exposed. Track
opportunity cost in successful lookups, tokens and latency.

## 4. Freeze and measure

* Pin the integrated source and release binaries. Repeat the
  [M13 protocol](m13-verification.md) including both 1,920-case
  evidence matrices, the 32 now disclosed histories (1,408 checks),
  the [engineering suite](verification.md), workspace tests, code
  generation, model-off replay, crash recovery, scale to 100,000
  records, service schedules and alternate budgets. Identify
  unavailable external controls and report every nonzero exit.
* Run the new four histories once per version after source freeze.
  Use identical Granite 384, seed 42, SQLite server, vectors on,
  settled, default budgets and strict audit. Match fixture digests,
  case IDs and expectations. Retain both reports. Do not select or
  tune a build against these results. Restore and verify normal inputs.
* Require 176 executed, at least 173 correct, no unsupported negative
  evidence on any surface, no rule, privacy, conflict, erasure or
  calculated date mistakes. Report losses even on aggregate gain.
  Review every claimed duration from both endpoint dates. Compare
  tokens on shared positive successes only. Keep the four independent
  histories separate from regressions and diagnostic trials.
* Publish source and binary identities, matched deltas, service
  tails, capacity, memory and disk cost, failure categories and
  remaining limits. Any open release gate keeps the branch on hold.
