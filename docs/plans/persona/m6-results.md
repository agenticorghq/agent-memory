# M6 · Integrating a long-lived agent

The [quickstart](../../persona-quickstart.md) is the runnable entry point. The
candidate at `bc14831` provides a blocking [Rust SDK](../../../crates/agent-memory-cli/src/sdk.rs)
in the existing light client crate. The SDK and CLI share identity resolution,
authentication, transport and generated messages. The SDK has no implicit offline
queue. A host must journal its own uncertain writes.

## Changes and limits

- **Authentication and compatibility.** Protocol 1.2 advertises four independent
  [capabilities](../../agent-memory-interfaces.md#persona-capabilities-in-protocol-12).
  The typed client waits for the final authenticated HelloOk before sending an
  operation that depends on one. It also checks identity before sending a write
  with an expected server ID. The SDK requires an agent role and expected server.
  Basic reads can still use the CLI's single flight. A stale cached device token
  cannot cross a device change. Renew a device proof once and retain the write key.
- **Deadlines.** One monotonic budget covers transport attempts and credential
  renewal. Synchronous hostname lookup and Unix socket connection can overrun
  that budget in the OS. The daemon starts its own operation clock on receipt.
  Timing out after dispatch leaves the outcome uncertain.
- **Offline writes.** Eligible CLI writes retain the original server, agent,
  credential digest, timestamp, operation key and request bytes. A repeated
  receipt cannot replace its payload or reset its age. Version 2 uses `.amp2`
  so older clients leave these records alone. A changed scope, unknown binding,
  future timestamp or age of 24 hours or more blocks replay. Inspect v1 records
  manually. The [recovery guide](../../agent-memory-server-and-cli.md#7-offline-behaviour)
  covers the window and refusal policy. The queue holds private request content
  on the local filesystem. Capture and raw JSON stay outside it.
- **Deletion and store changes.** M5's review identified an interval between
  commit and cache invalidation when a second caller could receive the original
  receipt. A successful Forget retry now invalidates cached vectors too. The
  query key includes the store ID and the engine takes a cache ticket before
  opening the store. Archive, purge, detach and attach release resident agent
  state. Lookup expiry stays at five minutes. The existing maintenance scheduler
  also sweeps idle entries on a 30-second cadence when running. This releases
  allocations and gives no guarantee of physical memory zeroing.

## Compatibility and onboarding checks

A disposable Linux installation ran the three published builds, then the
walkthrough in **10.36 seconds**, excluding compilation. The CLI profile binary
was 1,657,208 bytes. The local daemon had automatic downloads disabled. The script
verified receipt reuse, a matching pinned tag, explicit correction, reminder
delivery, session isolation, a denied cross-agent call and restart recovery.
Two Rust runs used the same store. Both returned the same capture and correction
refs. The second returned the updated fact and no duplicate due occurrence.

Each real binary pair below used a newly initialized SQLite root. The test enrolled
a device, logged in, wrote and read an assertion, requested a brief with AMP-JSON,
matched its tag, restarted the daemon and replayed the same keyed assertion. V1.1
here refers to the previous M5 binary. It understands brief JSON but does not
advertise the new flags. The typed 1.2 client therefore refuses the same extension
on 1.1 even though that particular server can parse it.

| CLI | Daemon | Result |
|---|---|---|
| M5 | M5 | Baseline lifecycle passed |
| M5 | M6 | Existing commands and response handling passed |
| M6 | M5 | Legacy lifecycle passed, typed brief refused with `unsupported` |
| M6 | M6 | Lifecycle and typed brief passed |

Additional tests used a simulated older AMP peer to check the absence of request
bytes on refusal. All nine compatibility tests and four live SDK tests passed.
All 12 offline tests passed after a fixture correction. Its five-character control
payload violated the existing eight-byte minimum. The test now uses valid text
for every record and still requires exactly one replay with the four ineligible
files intact. The SDK checks include Unix and pinned TLS, bound and unbound users,
an expired token, separate worker sessions, restart and deadline propagation.

Two code-generation passes produced identical output and `agent-memory-codegen
check` passed. The kernel refused a non-secret keyring probe with EPERM inside and
outside the sandbox. The private runtime-file fallback, expiry, logout and no-cache
paths passed. Successful kernel storage still needs a runner that permits it.

## Persona regression checks

Seed 42, Granite 384, server, no cross-encoder. Each row counts four profiles
once. Both backends repeated the fit set with identical rankings. The four M6
rows match M5 on all the measures below.

| Condition | Passed | Complete primary at 10 | NDCG / MRR at 10 | False factual injections |
|---|---:|---:|---:|---:|
| Fit, memory | 176/176 | 68/68 | .9603 / .9412 | 0/44 |
| Fit, SQLite | 176/176 | 68/68 | .9603 / .9412 | 0/44 |
| Confirmation, SQLite | 176/176 | 68/68 | .9494 / .9265 | 0/44 |
| Fit, SQLite after reopen | 176/176 | 68/68 | .9603 / .9412 | 0/44 |

Every row passed all 16 episode evidence checks and four separate negative
reminder checks. Without vectors, immediate and settled server cases passed
44/44 on each backend. SQLite passed 44/44 under strict scoring and on reopen.
The direct engines passed 42/42 with the two server hook cases unsupported. The
invalid-size control exited 2. The real 1k SQLite run scored 44/44 with .9091
NDCG and 17/17 complete primary results.

### Comparing the same questions

The original four-profile fit had 160 executed checks. Three extensions per
profile were initially unsupported, and one negative reminder check was added.
All 160 original executed keys still match by persona, case ID, expected evidence
and kind. They moved from 100/160 to 160/160. Confirmation went from 96/160
to 160/160 on its own matched set. The stored M1 fixture hashes and results agree
with the [frozen manifest](m1-baseline.json).

| Matched fit Recall calls | Calls | M1 mean tokens | M6 mean tokens |
|---|---:|---:|---:|
| All, including ambiguity and conflict | 120 | 285.25 | 196.38 |
| Answerable | 68 | 250.44 | 261.18 |
| Absent | 44 | 323.43 | 64.46 |

These are estimated tokens reported by the benchmark. The overall reduction
came mainly from suppressing unsupported evidence. The mean positive pack grew,
and p95 across the matched calls rose from 417 to 433. Including the four new
revision reads gives 124 fit Recall calls with a mean of 197.64 tokens.
