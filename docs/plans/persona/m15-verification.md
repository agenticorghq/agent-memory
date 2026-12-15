# M15 · Reproduction and comparability

[Architecture](m15-architecture.md) · [Plan and acceptance gates](m15-plan.md)

Use the [M14 verification commands](m14-verification.md) and
[engineering suite](verification.md) with the following inputs.

| Role | Source | Use |
| --- | --- | --- |
| M14 | `b819dde` | Fresh release benchmark, CLI and daemon for the public sample, service and independent comparison |
| M14 | `ac01192` | Previously completed 36-history regression and two evidence matrices |
| M14 | `92a84b2` | Published [archive](m14-scale.md) and engine reference measurements, taken before the final M14 event correction |
| M15 pilot | `256aedd` | First public, matrix and service diagnostics |
| M15 pilot | `365b22d` | Follow-up reader, public sample and matrix diagnostics |
| M15 pilot | `a4ef046` | Calendar correction, all disclosed cases and unconditional cold reader release |
| M15 | `ae9e0d1` | Reviewed candidate with user episode placement, named work and adaptive reader release |
| New audit | [Manifest](m15-independent.sha256) at `e26458c` | Four new histories, 44 checks per history |

The production and test sources for `ac01192` and `b819dde` match.
Verify that with `git diff --exit-code ac01192 b819dde -- apps crates proto Cargo.*`.
For an independent replay set `group=15` in the M14 procedure. Use
`b819dde` as the first version and `ae9e0d1` as the
second. The control author worked from the fixture contract and
generator only. The history shape and chronology tests ran in a
separate export before integrated scoring.

The first two pilots each lost five cases in the same disclosed timeline
on both stores. In a passive completion the reader could incorrectly
interpret a venue name with an action-noun suffix as the completed
activity. Adding the outer location to the subject alone did not
resolve this. The candidate stops looking for a direct object at the
first prepositional boundary, matching the query parser. A synthetic
test reproduced the error with an unrelated venue before this change.
It checks three venues and three nearby counterexamples. The third
pilot matched both matrices. On the disclosed histories it gained two
cases and lost five [other cases](m15-plan.md). The reviewed candidate
retained both gains and recovered the five losses. None of the three
pilots scored the M15 histories.

## Evidence

* Keep the six earlier manifests and the new one intact. The nine
  disclosed groups comprise fit, confirm, heldout, ordinary audit,
  M8/M9, M10, M12, M13 and M14. Use the first iteration of each,
  match fixture digests, case IDs, model, retrieval settings and
  expected results. Audit each reported interval against its endpoints.
  Count one outcome per case regardless of the number of repetitions.
* Keep the ordinary test fixture in the working tree. In exported
  sources replace only `crates/agent-memory-testkit/src/persona/audit/scenes.rs`
  for a group. Check byte identity and the release executable for
  fixture literals. Restore ordinary audit and verify that it agrees
  case by case. Save each engine revision, report and executable digest.
* Record all cases that changed in either direction. Count evidence
  exposure on negative factual requests even if the status asks for
  clarification. An explicit `conversation_context_only` warning only
  identifies a related passage. A caller must still verify the answer.
  Measure the [wording controls](m13-wording.rs) and both matrices.
* Run the [same 35 public questions](m14-transfer/README.md) at
  `k=20` and 1,000 tokens, SQLite with a single worker and two embedding
  threads. Compare complete target-turn coverage at ten on the 30
  positive questions. Report visible rankings on the five negatives
  separately. A target turn in the pack does not certify the answer.
  This small, previously inspected panel is a transfer diagnostic.

## Cost and failure handling

Run the [M14 arrival schedules](m14-service.md) from the same
100,000-record snapshot, with a new copy for each trial. Keep the
input lists, model, deadlines, pool sizes and CLI transport fixed.
Alternate M14 then M15, M15 then M14, M14 then M15. Preserve failures
in latency distributions and report the fraction of all Recall
attempts completing with their vector branch. Check that the ordinary
reader reserve remains usable while a cold encoding stalls.

Use release builds for timing and the workspace verdict. Record
wall-clock assertion failures on development builds and any retries.
Run the optional budget, recovery, managed model and latency checks
explicitly. Record nonzero commands, including invalid input controls,
incomplete external replay and unsupported host facilities. An
unavailable durability check remains open.

## Independent audit incident and replay protocol

The [first comparison](m15-first-pair.json) is incomplete. All four
personal identity strings lacked a namespace. Both builds rejected
the setup calls, leaving four errors and 28 blocked checks per build.
Both passed 101 of the 144 executed checks. Shape and chronology tests
did not cover the identity input contract. These results cannot
certify privacy, erasure or the release threshold.

Keep the [original fixture](m15-independent/scenes.rs) and its
manifest unchanged. In a separate export apply the [identity-only
patch](m15-identity.patch) with `git apply --unidiff-zero` to the
fixture. The repaired file must have SHA-256
`79caede439db4fdcf00abf62a0134823e39537acceda7d6b1fecfddb011704c3`.
Only the prefix `person:` is added to each identity. Copy the identical
repaired file into both engine exports as described above. Keep all
cases, questions, sources, expected answers, budgets and versions
fixed. Retain the original and replay comparisons separately.
Report whether any of the original 144 completed outcomes changed.
A replay after disclosure cannot count as a fresh independent test.

## Fixture preflight for future audits

The [additional test](audit-identity-preflight.rs) inspects generated
API inputs, including nested authors, with the engine's identity
validator and EntityLink length limits. It does not retrieve or score
anything. On the original M15 fixture the two existing tests passed
and this one failed. On the namespace repair all three passed.

Have the fixture author run this in a separate disposable export before
sealing a group. Set `tree` to the export with the proposed fixture
already installed. Preserve the untouched harness for measurement.

```bash
set -euo pipefail
tests=crates/agent-memory-testkit/src/persona/audit/tests.rs
cat docs/plans/persona/audit-identity-preflight.rs >>"$tree/$tests"
(cd "$tree" && cargo test --locked -p agent-memory-testkit --lib persona::audit::tests)
```
