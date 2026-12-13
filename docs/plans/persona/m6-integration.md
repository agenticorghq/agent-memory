# M6 · SDK, CLI and daemon integration

**Proposed design.** Expose one predictable turn lifecycle over the existing authenticated service. Adopt the approved [M2 evidence contract](m2-accuracy.md), [M3 brief](m3-hydration.md), [M4 privacy lifecycle](m4-hygiene.md) and [M5 operating limits](m5-performance.md). Treat the current [interfaces](../../agent-memory-interfaces.md), [access model](../../agent-memory-access.md) and [wire protocol](../../agent-memory-protocol.md) as the shipping specification. Names for new fields below are design proposals.

## One host lifecycle

```mermaid
sequenceDiagram
    participant H as Agent host
    participant C as Rust client or CLI
    participant D as Authenticated daemon
    participant W as Bounded workers
    H->>C: Begin turn with agent, session and user binding
    C->>D: Context with previous pinned tag and touches
    D-->>H: Current rules, pinned block or unchanged flag, deltas and due items
    opt More evidence required
        H->>D: Recall with query, scope, deadline and token budget
        D-->>H: Decision, facts, evidence refs, conflicts and degradation
    end
    H->>C: End turn with source messages or explicit assertions
    C->>D: Capture or Remember with stable operation key
    D-->>C: Durable receipt or explicit refusal
    D->>W: Lease committed work
    W->>D: Submit under lease, source revision and privacy generation
```

**Example behavior.** A host opens a session with a verified user binding. On the first turn it stores the returned pinned bytes and tag in the permitted scope. On a subsequent matching tag it reuses those bytes and still applies new rules, reminders and session deltas. A location question may need a point-in-time Recall. Only supported facts enter the answer. A missing fact prompts clarification. At turn end the host submits the conversation once. It uses Remember separately for an explicit correction with a reference to the old assertion. Do not duplicate every captured message as a fact.

## M6.1 · Freeze the wire behavior

**Lead** approves enum semantics, permissions, backward compatibility and migration. **Sol medium** owns the IDL and code generation. Introduce fields when their producing milestone ships, then review the complete contract here. Use additive optional fields and new stable field numbers. Preserve defaults, field names, existing enum meanings, role annotations and operation IDs. Reserve removed IDs and names. Do not assume every JSON decoder ignores new fields.

| Operation | Minimum request | Host obligation |
|---|---|---|
| Context | Authenticated agent and session, optional pinned tag, touched items and authorized binding | Apply policy outside the data fence. Rehydrate if local bytes are absent. Process dynamic deltas even when pinned text is unchanged. |
| Recall | Query, budget and optional effective time, knowledge revision and source scope | Handle supported, qualified, ambiguous, conflicting, absent and degraded responses explicitly. Preserve citations. Do not turn a timeout or denied request into an absence. |
| Get / About | Authorized ref or unambiguous entity | Resolve using the same read scope. Withhold inaccessible or erased provenance. |
| Capture | Complete ordered events, message authors and stable operation key | Confirm acceptance per event. Handle size, validation and admission failures. Do not silently drop a suffix. |
| Remember / Reflect | Atomic assertion or supported lesson, source and operation key | Distinguish committed source from pending extraction or consolidation. Carry an explicit replacement ref for corrections. |
| Watch / follow-up | Existing touch condition or confirmed due time under the new capability | Persist delivery key, acknowledge receipt separately from completion, and cancel explicitly. |
| Forget | Authorized target, reason and operation key | Present dry run, queued state, per-store progress, completion or failure accurately. Never claim immediate purge from a queue receipt. |

Use `docs/agent-memory-interfaces.md` §14 as the IDL source. Run the following in a clean working tree containing the intended source edits.

```sh
cargo run --locked -p agent-memory-codegen -- all
cargo run --locked -p agent-memory-codegen -- check
git diff --check
```

Review extracted protos, envelopes, descriptors, generated Rust types and catalogue together. A second generation must produce no further differences. Verify CLI operation tables, JSON examples and help separately. Do not assume a working SDK, OpenAPI client or TypeScript package is generated merely because the IDL describes it.

## M6.2 · Make retries safe

**Sol medium** owns `crates/agent-memory-cli/src/{commands,request,session,client,spool,account}.rs`, server `src/{gateway,auth,admit,hooks}/` or their module files, and the proposed thin Rust client. Share transport and decoding behavior. Avoid a second retrieval engine. The client owns a session, typed requests, absolute deadline, operation key and retry policy. Keep privileged operations explicit.

| Failure | Required action |
|---|---|
| Local server offline before a write | Queue only when the operation, credential context, storage policy and size are eligible. Report local persistence separately from server commit. |
| Wire timeout after send | Retry with the identical operation key and payload under the same tenant. Use a receipt lookup if supported. Never issue a new key for an uncertain write. |
| Backpressure or full spool | Report a retryable refusal with a bounded delay or an actionable size error. Do not evict acknowledged work. |
| Server identity mismatch, denied grant or revoked credential | Fail closed. Do not silently change server, impersonate an admin, spool a denied request or retry indefinitely. |
| Model unavailable or deadline too short | Return permitted degraded evidence and a visible status. Keep current policy checks. |
| Missing capability | Negotiate explicitly or return unsupported. Never translate a historical or privacy request into a weaker current read. |

Today `commands.rs` can spool eligible non-forwarded Remember, Reflect and Forget calls on offline errors when the request uses the supported path and a known agent. Raw JSON input and Capture are outside that path. The current record limit is 256 KiB with 1,000 records and 64 MiB total. An envelope adds bytes even to an in-limit episode. Preserve the existing fsync, atomic rename, directory sync, credential-free record and rejected-record behavior.

Treat optional offline Capture as a separate review. Require explicit local storage consent, the approved key and redaction policy, an envelope-aware limit, a purge path and a replay barrier for changed generations. Provide an explicit rejection or a versioned chunk protocol with one commit receipt and idempotent ordering. Never store tokens in a queue. When an old client cannot enforce the deletion barrier, reject stale records at the daemon. A local queue cannot guarantee deletion on a device outside the service's control.

## M6.3 · Compatibility and onboarding

**Luna medium** owns tested examples, help and version-pair fixtures. **Sol medium** verifies server and transport parity. Use a disposable store and synthetic, non-secret data. Include a small compiling Rust example and equivalent CLI transcript for enrollment, first Context, matching tag, Recall, Capture, an explicit update, a scoped refusal and recovery after restart. Also cover a local copilot and two subagents sharing the intended agent while isolating session notes.

| Client / server | Acceptance |
|---|---|
| Previous client / new daemon | Existing commands, auth flow, fences and default budgets work unchanged. No new required input. |
| New client / previous daemon | Legacy operations work. Unsupported new semantics are clear and no unsafe fallback occurs. |
| New client / new daemon | Rust, CLI and supported protocol adapters agree on status, refs, deadlines, idempotency and redaction. |
| Different agent, expired token or wrong pin | No unauthorized bytes, credentials in diagnostics or cross-scope retries. |
| Offline, full disk, restart and retry | No duplicate application, lost acknowledged write or claim of remote success while queued. |

Run CLI, server access, enrollment, token cache, protocol, offline, hook, limits and crash-loop tests alongside the [common gates](README.md). Test kernel keyring success and fallback as separate conditions. On a host without keyring support, verify the private runtime file and absence of persistent tokens explicitly. Preserve any environment-specific test failure in the report.

## Exit, rollback and Phase 3

A clean installation must complete the local example from published instructions, with elapsed time and prerequisites recorded. Require a second run with no duplicate data, a successful compatibility matrix, no codegen drift and a documented remedy for each failure class. Roll back client conveniences independently. Keep new receipts, tombstones, permissions and privacy checks enforced by a compatible daemon. Drain eligible queued work safely before any format change.

The lead publishes the Phase 3 scoreboard against the frozen baseline and immediately preceding milestone. Include raw numerators, denominators, confidence intervals, operational limits, remaining defects and unavailable security or durability evidence. A blocked release check remains open even if the demo succeeds.
