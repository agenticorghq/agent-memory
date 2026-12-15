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
| M15 | `a4ef046` | Integrated reader with the calendar correction for the full comparison |
| New audit | [Manifest](m15-independent.sha256) at `e26458c` | Four new histories, 44 checks per history |

The production and test sources for `ac01192` and `b819dde` match.
Verify that with `git diff --exit-code ac01192 b819dde -- apps crates proto Cargo.*`.
For an independent replay set `group=15` in the M14 procedure. Use
`b819dde` as the first version and `a4ef046` as the
second. The control author worked from the fixture contract and
generator only. The history shape and chronology tests ran in a
separate export before integrated scoring.

The two pilots each lost five cases in the same disclosed timeline
on both stores. In a passive completion the reader could incorrectly
interpret a venue name with an action-noun suffix as the completed
activity. Adding the outer location to the subject alone did not
resolve this. The candidate stops looking for a direct object at the
first prepositional boundary, matching the query parser. A synthetic
test reproduced the error with an unrelated venue before this change.
It checks three venues and three nearby counterexamples. Neither pilot
scored the M15 histories.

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
