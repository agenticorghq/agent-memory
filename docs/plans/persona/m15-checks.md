# M15 · Test, recovery and replay checks

The [reviewed reader](m15-verification.md) at `ae9e0d1` passed the
locked release workspace with the required model. The six default
exclusions ran separately and passed. Host-level durability checks
remain open.

## Automated checks

| Run | Outcome |
| --- | --- |
| `cargo test --release --locked --workspace --no-fail-fast -- --test-threads=1` | 1,111 passed, 0 failed, 6 ignored |
| Generated interface check | Exit 0 |
| Paired comparison example | 2 passed |
| Explicit measurements | Managed model reload, CLI budgets, reranker speed, branch timing, query lengths and verifier cost passed |
| Forced process termination | 50 cycles across nine agents. No acknowledged write lost or doubled. |

The default workspace includes the authorization, privacy, reader
pressure, deadline and recovery suites. The corresponding M14
follow-up had 1,068 passing tests. Counts changed with coverage.
The process test driver launched development builds of the CLI and
daemon. It recorded 128,773 acknowledged writes and 204,072 presence
checks after restarts. The [earlier run](m14-compatibility.md)
recorded 163,573 and 201,612 respectively. The different fault
schedules preclude a comparison of write throughput.

The CLI budget test measured local startup p50 / p95 of 0.91 / 1.15
ms. Unix socket calls took 1.13 / 2.67 ms and loopback TLS calls
1.68 / 2.15 ms. The separate model-free SQLite verification probe
took 31–45 microseconds p50 and 46–70 microseconds p95 across four
shapes, with 200 calls each. These probes exclude the scheduled
arrival load used for the [service comparison](m15-service.md).

## Trace and persona controls

The standard run had 7,238 passes, 61 skips and zero failures on each
of SQLite, memory and the SQLite server. M14 had the same counts.
The extended SQLite runs included the skipped groups and passed
S7 (82), S10 (54) and S11 (122). S10 also passed all 54 cases in
memory and on SQLite with the model unavailable. The extended runs
repeat some default cases and should be counted separately.

| Control | Result |
| --- | --- |
| Settled server with vectors, four fit histories per store | 176/176 per store. No ranking changes on the second iteration. |
| Settled server without vectors, one fit history per store | 44/44 per store |
| SQLite reopen with and without vectors | 176/176 and 44/44 |
| Immediate reads without vectors | 43/44 per store. The cross-session handoff abstained before settlement. |
| Direct engine without the server | 42/42 executed per store. Two hook cases require the server adapters. |
| Invalid sizes | Rejected with exit 2 |

The strict confirmation, heldout and audit groups exited 1.
Their retrieval failures count in the quality results. The
[incomplete independent comparison](m15-independent.md) and its
namespace repair are separate from these regression checks.

## Replay and unavailable infrastructure

* The calendar control resolved 72 of 96 events from text. The
  remaining 24 stayed on the session day. The hand-authored cache
  already dated its one event.
* The two saved PersonaChat sets contained seven and six sessions.
  Validation applied five memories per set with zero job failures.
  The output matched M14 byte for byte. This only tests saved output.
* The LongMemEval-S extraction replay exited 1. All 20 jobs lacked
  recordings. No inference ran, so there is no extraction accuracy
  estimate. The [35-question retrieval test](m15-transfer.md) ran
  independently.
* Network-isolated end-to-end testing exited 1 because the host
  denied `unshare -n`. The measured CLI used loopback TLS.
* Block fault testing exited 3 at preflight. There was no loop
  controller, device mapper or privileged reference runner.
* Power-loss testing exited 1 without a mounted LazyFS. Although
  `/dev/fuse` opened, the host rejected a private user-only FUSE
  mount. Process-crash recovery cannot certify either fault mode.

## Development failures and retries

An early development run exposed two failures in the new personal
and follow-up questions. Both passed after review. Two wall-clock
assertions concerning the vector cutoff and late cache fill failed
in development builds. Each passed on three isolated retries.
All ten deadline checks passed together on the retry, in the final
focused run and in the release workspace. The focused run on the
reviewed implementation passed 419 checks with one ignored timing
probe. The synthetic venue test failed before the parsing correction
and passed afterward. No production deadline or scorer was relaxed.
