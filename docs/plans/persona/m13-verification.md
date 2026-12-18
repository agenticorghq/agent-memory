# M13 · Verification protocol

Start with the [architecture](m13-architecture.md) and repeat the
[M12 protocol](m12-verification.md) and [engineering suite](verification.md).
Use `dee96bc` for the M12 source. Keep its saved, hashed release binaries
and reports for paired comparisons. Rebuild that source for the fresh
histories. Record the combined M13 source and hashes before scoring
either build on those histories.

## Evidence and dates

* Freeze [four independent histories](m13-independent/scenes.rs) and
  [harness digests](m13-independent.sha256) before implementation. The
  author works without access to earlier scores or implementation.
  Use only the audit slot in a disposable tree. Check structure and
  chronology without observing scores. Run each build once on this
  input after candidate freeze. Use `persona --split audit --server
  --backend sqlite --vectors on --seed 42 --personas 4 --strict` with
  Granite 384, settled reads and default budgets. Preserve failures and
  process exits. Do not iterate against these results.
* Compare 28 earlier histories at the first iteration, including the
  [M12 set](m12-independent.sha256). Match fixture digests, case IDs
  and expectations, then count gains and losses. Report the four new
  histories separately. Require all 176 cases to execute, at least
  173 passes and zero unsupported negative evidence, rule failures,
  missed conflicts, privacy or erasure errors and incorrect date
  calculations. Four independent histories give limited evidence of
  generalization.
* Check every duration in rendered Recall against the two ordered
  sources and their UTC day difference. Count uncertain pairs
  separately. Check both rendered and structured negative packs.
  Compare tokens only on positive Recall checks that both builds pass.
  Keep the 1,920-case evidence matrix on each store, the replay
  controls and all alternate settings separate from persona totals.
* Check `extract-sessions` in sample and full modes with and without a
  local test recording. A real missing recording must still produce a
  failed job in the report and a nonzero process exit. Never substitute
  the test recording in the transfer suite.

## Reader contention and durability

A blocked query encoder makes checkout observable without a timing
threshold. Hold two of three Recall slots. Verify another reader can
acquire the last slot during the wait, a concurrent write is reflected
in the evidence snapshot, an intervening forget triggers one retry and
the old job cannot fill the new cache. Separately hold all three slots
and verify the caller's explicit deadline prevents an encoder job.

Use the same [service schedules and thresholds](m12-verification.md#service-and-storage).
Alternate release builds for three trials on each query list at 25
arrivals per second. Compare all 12,000 arrivals across both versions.
Count reader failures, degraded vectors and successful recalls with no
reported degradation. Measure the stock CLI, daemon peak memory,
durable write capacity, pool sweep and all six scale runs serially
on the same worker. Keep process recovery, offline extraction,
network isolation and hardware fault tests as separate controls.

Verify hashes and restore the standard audit input after disposable
builds. Verify that app, crate, protocol and harness sources match the
frozen candidate at publication. Any unresolved release gate keeps
the engineering branch on hold.
