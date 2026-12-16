# M16 · Recovering useful memories without overstating certainty

[Plan and release criteria](m16-plan.md) · [Measured results](m16-results.md) ·
[M15 assessment](m15-results.md) ·
[M14 trace](m14-transfer/README.md)

## Why change the decision

We rebuilt the M13 reader at `c6ff401` on the same [repaired
input](m15-identity.patch) used by M14 and M15. All 176 checks ran.
M13 passed 132, M14 and M15 each passed 129. M13 retrieved 10 of 16
required excerpts and M15 retrieved none. Yet M13 returned evidence
on 21 of 44 unsupported factual requests. The [pair](m16-m13-replay.json)
uses the same seed, model, expected outcomes and server profile.

Across the 40 disclosed histories the first iterations give the
following comparison. Repaired histories are counted once. These
are correlated development checks. They do not estimate the success
rate on a new person.

| Checks | M13 | M14 | M15 |
| --- | ---: | ---: | ---: |
| Original 28 histories | 1,211/1,232 | 1,182/1,232 | 1,182/1,232 |
| Four introduced in M13 | 139/176 | 163/176 | 163/176 |
| Four introduced in M14 | 157/176 | 153/176 | 155/176 |
| Four introduced in M15, repaired | 132/176 | 129/176 | 129/176 |
| All disclosed checks | 1,639/1,760 | 1,627/1,760 | 1,629/1,760 |
| Supported Recall | 669/720 | 605/720 | 607/720 |
| Unsupported Recall showing evidence | 51/440 | 0/440 | 0/440 |
| Conflict detected | 24/40 | 25/40 | 25/40 |

Relative to M13, M15 gained 55 and lost 65. All 65 losses were
abstentions. On 604 shared successes M15 used 80,673 estimated tokens
against 121,795. Even choosing the better output after seeing every
answer key would give 1,694/1,760 (96.25%). We need new evidence
decisions. An automatic fallback to M13 would also bring back the
[punctuation failure](m14-controls.md).

## Proposed flow

Keep the broad, authorized results available privately until the final
decision. The expensive steps already found all 27 target turns behind
the 21 public losses in M14. Their availability does not guarantee
that the answer survived truncation. Test a complete passage against
the question before discarding it. Relevance, support for an assertion
and permission to show a source are three distinct decisions.

```mermaid
flowchart TD
    Q[Question and authorized snapshot] --> E[Eligible ranked memories and episode messages]
    E --> D[Existing subject, time, state and evidence checks]
    D -->|Supported, disputed or blocked| P[Existing projection and packer]
    D -->|Insufficient evidence on a supported route| B[Bounded review of complete visible passages]
    B --> V[Source, speaker, object, polarity, time and role constraints]
    V --> R[Local learned passage score and available semantic similarity]
    R --> A{Strength and uniqueness of support}
    A -->|Direct witness| T[Retain source and supporting quotation]
    A -->|Related discussion only| C[Qualified context and clarification]
    A -->|Unsafe, weak or competing| X[Abstain]
    T --> P
    C --> P
    X --> P
    P --> H[Budget, privacy epoch, revision and exposure checks]
```

### Evidence that can be reconsidered

* A question may have a directly attributed answer in a visible
  message, an account of a routine, or an applicable preference. Use
  a single self-contained witness. Compare the actor, action, object
  and qualifiers with the question independently of relevance. An
  earlier first-person account cannot be borrowed by another speaker.
  User role is a declaration. It cannot authenticate a person.
* A passage can remind the caller of a prior conversation without
  establishing a factual answer. For an eligible conversational request
  expose a limited lead only with `ambiguous`, a warning and an explicit
  qualification in text. Never label that lead `answerable`. Negative
  evaluation probes count any such exposure as a failure.
* Identity ambiguity, denied access, hidden or stale sources, failed
  time comparisons, unresolved conflicts, missing required properties
  and incomplete linked claims do not become generic semantic searches.
  Respect disabled generators, explicit selectors, trust, time and the
  scope of the exact evidence revision. A model cannot authorize a row
  or turn an absent value into an answer.
* Compare alternatives before emitting a winner. Preserve direct
  refusals and return no new evidence on unresolved rivals. Pass every
  selection through ordinary source validation, citation, token charging,
  sanitization, redaction and final revision checks. Do not retain text
  outside the request. Save no latent claims to a durable store.

### Local model

Learn a compact discriminative model from answer-bearing and competing
sentences in external question answering data. Use continuous coverage,
ordered phrase alignment, answer novelty and contrast features. Evaluate
on disjoint articles including adversarial unanswerable questions.
Keep the trainer, dataset hashes, separation policy, inference weights
and a comparison to simple overlap. Runtime uses pure Rust. Fuse the
model with available Granite similarity on the eligible version. No
synchronous model load, extra embedding, remote call or new worker.
A vector, including a very confident one, is insufficient proof.

The model ranks passages for *relevance*. Its validation scores do
not represent a probability that a personal memory is true. Calibrate
an operating point on development data, report errors on separate
data, and require independent deterministic support for a direct
answer. If a relevance model alone fails the challenge, keep it out of
authority decisions. Measure its incremental contribution and the
behavior without vectors. Avoid new lists of per-question rewrites.

### Bounds and compatibility

Use at most 24 eligible memories, ten snippets, 384 query bytes, 48
query tokens, a 4 KiB inspected prefix per source, a 400-byte complete
verbatim quotation or one intact message of at most 300 bytes. Bound
the number of passages scored independently of the size of the store.
Skip work on ordinary successes. No new read transaction, candidate
fetch loop, raw trace content, cross-request cache, schema or protocol
change. Retain the 25/75 ms median/p99 Recall and 15 ms p99 Capture
targets. Measure marginal decision cost, paired traffic and archive cost.

| Keep | Change | Exclude |
| --- | --- | --- |
| M15 eligibility, indexed retrieval and privacy | Defer destructive selection until review completes | Replay with a broader access scope |
| Authoritative time and state logic | Compare intact witnesses with calibrated relevance | Vector-only factual answers |
| Existing statuses and rendering | Distinguish qualified recall in both response surfaces | Synthetic facts, inferred identity, hidden cutoffs |
| Per-request local timing | Count rejection, candidate, selection and delivery stages | Raw text or stable user identifiers in diagnostics |
