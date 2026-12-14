# M10 and M11 · reliable recall within a bounded local budget

## Decision and baseline

The starting point is [M8/M9](m8-m9-results.md) at `a244a22`, engine
`8620d9e`. M10 covers evidence quality and M11 covers performance.
Ship one candidate because numerical changes to query embedding can
change the shortlist on which the evidence decision depends. Preserve
both previous first evaluations. The 704 old regression requests and
the 176 disclosed M8/M9 checks now form **880 known requests** with
846 passes. Only a separate, unseen set can test transfer.

On four new histories the previous release candidate withheld seven
answerable time lookups, returned content on nine negative requests and
misclassified three ambiguities and three conflicts. It also rejected 35
supported requests in the controlled property matrix. Time, memory and
correctness must be measured together. At 100k its mixed Recall took
26.07 / 33.66 / 43.88 ms, peak daemon RSS was 535 MiB and the 23 ordinary
hybrid reads on a growing archive took 42.15 / 69.75 / 81.09 ms.
The latter test ran once. Differences between runs need controls for
store state, load, queueing and model warmth.

## Architecture for an agent that lives through changes

A person may remember two related experiences yet be unable to say
exactly how long separated them. The agent needs access to those
observations and a reason to withhold a calculation. Conversely, a
mention of a plan to buy an item cannot establish what was paid.
Identity, policy and outstanding commitments survive either outcome.

```mermaid
flowchart TD
    Q[Question and caller scope] --> S[Snapshot and effective time]
    S --> R[Lexical, vector, graph and episode candidates]
    R --> E[Eligibility, privacy, source trust and subject]
    E --> F[At most 24 eligible ranked memories for support checks]
    F --> A[One property and its value in one observation]
    F --> C[Compare claims and qualifying context]
    F --> T[Event windows and two distinct witnesses]
    A --> D[Evidence decision]
    C --> D
    T --> D
    D --> P[Budget, mandatory rules and visible citations]
    P --> V[Check completeness and privacy epoch]
    V --> H[Host receives status, evidence and any verified span]
    V --> X[Exposure only for delivered evidence]
```

### M10 · evidence before inference

1. **Keep the eligibility boundary.** Work inside the existing decision
   stage. No new store scan, no current alias in a historical snapshot,
   no graph or vector score used as proof. Preserve explicit subject
   binding, the effective clock, the knowledge revision and the exclusion
   of future, hidden, withdrawn or erased rows. Never loosen a selector
   to fix an apparent miss.
2. **Properties.** Recognize the requested slot even when separated from
   its object by a reporting verb or qualifiers. Normalize whole words,
   use compatible value forms, and require a value tied to this property
   in one clause. A label, plan, question, request for approval, unrelated
   number or second owner's value does not suffice. Keep ordinary searches,
   typed state, aggregates, date inquiries and multi-hop requests working.
3. **Disagreements.** Compare directly aligned reports before selecting a
   single answer. Remove speaker and interrogative scaffolding from query
   anchors. Require a common proposition before comparing polarity or
   incompatible quantities, including ordinary number words and clock
   times. Distinguish two equally plausible contexts from a contradictory
   claim. Explicit qualifiers and a strongly supported current typed
   relation can disambiguate. No general tie break by rank. Retain the
   competing sources within the existing pack limits.
4. **Time.** Preserve strict evidence for computed spans. A second path may
   return a pair of related observations under less literal wording only
   with affirmative, discriminating support for both endpoints and a
   unique assignment. Shared topic, owner, dates alone, a single candidate
   or mere availability of two events are insufficient. Reject competing
   assignments, negation, plans and wrong actions. Keep explicit calendar
   windows hard. Use one bounded analysis of the existing candidates.
5. **Tell the host what is known.** `answer_status` describes the evidence
   pack. For a supported but uncertified pair, emit `warnings` containing
   `event_span_unverified`, mark uncertainty in the rendered evidence and
   omit `event_span` and any computed amount. For a certified pair retain
   the current UTC calendar semantics. Neither pair can leak one endpoint
   when a budget or output channel removes the other. On failure repack
   with policy intact before recording exposure. No new protocol method
   or persistent inferred fact. An abstention may still deliver policy.

### M11 · performance with the same evidence

- Profile foreground Granite queries around the 24-token projection
  boundary. Try extending the existing safe CPU path to the common
  32-token range with bounded tiles. Keep the CPU fallback, exact input
  tokens, full model, document path, query cache identity and vector
  generation. Test numerical parity against the general encoder as well
  as answer and ranking changes. No reduced query limit or early cutoff.
- Inspect the embedding load peak and overlap between temporary decoder
  buffers, the tokenizer and resident weights. Reduce overlapping lifetime
  before introducing a cache. Measure peak and steady memory separately.
  Keep verified hashes, the file-backed token table and unload/reload.
- Profile candidate work on repeated queries as well as new ones.
  Optimize redundant allocations or passes in the binary shortlist and
  SQLite scoring path only with a reference oracle for distances, order,
  duplicate handling, flags and snapshots. Preserve final row checks.
- Inspect write and maintenance costs separately. Preserve FULL sync,
  WAL recovery, genuine receipts, admission limits and erasure. No
  speed claim based on weakened durability, omitted vectors, hidden busy
  replies or warm results substituted for cold queries.

## Design review and rollback

| Proposed shortcut | Failure mode | Chosen control |
|---|---|---|
| Accept a related document when a requested detail is missing | False personal assertion | Require compatible local value and scope, and test the same question with the value removed. |
| Infer an interval from the only two dated rows | Fabricated timeline | Require two independent witnesses and keep uncertain observations visibly separate from arithmetic. |
| Label any two different sentences a conflict | Over-refusal | Compare aligned content, qualifying context, polarity and measured quantities. Test duplicates, unrelated numbers and resolved choices. |
| Cache answers across turns | Stale identity or resurrected history | Keep caching below the evidence decision and retain privacy epochs. |
| Trade vector coverage or acknowledgment safety for speed | An apparently faster but less reliable agent | Hold model, inputs and durability fixed, count late vectors and restart failures. |
| Treat noisy before/after runs as a causal result | Wrong optimization | Alternate frozen binaries on identical stores and report every trial. |

Review changes by ownership boundary. Reject or revert a candidate
optimization with parity failures or no defensible benefit. Keep the
first independent result unchanged after opening it. See the
[work and measurement plan](m10-m11-verification.md).
