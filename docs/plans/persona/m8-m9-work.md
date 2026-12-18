# M8 and M9 implementation handoff

The [architecture](m8-m9-architecture.md) sets the boundaries. One lead
owns the shared integration path. Worker branches of the design can be
implemented in parallel after the [review](m8-m9-verification.md). Both
milestones ship against one frozen engine. Run their focused tests
separately, then run the full release matrix on that exact combined build.

## Work packages

Paths below are relative to `crates/agent-memory-core/src/read/recall`
except where indicated. Each writer owns the files assigned to that
package. Send interface change requests to the lead before editing shared
files. Use the existing Rust text and time helpers. Never import fixture
labels into production.

| Package and owner | Boundary | Required proof |
|---|---|---|
| E1 · independent scenario author, Sol medium | Write only an alternative Rust scene data file under `docs/plans/persona/m89-independent` against the existing M7 scenario type. No runtime, reports, changes to the harness or scoring. | Four new human-readable histories, distinct phrasings and domains, all 44 original dimensions per profile. Validate shape and lock hashes before evaluation. |
| E2 · paired controls, Sol medium | An opt-in Rust example in `crates/agent-memory-testkit/examples` using the public engine boundary. No access to E1. | At least 1,000 deterministic, distinct questions or histories in positive and negative pairs. Score originals and variants separately, account for unsupported or failed requests. |
| M8.1 · attributes, Sol high | New `decision/attribute.rs` and its tests. Query, normalized topic and iterator over eligible subject-aligned text in. Boolean for an unsupported property out. | Ordinary paraphrase, missing value, wrong entity, split evidence, questions with intervening words, multi-hop preservation and non-English or non-question fallback. |
| M8.2 · subject and phrase checks, lead | `decision.rs` and its helper modules. Replace the old single-property guard, reuse pending subject checks and status precedence. | Meaningful phrase with stop words, single distinctive identifier, filtered evidence, strong vector paraphrase, detail-only match, current and pending linkage. |
| M9.1 · event selection, Sol high | New `chronology.rs` and tests. Accept query, effective time and a bounded authorized slice. Return no specialized interpretation, insufficient evidence or ordered event IDs. Compute UTC day differences separately. | Reversed retrieval order, unrelated more recent event, missing endpoint, same day, leap boundary, relative windows, historical clocks and ordinary state questions. |
| M9.2 · versioned state and output, lead | Resolve canonical typed claims only within the chosen subject and snapshot. Integrate both work streams, pack atomic evidence and expose the supported interval. Own the IDL and codegen. | Revision before a correction, retrospective correction, current time, future boundary, retraction, erasure, k and token cuts, structured and rendered projection parity. |
| E3 · black-box tests, Luna medium | Dedicated testkit integration test using the public API on memory and SQLite. No production changes. | Minimal cross-feature regressions, negative alongside positive, mandatory rule preservation and exposure at small budgets. |
| R · lead and bounded independent review | Check the final patch, workspace and evidence ledger. | No access widening, no new hot-path model call, no unbounded scan, no lost critical positive, no unreported failures. |

## Internal contract

1. M8.1 exports `missing(query, topic, rows) -> bool`. The lead supplies an
   iterator of borrowed source text and a set of normalized query terms.
   A positive result requests abstention. Unrecognized syntax is neutral.
   A temporal comparison already recognized by M9 never enters this guard.
2. M9.1 exports `select(query, now, rows) -> Option<Selection>`. The input
   rows retain existing scores. `None` leaves the request on its ordinary
   path. `Unsupported` withholds an ungrounded temporal request.
   `Events(Vec<MemRid>)` is nonempty and identifies eligible sources in
   chronological order. `elapsed_days(a,b)` uses UTC calendar boundaries.
3. The lead intersects selected IDs with the authorized inputs and
   distinguishes a single window from a pair request. Only an unambiguous
   pair can supply a duration. The pair must survive both k and token
   limits. An incomplete pair is repacked without the partial result.
   Any reported exposure, output IDs and text must refer to the final pack.
4. The optional output has a first reference, last reference and calendar
   days. A present zero is distinct from absence. The host can independently
   recompute it from the included event timestamps. Legacy clients must
   still be able to read Recall. No new method or request flag is required.
5. The lead owns the merge and all builds on this two-core host. The
   independent author may inspect only the scenario contract and its
   existing validation code. Implementation agents never inspect E1.
   The final evaluation keeps the original fixed M7 scorer and adds a
   separate rendered-text inspection.

## Review and rollback

Read the diff against the last clean checkpoint, check formatting, build
the focused package, and publish validated checkpoints to the existing
branch. Run full workspace tests and benchmark suites on the integrated
revision before disclosure. Keep archived baseline measurements separate
from same-session matched comparisons. Write a new scorecard for this
release. Never rewrite a prior scorecard.

Revert any failing runtime patch through a new commit. If the optional
projection needs to be withdrawn, omit it and retain the assigned field
numbers. Existing stores, receipts, version boundaries and historical
readers need no transformation. Do not repair quality by weakening
eligibility, editing a label, suppressing a skipped test or changing
foreground durability.
