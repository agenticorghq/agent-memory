# M4 · Consolidation, retention and deletion over years

**Proposed design.** Use the [M2 version and evidence model](m2-accuracy.md) and [M3 projection and commitment contracts](m3-hydration.md). Quality must survive repeated sessions, corrections and inactivity. Preserve the difference between retiring a claim, reducing its accessibility, pseudonymizing a person and purging data.

## Start with the existing machinery

Under `crates/agent-memory-core/src/`, `pipeline/consolidate.rs` initializes activation, tier and archive time. `pipeline/replay.rs` searches a recent window of 30 days and at most 1,000 records. `pipeline/decay.rs` reevaluates up to 200 due rows per batch. `ingest/reflection.rs` already requires multiple sources and excludes personal and external evidence. Preserve those limits and constraints during the first experiment. Reuse the scheduler, leases, writer lanes and storage port.

```mermaid
flowchart TD
    C[Durable source commit] --> Q[Dirty sources and affected slots]
    Q --> L[Lease bounded work]
    L --> B[Build candidate groups outside the writer]
    B --> V{Lease, sources and privacy generation current?}
    V -->|Yes| T[Apply links, derived versions and checkpoint atomically]
    V -->|No| X[Discard stale output and re-evaluate authorization]
    T --> P[Refresh projections and searchable indexes]
    F[Person removal or access revocation] --> G[Advance privacy generation and deny affected reads]
    G --> V
    G --> R[Resume cleanup and verify every derivative]
    R --> P
```

## M4.1 · Defend against stale writes first

**Lead** specifies the privacy generation, revocation scope and completion semantics. **Sol medium** owns `forget_person/{request,job}.rs`, `ingest/{worker,apply,reflection,projection}.rs` and both store adapters under the reviewed port. The existing `write/epochs.rs` concerns lesson quarantine. Use a distinct durable, monotone privacy generation per agent.

1. Make dry-run counts side-effect free. Resolve the intended identity and aliases under the current grant. Reject ambiguity. Treat a multi-agent request as a collection of independently acknowledged stores with visible partial failures.
2. On confirmed removal, commit the restriction, generation increment, minimal opaque request receipt and resumable work together. Deny old reads immediately, including historical reads and cached briefs. While affected rows are still being determined, withhold unverified results. Report queued, in progress and complete separately.
3. Preserve the current resumable scan and final late-write pass in the same erasure transaction. Cover assertion versions, messages and authors, aliases, edges, identities, notes, reminders, projections, activation data, candidate indexes, vector snapshots, jobs and replayable replies. Remove or rebuild a mixed-person derivative only from surviving eligible evidence. Avoid logging removed strings or reversible aliases.
4. A worker captures generation, lease identity and source versions at claim. Recheck all three inside the write transaction that applies the result. A mismatch writes no derived data. Discard the payload, then requeue from freshly read sources only when still eligible. Invalidate resident codes, query caches, ETags, exported snapshots under service control and pending delivery intents. Validate generation again before serving a cached object.
5. Completion requires an audit of every owned surface, including reopen and import. Retain the minimum non-content tombstone needed to prevent replay. Pre-existing external exports, remote processor retention and offline backups have separate boundaries. Record their limitations. An old backup must replay the current removal ledger before exposure.

The shipping person operation pseudonymizes. A stronger product promise to withhold identifying history and person-specific derivatives needs explicit review of shared facts, retained placeholders, physical cleanup and backup retention. Do not equate name replacement with irrecoverable erasure. Never weaken the existing trust checks, key handling or deletion guarantees.

**Race fixture.** Claim extraction at generation 7. Commit the person's removal at 8. Finish the old task, retry its receipt, restart SQLite, query by alias and unique phrase, import an older snapshot, then re-query. Expect no reappearance at any T or K. A second person's independent row remains usable. Repeat with a stale reflection, projection, scheduled reminder and in-flight cache hit. Exercise a crash at each cleanup checkpoint.

## M4.2 · Replace repeated scans with targeted reconciliation

**Sol medium** owns `pipeline/{link,consolidate,replay}.rs` and the corresponding queries. Keep the recent replay pass as a control. Add a dirty-key queue keyed by agent, slot or source, and the maximum revision needing attention. Use an indexed lookup for affected older records so a correction after year two can reach an assertion outside the recent window. Coalesce pending work but advance the checkpoint only in the applying transaction. If a newer revision arrived, leave it pending.

| Candidate pair | Action | Must survive |
|---|---|---|
| Same operation key, identical payload | Replay the saved receipt | One write and one work item |
| Equal typed assertion, same subject, value, compatible validity and authority | Present one canonical candidate, link unique independent support | Original refs, timestamps, confidence, alternative evidence and history |
| Paraphrase with high vector similarity only | Propose a related edge for validation | Separate identities and values |
| Different time, authority, polarity or dimension | Apply M2 revision or conflict rules | Contradictory alternatives and timeline |
| Duplicate report copied through several channels | Count one source lineage for corroboration | Source ancestry and channel diagnostics |
| Outcome arriving after replay | Link once using the existing outcome cursor | Attribution to the applicable trajectory |

Use similarity to find candidates only. Normalize a typed key without deleting raw evidence. Apply an upper bound on compared neighbors and log exhausted windows. Preserve undo through versioned membership. No full vector scan per inserted item and no destructive merge of near neighbors.

## M4.3 · Protect what matters during decay

**Sol medium** owns `pipeline/decay.rs`, `model/activation.rs` and `ingest/reflection.rs`. **Luna medium** supplies a virtual-clock test matrix. Keep separate signals for recency, corroborated support, explicit usefulness, importance, freshness and conflict. Do not count automated replay or repeated hydration as independent user support.

| Protection class | Retention and recall decision |
|---|---|
| Mandatory rules, approved identity, pins, active commitments and selected current high-salience facts | Protect from routine archival and demotion. Reevaluate on explicit revision, expiry, unpinning or completion. Privacy always wins. |
| Current facts with recurring, independent support | Preserve the canonical summary and refs. Allow deep details to move to colder storage. |
| Superseded, unresolved or contradicted assertions | Exclude stale values from current facts and retain eligible history or conflict evidence. |
| Low-utility transient details | Reevaluate tier in short scheduled batches. Preserve a documented recovery path while retained. |
| Proposed insight or learned procedure | Require at least two eligible independent sources, valid citations and no active contradiction. Respect existing reflection restrictions. Never silently promote to rules or identity. |

Track a derivative's dependencies. On correction or source removal make it ineligible before asynchronously recomputing it. Use bounded queues, lease expiration and capped retries with a visible terminal failure. Yield maintenance slices to foreground work. Bound model input, worker count and outstanding bytes. Expose backlog age, not just queue length.

## Exit and recovery

Replay the same held-out personas after 1, 30, 180 and 730 virtual days at 1k, 10k and 100k background records. Compare with maintenance disabled on an equivalent fresh store. Include unrelated noise, paraphrases, delayed outcomes, a changed identity, incompatible near matches and a rare pinned preference. Run before maintenance, after two identical passes and after restart. A second pass must add no duplicate logical edges or insights.

Use the [M1 100k miss](m1-results.md#scale-and-consistency) as a control with and without maintenance. Determine whether each missing hop was never admitted, dropped during ranking, omitted during packing or retired by maintenance. Require zero protected-memory losses, false identity merges, stale reintroductions and privacy leaks. Proposed maximum drop in all-required evidence is one percentage point from the small control with confidence intervals reported. Show source count, canonical count, bytes per source, WAL growth, peak RSS, jobs retried, oldest pending job, time to recover and foreground tails. Apply the [common gates](README.md). If a heuristic regresses, turn off its worker, retain the queue and rebuild affected projections from permitted history. Keep revocation, stale-write rejection and cleanup active throughout rollback.
