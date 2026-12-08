# F1: feedback that changes recall, and outcomes the agent judges

Status: built, 2026-12-08 (owner direction, given after the P1b exit; [round 26](../REVIEW.md#round-26-2026-12-08-feedback-that-changes-recall-f1)).
Built on `claude/project-thread-p7j6bj`.

## Why

As built in P1b, `feedback --irrelevant` and `--harmful` (and `reflect`'s `misled` and `irrelevant`)
are recorded but change nothing: the memory comes back the same way next time. The owner wants:

1. **Two scopes.** "Not relevant for this question", or "not useful at all".
2. **Demoted, not hidden.** On the same or a similar question the memory ranks lower but can still
   appear.
3. **It can recover.** A memory marked irrelevant can become relevant again.
4. **The agent is told.** When a demoted memory does appear, recall says it was marked before, so
   the agent can judge whether that still holds.

And on outcomes: **importance is the agent's call**. The Claude Code and Codex hooks should record
what happened (a failed test, a broken build) as an event the agent can recall, without turning it
into an appraisal signal automatically. Importance comes from the agent itself (`remember`'s
self-report, `reflect` with an outcome and `from`) and from feedback. A host on an admin connection
(a CI system reporting with `system` trust) keeps its objective signals.

## Design

### Feedback marks

A **mark** is one open negative verdict on one memory: `(memory, verdict, scope, terms, at)`.

| Field | Meaning |
| --- | --- |
| `verdict` | `harmful` or `irrelevant` (`reflect`'s `misled` is `harmful`) |
| `scope` | `query`: only for questions like the one given; `any`: everywhere |
| `terms` | `query` scope only: the question's content terms, each kept as an 8-byte hash, never the text |
| `at` | when the verdict was given |

A later `helpful` verdict on the same memory deletes its marks.

**Input.** `feedback` gains `query?` (the question the memory was judged against, at most 4,000
bytes; its terms come from the first 1,000) and `scope?` (`query` or `any`). Without `scope`, a call with `query` is `query`-scoped and a
call without one is `any`. `scope = query` without a `query`, or a `query` without content words, is `invalid_input`. A `helpful` verdict takes
neither: it clears every open mark on its memories (and is still the use event of P1b). `reflect`'s
`misled` and `irrelevant` lists write `any` marks (reflection is about a task, not one question);
its `helped` list clears.

**Matching.** A `query` mark applies to a recall whose query's content-term hashes overlap the
mark's with Jaccard similarity ≥ 0.5 (the same question, or a close rewording). Terms are the
lexical engine's normalised tokens without stop words, so matching is deterministic and never waits
for the embedder. An `any` mark always applies. Marks given after `as_of` do not apply to an `as_of`
recall.

**Ranking.** A new multiplier `D` joins `T · C · S · B · I · R`: for each open mark that applies,
`d = 1 − 0.5 · 2^(−age / 30 days)`; `D` is the smallest `d` (marks do not compound). A fresh mark
halves the score; after 30 days it costs a quarter, after 90 days about 6 %. The memory is never
filtered out.

**Telling the agent.** A recalled memory with an applying mark whose `d < 0.95` carries
`Memory.feedback = {verdict, scope, at}` on the wire, and its line in the rendered text ends with
`[marked not relevant on 2026-12-12 for a similar question]` (or `misleading`, or `for any
question`). `D` applies in `recall` only; `context` and `about` are unchanged.

**Privacy.** Marks hold term hashes, never query text. Forgetting a person deletes every `query`
mark that holds the hash of any token of the person's names or aliases (FP checks extended), and a
memory's marks go with it when it is erased. Export and import carry the marks.

### Hook outcomes record only

A capture `outcome` on an agent connection (a harness hook) writes the `event` memory with its
`outcome:` and `source:` tags as before, and **no signals**: none on the event, none on its `refs`,
none on its trajectory. The agent turns it into importance by calling `reflect {outcome, from}` or
`remember` with its own self-report. A host's outcome on an admin connection is unchanged.

## Work

| # | Package | Where |
| --- | --- | --- |
| W1 | IDL: `FeedbackInput.query = 4`, `scope = 5` (`FeedbackScope`), `Memory.feedback = 37` (`FeedbackMark`); codegen; I-4 gate stays green (additive) | interfaces §8.14, §14 |
| W2 | Storage: migration `0003_feedback_marks`, ports `feedback_marks(rids)` (read), `put_feedback_marks`, `clear_feedback_marks`, `drop_feedback_terms` (write); both backends; conformance case `f1_feedback_marks` | storage §7.4 |
| W3 | Core: `feedback` and `reflect` write and clear marks; recall applies `D` and annotates | recall §3.2, interfaces §8.14 |
| W4 | Hook outcomes record only | capture_events, model §4.2 |
| W5 | Forget a person purges matching marks; export and import carry marks (`feedback_mark` records in the activation pass) | ingestion §14.1, storage §14 |
| W6 | Tests: an end-to-end test of every rule above on both backends; update the capture tests | testkit |

## Acceptance

- `irrelevant` with a query halves the memory's score on the same and a reworded question, leaves
  an unrelated question untouched, and the memory still appears, annotated.
- `any` scope demotes it everywhere; a later `helpful` restores it; the demotion fades with age.
- `as_of` before the mark ignores it.
- A hook outcome writes its event and no signals; a host outcome is unchanged.
- Forgetting a person removes the marks that carry their names; export, import keep the rest.
- The full workspace passes: tests, fmt, clippy `-D warnings`, codegen and I-4 gates, fixtures,
  doc links.
