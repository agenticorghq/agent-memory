# M3 · Persona, relationships and turn-start hydration

**Proposed design.** Depends on the [M2 read scope and evidence decision](m2-accuracy.md). Ship an opt-in brief through the existing Context operation. Preserve the current default output and ETag contract for older hosts. A host should be able to resume a conversation, apply its rules, notice an outstanding commitment and ask for evidence without reloading the transcript.

## Ownership and data flow

```mermaid
flowchart LR
    A[Authorized turn and session] --> S[Consistent read scope]
    S --> P[Current rules, self, committed notes]
    S --> U[User, relationships and active goals]
    S --> D[Due commitments and touched watchpoints]
    S --> E[Relevant evidence and session deltas]
    P --> B[Deterministic selection and budget]
    U --> B
    D --> B
    E --> B
    B --> V[Verify generation and authorization]
    V --> R[Typed brief and fenced rendering]
```

| Section | Who can change it | What is eligible |
|---|---|---|
| Rules | Existing administrators and approved rule workflow | Current mandatory policy, plus applicable scoped rules from trusted seeds. Never inferred from text. |
| Self | Existing identity edit and revert path | Approved stable traits and role boundaries. Suppress rule conflicts and retain the warning. |
| User and relationship | Verified assertions from M2, scoped to the intended person | Current preferences, communication style, key contacts and active goals with refs. Never convert a user trait into agent identity. |
| Episodes, facts and lessons | Authorized sources and validated derivatives | Minimal distinct support for the present task. Keep user quotes and learned suggestions inside the data fence. |
| Follow-ups | Explicitly confirmed commitments and existing watchpoints | Due or overdue commitments and matching touches. A mention, a plan and a confirmed obligation have different effects. |
| Notes and deltas | Existing commit and staging rules | Committed agent notes in the stable section. Session-specific staging stays private to that session. |

One agent can have many sessions and interact with several people. Require an authenticated binding to the user entity. An ambiguous name, a missing binding or a denied scope omits personalized fields and reports the appropriate status. Never share a cached user block across bindings.

## M3.1 · Freeze the interface and cache lifetime

**Lead** reviews the optional request fields for brief profile, bound user, task hint and budget. Define one selected entry with section, stable ref, version, source refs, confidence status, estimated cost and safe display text. A response carries selected entries, stable block and tag, dynamic delta, next time boundary, omitted counts, overrun and degradation. Use the existing IDL workflow in [M6](m6-integration.md) in this milestone for any exposed fields.

**Sol medium** owns `crates/agent-memory-core/src/read/context.rs` and `identity/self_model.rs`. Today the stable text is rebuilt before the tag comparison. Identity alone allows 1,200 estimated tokens. Cache a compact immutable projection on the opt-in path only. Key by agent, authorized scope, privacy generation, permission revision, identity/rule/committed-note generations, profile version, language, budget and flags. Revalidate on expiration or revision change. Store no token or raw secret in a key. Never reuse stale text on lookup failure.

Keep the existing pinned tag as the first 16 hex digits of BLAKE3 of the exact pinned bytes. An unchanged tag can omit only that block. The primer, staged notes, user state, time-dependent reminders and touched rules must still be considered on every call. Return a full block when the caller has no local copy. Recalculate expiry at the earliest rule, identity, authorization or selected fact time boundary. Invalidate on edit, revert, merge, delete, committed note change, role change and erasure. Compare the generation again before returning. Do not hold a writer lane while rendering.

## M3.2 · Make selection deterministic

**Sol medium** works in `read/recall/pack.rs`, `read/context.rs`, `render` and `sanitize`. **Luna medium** independently supplies golden byte and budget tests for the two stores. Keep the existing rules outside the memory fence. Escape fence-shaped data and untrusted instructions. Derive typed results and rendered text from the same selected entries.

1. Reserve separators, refs, active mandatory rules and material conflicts. Preserve the existing safety requirement even when it exceeds the requested budget. Set a visible overrun, return the actual count and omit optional content. A host that cannot fit mandatory policy must fail closed.
2. Select approved self lines in facet, strength, stable-ref order. Include the most relevant user state and due follow-ups, then committed notes and task evidence. Keep complete multi-hop support together. A partial set carries an insufficient-support status.
3. Deduplicate by assertion version and evidence identity across sections. Preserve opposing sides of a conflict and distinct supporting hops. Score optional groups by supported utility per additional token and break ties with section order and stable refs. Avoid a second model call.
4. Charge the exact rendered line, including fence, citation and ellipsis. Use the engine estimator consistently and audit the difference with the host tokenizer offline. Drop redundant optional lines before truncating a gist. A shortened entry must keep a usable ref. Recount after rendering.

| Proposed profile | Target estimated text tokens | Accounting |
|---|---:|---|
| Compact first hydration | 512 | Starting reservations of 128 rules, 96 self, 128 user and relationship, 80 commitments, 80 notes and evidence. Reassign unused space. |
| Unchanged turn | 100 incremental | Dynamic sections only. Report the first-session primer separately. |
| On-demand Recall | 1,000 | Preserve complete support where possible. Report packed and retrieved coverage separately. |

Compare the full system-prompt cost of pinned bytes plus primer and deltas, and the incremental bytes sent. A cache hit need not save prompt tokens if the host reconstructs the same prompt. Count both.

## M3.3 · Deliver commitments safely

**Lead** reviews the state transitions. **Sol medium** extends `model/notes.rs`, `write/watch.rs`, `read/reminders.rs`, scheduler and both store adapters. Reuse touch matching. The current five-line limit in `read/reminders.rs` is a rendering limit. The extraction schema's ten watchpoints per payload is a separate input limit. Preserve both. In the proposed brief, display at most five reminder lines total across due commitments and matched touches. Put overdue and due items first by deadline and stable ID, followed by touched watchpoints in their existing order. Expose a continuation and remaining counts per type so the host can fetch the rest. A skipped line never confirms delivery. Introduce a separate persisted commitment record only for time-triggered work. Index pending records by agent, status, next UTC instant and stable ID. Keep the original local time, zone, precision, source ref, revision and recurrence policy. Ask for clarification on a DST gap or fold without a known offset.

```text
proposed --confirmation--> active --due instant--> due --acknowledged--> delivered
                              ^                   |                      |
                              +----- defer -------+------ defer ---------+
active / due / delivered --explicit completion or cancellation--> terminal
```

Overdue is computed from deadline and current time. Reading Context never marks an item complete. A due scan and a turn-start read use the same record. A committed delivery intent is unique by commitment, occurrence and revision. Lease briefly, revalidate consent, privacy and revision before handoff, retry with the same delivery key, and require recipient deduplication for at-least-once delivery. Acknowledgment records delivery only. On restart sweep overdue rows in order. Never initiate external messaging without an authorized host policy. For more items than fit, return the remaining count and a continuation. A cancelled or erased item must not be replayed.

## Verification and rollback

| Scenario | Expected check |
|---|---|
| Same snapshot, new process, memory and SQLite | Byte-identical pinned block and ordering. The first call gets its primer independently. |
| Session B after A stages a note | Same stable tag, no A-only text. Committing eligible agent notes changes the tag. |
| A valid old tag, then identity revert or rule edit | Fresh block. Current mandatory policy wins over identity and historical evidence. |
| Same display name in two accounts, then privacy change during a cache hit | No foreign content, no stale bytes and no leaked presence signal. |
| Time advances past a deadline without a write | Same pinned tag can coexist with a new due item. Retry and reopen yield one delivery key. |
| Six matching watches, malicious fence text and a very small budget | Visible omissions, intact safety instructions, escaped data and no forged rule. |

Run the [common gates](README.md) with full, unchanged and touched Context, measured separately. Require all applicable rules, no private text crossover, zero duplicate acknowledged occurrences, no regression in M2 evidence coverage and a reported budget distribution. Proposed hot Context p50/p99 is 3/10 ms. Roll back by disabling brief selection and projection caching. Keep confirmed commitments readable and due work recoverable. Do not disable safety checks.
