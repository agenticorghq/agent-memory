# M13 · Local evidence and reader lifetime

Start at `dee96bc`, the [M12 review](m12-results.md). M12 passed
1,044/1,056 on 24 disclosed histories and 161/176 on the four newly
disclosed histories. The combined regression baseline is 1,205/1,232.
Four conflicts failed, seven supported checks were withheld, one
ambiguity went unresolved and three missing facts received related
evidence. Only one of 36 displayed pairs across the first 24 histories
had a verified duration. The long-query workload lost 16 requests.

## What Microsoft GraphRAG can contribute

[Local search](https://github.com/microsoft/graphrag/blob/main/docs/query/local_search.md)
joins entities and relationships to source passages. Its
[output schema](https://github.com/microsoft/graphrag/blob/main/docs/index/outputs.md)
links relationships and claims back to the text units from which they
came. Use that principle to build a small, temporary graph from the
authorized Recall shortlist. The unit of proof remains a visible,
revision-correct assertion. A common entity is a reason to compare
two rows. It cannot alone establish a relationship or decide truth.

[Global search](https://github.com/microsoft/graphrag/blob/main/docs/query/global_search.md)
summarizes communities for questions across an entire collection.
Future background reflection could use a similar grouping if summaries
can be invalidated on revision and erasure. It is a poor fit for a
specific personal commitment, missing property or disputed date.
Microsoft's [repository](https://github.com/microsoft/graphrag) describes
expensive indexing and maintenance mode. Avoid its Python services,
offline duplicate indexes, LM truth assessments and query-time model
calls. Keep our Rust runtime, storage format and embedding space.

## Architecture and review boundaries

```mermaid
flowchart TD
    A[Authorized Recall] --> B{Reader contention and cold embedding?}
    B -->|No| C[Existing overlap of lexical and vector work]
    B -->|Yes| D[Release admission snapshot while waiting]
    D --> E[Reacquire within remaining budget and check privacy epoch]
    C --> F[One evidence snapshot]
    E --> F
    F --> G[Rank and filter by scope, trust, time and visibility]
    G --> H[Bounded local graph of visible sources and mentions]
    H --> I[Check both legs of a link]
    H --> J[Compare assertions about the requested value]
    G --> K[Validate event witnesses and dates separately]
    I --> L[Pack complete evidence or withhold it]
    J --> L
    K --> L
    L --> M[Validate privacy and publish revision]
```

1. **Lead, evidence routing.** Use the existing first 24 eligible
   candidates. Reuse one batched incidence read for direct scope and
   two-hop questions. A bridge must have visible identity and evidence
   at both ends. Retain the requested object when it also appears in
   the anchor. Reject unrelated roles, plans, modifiers and incomplete
   pairs. Honor the existing token, exposure and result limits. No
   cross-agent search, unbounded walk or persistent inferred edges.
   Explicit knowledge history must never consult today's alias graph.
2. **Claim review.** On scoped facts compare affirmative, source-bound
   statements of the same subject, object, event and requested facet.
   Normalize compatible units and states, keep rival reports and
   distinguish genuine disputes from differences in scope. Cover
   qualified alternatives and equal restatements. Keep typed
   supersession and the two-witness projection contract.
3. **Property review.** A question about a quantity, attribute or
   action needs a compatible value in a visible assertion with the
   right owner. Distinguish an intended action from a completed one.
   Test paraphrases against deletion, substitution and conflicting
   contexts. No dictionary built from the evaluation vocabulary.
4. **Chronology.** Separate relative time filtering, matching an event
   to its action and object, and certifying its occurrence date.
   Improve coverage on unambiguous dated events. A date attached only
   to a report, plan or background clause cannot certify a duration.
   Preserve direction, day boundaries, windows and ambiguity.
5. **Concurrency.** The current reader can be held through a long
   embedding wait. Under pressure only, evaluate releasing it after
   epoch admission and before collecting evidence. Limit waiting
   across acquisitions to one shared checkout budget, keep the
   original call deadline and overlap on the normal path. Never join
   results across snapshots. Retry on changed privacy using the
   original bounded policy. A cold vector job must keep the original
   cache generation and caller scope. Bypass preparation for historical
   reads, unavailable vectors, cache hits and noncontended traffic.
   Measure pressure with a deterministic blocked encoder as well as
   repeated paired service trials. Reject changes that get faster by
   omitting work, increasing deadlines or weakening privacy.
6. **Independent checks.** An isolated author supplies new histories
   before production work. A separate public-API test author covers
   adversarial changes to the evidence on both stores. The lead reviews
   all diffs, fixes interactions, freezes a candidate, audits first
   outcomes and owns the decision.

## Verification and decision

Freeze the new inputs and original harness hashes. Use a disposable
audit slot and the same Granite 384, server, SQLite, settled mode, seed
42 and four histories for each build. Score the new set once per build
after freezing the candidate. Keep every failure. No tuning on that
set. Compare every earlier panel, both 1,920-case matrices and negative
structured and rendered output. Inspect verified intervals independently
of overall passes. Keep the 173/176 minimum and zero unsupported
evidence, privacy leaks, missed mandatory rules and arithmetic errors.

Repeat the [M12 protocol](m12-verification.md) and
[engineering suite](verification.md). For mixed loads keep both query
lists, three alternating blocks, 25 arrivals/s, all errors and degraded
vectors, the original CLI and fresh 100k stores. Retain the 25/75 ms
Recall, 15 ms Capture p99 and 512 MiB daemon budgets. Compare actual
durable throughput at one and 100 agents. Verify the workspace, code
generation, opt-ins and recovery. No change to write ordering, sync
or receipt semantics. Record missing recordings and unavailable fault
hardware explicitly. Publish on the engineering branch and hold release
while a gate remains unresolved.
