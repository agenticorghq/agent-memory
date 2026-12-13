# Verification runbook

Use the [M1 guide](m1-evaluation.md) for the new command and the [handoff index](README.md) for the core build, workspace tests and S1–S11 runs. This page records the additional controls to repeat after each milestone. The commands assume the repository root, an isolated scratch volume, the pinned local embedding model, release bench and daemon binaries, and the same datasets on both sides. The legacy [evaluation spec](../../agent-memory-evaluation.md) owns its scoring definitions.

## Before measuring

- Record commit, changes, lockfile, compiler, host, CPU quota, storage class, free space, model hashes, corpus digests and cache state. Keep the existing safety allowlist and generated files clean. Use a new result directory for each candidate and retain stderr, stdout, return status and structured results separately.
- Set `AGENT_MEMORY_MODEL_DIR` to the real model. Supply the corpus root in `CORPORA_DIR`, LongMemEval-S and parity-checked embedding data in `LME_DATA`, the comma-separated frozen IDs in `LME_IDS`, the fast local cross-encoder in `RERANK_DIR`, and the two separate recorded inputs in `CALENDAR_CACHE` and `EXTRACT_CACHE`. Missing inputs are open checks. Do not silently substitute synthetic embeddings or invoke a paid extractor.
- For the original 35-question LongMemEval sample, group question IDs containing `_abs` separately. Among the rest keep those with a user turn marked as evidence, grouped by question type. Sort each group by SHA-256 of the UTF-8 ID and take the first five. This yields 30 positives and five negatives. Use the same frozen IDs on both builds. Extend evaluation on an untouched set before making general claims.
- The calendar control uses noon UTC on 2024-03-01, 2025-01-01, 2026-03-31, 2026-05-04, 2025-07-12, 2024-02-29, 2025-12-31 and 2026-12-13. Each date has yesterday, day before yesterday, three days ago, two weeks ago, last Monday, three explicit formats for twenty days earlier, and one month ago clamped to the previous month. Leave approximate, conflicting and future expressions unresolved. Score exact dates and intentional nulls separately.

## Correctness

```sh
bench=target/release/agent-memory-bench
out="$(mktemp -d)"
for suite in S7 S10 S11
do
  AGENT_MEMORY_TRACE_PHASE=P1b "$bench" run --suite "$suite" --backend sqlite --out "$out/$suite.json"
done
AGENT_MEMORY_TRACE_PHASE=P1b "$bench" run --suite S10 --backend memory --out "$out/memory-S10.json"
AGENT_MEMORY_TRACE_PHASE=P1b AGENT_MEMORY_REQUIRE_MODEL=0 AGENT_MEMORY_MODEL_DIR="$out/absent-model" \
  "$bench" run --suite S10 --backend sqlite --out "$out/lexical-S10.json"
"$bench" event-dates --cache "$CALENDAR_CACHE" --out "$out/calendar.events"
"$bench" extract-sessions --provider replay --data "$LME_DATA" --cache "$EXTRACT_CACHE" --report "$out/extraction.json"
"$bench" longmemeval --data "$LME_DATA" --backend sqlite --workers 1 --embed-threads 2 \
  --only "$LME_IDS" --k 20 --max-tokens 1000 --out "$out/lme"
"$bench" s3-real --part codes --corpora "$CORPORA_DIR" --out "$out/codes.md"
"$bench" s3-real --part lexical --corpora "$CORPORA_DIR" --out "$out/lexical.md"
```

Check the actual vector flag in each trace report. Inspect failed extraction jobs and rejected facts even on a successful exit. Require evidence coverage, rankings, refusal counts and memory tokens from per-question records. The Phase 0 vector file was a 10k prefix of Wikipedia, despite the larger corpus filename. The lexical run used 100k BEIR NQ passages and 3,452 queries. Record actual rows. Never compare a subset to an unlabelled full run. For reranker experiments reuse equivalent copies of verified stores, change one setting, and record the time and coverage difference.

## Timing, capacity and durability

Run timed jobs serially, on a quiet host, with identical compiler and sync settings. Build the light CLI with its shipping profile. Use a dedicated test directory for every store. These commands create substantial test data.

```sh
cargo build --locked --profile cli -p agent-memory
"$bench" lexical --rows 10000 --queries 300 --backend sqlite
"$bench" scale --corpora "$CORPORA_DIR" --root "$out/scale" --rows 10000 --entities 1000 \
  --queries 300 --budgets 1000:20,12000:200 --rerank "$RERANK_DIR" --out "$out/scale.md"
"$bench" capacity --dir "$out/capacity"
"$bench" remember-e2e --sizes 10000,100000 --calls 100 --work "$out/writes"
"$bench" recall-fusion --sizes 10000,100000 --calls 100
"$bench" recall-e2e --work "$out/recall" --calls 100
cargo test --locked -p agent-memory-server --test crash_loop -- --ignored --nocapture crash_loop_fifty
"$bench" blocklevel check --dir "$out/block-check"
```

- A network-namespace failure blocks the official end-to-end result. The audit's separate smoke comparison used a real CLI and pinned local TLS daemon on loopback with warmed indexes, no cross-encoder, and 200 calls each to full Context, matching-tag Context, previously unseen Recall, the same queries repeated and two-message Capture. Use the same query order. Record daemon VmHWM, token counts, timeouts, missing vectors and late branches. This fallback does not satisfy namespace isolation.
- Run the full durability, mounted LazyFS fault-injection and block-level controls only on a runner equipped for those repository tests. The block-level check above reports prerequisites and does not inject faults. Include normal crash recovery and the longer crash-loop result separately. Process kills cannot establish physical power-loss safety.
- M5 also requires a mixed fleet profile with the chosen client count and open-store budget. Publish active agent count, queue age, load mix, overload and percentiles. Treat shared-VM capacity as provisional. Record p50, p95, p99, CPU, RSS, disk, model availability, dropped work, tokens and observed coverage for each relevant condition.

## Final candidate checks

The M6 release run uses the locked workspace with one test thread. Set
`AGENT_MEMORY_MODEL_DIR` to the embedding model and `RERANK_DIR` to the local
cross-encoder before running. Stop other CPU and disk workloads during timing.
Keep the process crash loop separate from the CLI timings. Check that the model
measurements print actual rows, since an unavailable model can skip the work.

```sh
export AGENT_MEMORY_REQUIRE_MODEL=1
cargo test --locked --release --workspace --no-fail-fast -- --test-threads=1
cargo run --locked --release -p agent-memory-codegen -- check
AM_CRASH_CYCLES=50 cargo test --locked --release --workspace --test crash_loop -- --ignored --nocapture crash_loop_fifty
cargo test --locked --release --workspace --test budgets -- --ignored --nocapture
AGENT_MEMORY_RERANK_DIR="$RERANK_DIR" cargo test --locked --release --workspace --test rerank -- --ignored --nocapture speed_report
AM_LAT_N=10000 AM_LAT_CALLS=70 AM_LAT_CLASSES=8,16,32 \
  cargo test --locked --release --workspace --test recall_latency -- --ignored --nocapture recall_branch_timing
AM_LAT_N=10000 AM_LAT_CALLS=500 \
  cargo test --locked --release --workspace --test recall_latency -- --ignored --nocapture recall_latency_by_query_length
```

The CLI budget test uses 30 warm-ups and 500 samples per condition. Its stub
uses the real server's identity and returns immediately. It times the client
and transport. The optional CLI memory assertion needs GNU `/usr/bin/time`.
Use the daemon and corpus tests for full retrieval latency.

Run each archive size in its own process for independent peak RSS. The first
series uses lexical and graph retrieval. The second also embeds every stored
row. M6 added the 100k real-embedding run, which took about 34 minutes here.
Each archive uses one profile. Report the four-profile fit, confirmation and
reopen runs separately.

```sh
for n in 1000 10000 100000
do
  "$bench" persona --backend sqlite --server --vectors off --sizes "$n" --out "$out/archive$n.json"
done
for n in 1000 10000 100000
do
  "$bench" persona --backend sqlite --server --vectors on --sizes "$n" --out "$out/model$n.json"
done
"$bench" persona --backend sqlite --server --vectors on --personas 4 --mode reopened --out "$out/reopened.json"
"$bench" fleet --root "$out/fleet" --agents 20 --memories 1000 --max-open 8 \
  --requests 1000 --clients 2 --zipf 0.8,1.0,1.2 --cold 20
```

After freezing the runtime and scoring rules, run the reserved split once and
retain the first result and its exit code even if it fails. A split used for
tuning loses its value as an independent check.

```sh
"$bench" persona --backend sqlite --server --vectors on --seed 42 --split heldout \
  --personas 4 --strict --out "$out/heldout.json"
```

## Result review

Use the [frozen M1 measurements](m1-baseline.json) for the new benchmark. Compare the hash of each fixture before comparing its rows. Match each logical key exactly once. Reconcile unsupported and blocked observations separately from failed expectations. A new success after a previously unsupported operation requires a real positive and negative control. Keep the original failing row and its reviewed resolution in the milestone report. Escalate privacy, missing evidence, rule, crash or consent regressions before promoting any candidate.
