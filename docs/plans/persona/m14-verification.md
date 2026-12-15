# M14 · Reproducing the comparison

Follow the [design](m14-architecture.md), [acceptance plan](m14-plan.md)
and [engineering suite](verification.md). Save both sources, binaries
and reports. Run the entire comparison with the same Granite 384 model
and the same host configuration. Preserve nonzero results.
Keep a disposable copy of the settled LongMemEval stores to
[check evidence coverage](m14-transfer/README.md) after scoring.

## Freeze the inputs

The baseline is `c6ff401`. The [four new histories](m14-independent.sha256)
were committed in `9724166`, before implementing the reader. These
histories occupy the existing audit slot in a disposable build. Only
the fixture file is replaced. Do not copy any new engine code into
the baseline or use a score from this set to select the candidate.

The 32 previously disclosed histories are eight groups of four. Use
the ordinary fit, confirm, heldout and audit splits and the audit slot
for groups [M8/M9](m89-independent.sha256), [M10](m10-independent.sha256),
[M12](m12-independent.sha256) and [M13](m13-independent.sha256).
Compare the first iteration only. The versioned reports from the
earlier M13 reader are the baseline on those groups. Keep development
runs separate. A test on an already disclosed group measures regression
and recovery.

## Run one matched comparison

In a checkout containing all the fixtures, set `candidate` to the
frozen reader commit, `group` to a fixture group such as `13` or `14`
and `AGENT_MEMORY_MODEL_DIR` to the local model directory. Use a fresh
output directory for every comparison. The following Bash procedure
isolates both source trees and uses a separate build directory per
version. Budget enough disk space for both release builds.

```bash
set -euo pipefail
out=$(mktemp -d)
fixture="docs/plans/persona/m${group}-independent/scenes.rs"
slot=crates/agent-memory-testkit/src/persona/audit/scenes.rs
sha256sum --check "docs/plans/persona/m${group}-independent.sha256"
for version in c6ff401 "$candidate"; do
  revision=$(git rev-parse "$version^{commit}")
  tree="$out/$version"
  mkdir "$tree"
  git archive "$revision" | tar -x -C "$tree"
  cp "$fixture" "$tree/$slot"
  cmp "$fixture" "$tree/$slot"
  (
    cd "$tree"
    export AGENT_MEMORY_GIT_SHA="$revision" CARGO_TARGET_DIR="$tree/target"
    cargo build --locked --release -p agent-memory-bench
    sha256sum target/release/agent-memory-bench "$slot" > inputs.sha256
  )
done
for version in c6ff401 "$candidate"; do
  tree="$out/$version"
  code=0
  "$tree/target/release/agent-memory-bench" persona --split audit \
    --backend sqlite --server --vectors on --personas 4 --seed 42 \
    --strict --out "$tree/report.json" || code=$?
  printf '%s\n' "$code" > "$tree/exit"
  test "$code" -le 1 && test -s "$tree/report.json" || exit 2
  (cd "$tree" && sha256sum --check inputs.sha256)
done
cargo run --locked --release -p agent-memory-bench --example persona_pair -- \
  "$out/c6ff401/report.json" "$out/$candidate/report.json"
```

An exit of one with a complete report can mean the strict quality gate
failed. Check the report before interpreting the exit. The [offline
comparison reader](../../../apps/agent-memory-bench/examples/persona_pair.rs)
checks settings, fixture hashes and expectations. Inspect both case
records for every gain or loss. Verify each printed interval using
its two source dates and the difference in UTC calendar days. Never
credit an observation pair with a calculation it did not provide.
Inspect the names of the evidence sections in the rendered response
as well as structured injection. Count mandatory rule text separately.
Compare tokens only on positive Recall successes common to both.
Keep report bodies local because they contain original memory text.

## Isolate the cost and safety checks

Run these commands from the ordinary source tree with the original
fixtures restored. Repeat the original audit and compare its case
outcomes to check the restoration.

```bash
export AGENT_MEMORY_REQUIRE_MODEL=1
cargo test --locked --release --workspace --no-fail-fast -- --test-threads=1
cargo run --release --locked -p agent-memory-codegen -- check
cargo test --release --locked --workspace --test evidence_grounding \
  report_verification_cost -- --ignored --nocapture
cargo test --release --locked -p agent-memory-bench --example persona_pair
AM_CRASH_CYCLES=50 cargo test --release --locked --workspace \
  --test crash_loop -- --ignored --nocapture crash_loop_fifty
for backend in memory sqlite; do
  code=0
  cargo run --release --locked -p agent-memory-testkit --example evidence_matrix \
    -- "$backend" > "$out/$backend.json" || code=$?
  printf '%s\n' "$code" > "$out/$backend.exit"
  test "$code" -le 1 && test -s "$out/$backend.json" || exit 2
done
```

The timing diagnostic uses a local, model-free engine. Each store
gets ten warmups and 200 measured calls per request type. Check the
packed count on every call. Separate verification time from total
engine time. The local trace records an operator, a question flag,
counts before and after selection and packing, and elapsed time.
A count alone cannot show whether the correct source was available.

Reproduce the [local alignment experiment](../../../tools/m14/README.md)
separately. Compare the same features with the inflection rule,
derivation rule and both trained variants. Inspect the denial and
passive-voice challenge as well as the disjoint generated holdout.

For the deployment comparison, repeat [reader contention, archive and
service measurements](m13-verification.md#reader-contention-and-durability).
Alternate the versions across the same three trials for each query
length. Record the request mix, per-trial tails, unsuccessful attempts,
peak process memory and database sizes. Keep bulk ingestion, compilation
and the crash loop away from the paired service measurements.
