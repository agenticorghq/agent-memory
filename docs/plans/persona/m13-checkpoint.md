# M13 · Verification checkpoint

**Hold release.** The current code is `7725a6f`. The measured results
below belong to `bcecf07`, before a file split. The
[last complete release assessment](m12-results.md) remains in effect.
We have no M13 score on the four independent histories and no paired
service measurement yet.

## What changed

The [design](m13-architecture.md) and [verification protocol](m13-verification.md)
cover the changes and their limits.

* Recall reuses eligible entity mentions to connect two visible sources.
  A shared entity makes the second source worth checking. Only a
  supported location and object can complete the answer.
* Competing reports now distinguish actor, amount, unit, action and
  scope. Property checks also distinguish an intended action from one
  that took place. Event intervals require local evidence for the
  action and its date.
* Under contention, a cold embedding can run outside the SQLite
  evidence snapshot. The second checkout shares the original wait
  budget. A changed privacy epoch invalidates the first admission.
  Tests with a blocked encoder exercise this behavior. Production
  latency and timeout rates still need the paired workload.
* Offline extraction now returns a failure exit code when jobs fail.
  It saves the report so a caller can inspect the failures.

## Evidence before the split

| Check on `bcecf07` | Observation |
|---|---|
| Development checks | 337 passed |
| First 16 disclosed histories | 704/704 on both M12 and this build |
| Explicit UTC day differences on these histories | 1/28 on M12, 6/28 on this build. No inconsistencies found in the six calculations |
| Evidence matrix, each store | 1,885/1,920 on both builds. All 960 required abstentions passed. 35 supported properties were withheld |
| SQLite, memory and SQLite server traces | Each had 7,238 passes, 61 skips and zero failures |
| Recorded conversation extraction | All 13 sessions matched M12 byte for byte |
| LongMemEval extraction replay | 20 missing recordings out of 20 jobs. The process exited 1 after saving the failures. M12 exited 0 |
| Code generation | Passed |
| Locked release workspace | One failing test, `file_size_ratchet`. Five opt-in tests were skipped |
| Process recovery | The terminal disconnected during the 50-cycle run. The outcome is unverified |
| Fault controls | Network namespaces denied, block device support unavailable and LazyFS absent |

The [control review](m13-controls.md) explains the 22 unverified
intervals and why the remaining property refusals matter. The earlier
histories are regression checks. Their results cannot establish the
accuracy of a long-lived agent on new conversations.

## What remains to verify

The workspace test found four Rust files above 800 lines. In `7725a6f`
snapshot admission, units, alternative claims and occurrence tests
moved into separate modules. Static comparison retained all 131
existing functions in the affected files and all 33 chronology test
bodies. All 32 Rust files changed under `apps` and `crates` since
`dee96bc` are at most 790 lines. The size check itself is unchanged.
The five input manifests match the 17 distinct files they cover.

1. Compile the revised code and repeat the locked release workspace,
   code generation, model-required tests, process recovery and
   [engineering checks](verification.md). Save a fresh set of reports
   under the revised source hash. Keep the two extraction controls
   separate.
2. Repeat the matrices and all 28 disclosed histories. Score the
   [four frozen histories](m13-independent.sha256) for M12 and M13
   only after both builds are pinned. Report every miss, including
   evidence surfaced for absent facts. Preserve the 173/176 minimum
   and the separate zero-error conditions.
3. Run the two fixed-arrival lists, durable write comparisons, CLI
   timing and six archive profiles through 100k memories. Check vector
   degradation, timeouts, memory and tail latency together. The
   benchmark plan keeps the original targets and durable write policy.
4. Obtain the missing recordings and run the isolation and storage
   fault controls on a suitable host. A clean process restart alone
   cannot verify power-loss safety.
