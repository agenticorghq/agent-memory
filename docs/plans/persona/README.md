# Stateful persona memory · engineering handoff

[Start here](../../../START_HERE.md) to resume work. This index preserves
the design decisions, results and verification procedures for each milestone.

**Hold release.** The [M19 assessment](m19-results.md) covers the
[architecture](m19-architecture.md) and [evaluation plan](m19-plan.md).
Replacing closed lexical tables with a compiled Princeton WordNet 3.0
lexicon and a bounded Granite `SpanAligner` lifted [Recall verification](m19-quality.md)
from `2,142` to `2,280/2,288` (`99.65%`, `+138 / −0`, `0/572` unsupported)
across 52 disclosed histories and broke the five-milestone `~89%` ceiling on
the four sealed M19 independent histories (`157 → 165/176`, `93.75%`,
`+8 / −0`, `0/44` unsupported, `4/4` conflicts, `12/12` preferences), `8`
checks short of the `≥ 173/176` release gate. [Scheduled traffic, archive
memory, and capacity](m19-service.md) preserved every M18 performance win
(`20.50 / 43.80 ms` short Recall, `27.20 / 56.79 ms` long Recall, `0/3,600`
late vectors, `331.9 MiB` max warm daemon RSS, `303.1 MiB` 100k vector
archive peak RSS with `0` residual tmp, `14,899 acks/s` `/dev/shm`). See
the [paired quality data](m19-quality.json), [verification](m19-verification.md),
and [scoreboard](m19-scoreboard.json).

The [M18 assessment](m18-results.md) covers the
[architecture](m18-architecture.md) and [implementation plan](m18-plan.md).
[Anonymous unlinked SQLite scratch](m18-memory.md) cut 100k vector
archive peak RSS from `736.9` to `297.5 MiB` (`≤ 512 MiB`).
[Scheduled traffic](m18-service.md) eliminated all `174` late vectors
(`0/3,600`), lowered Recall p99 to `41.06 / 59.10 ms` (`< 75 ms`),
lowered Capture p99 to `11.13 / 10.45 ms` (`< 15 ms`), and raised
100-agent capacity to `5,065 acks/s` on overlayfs (`10,574 acks/s` on
`/dev/shm`). [Recall verification](m18-quality.md) gained `+31` passes
(`0` losses) across 48 disclosed histories (`176/176` on disclosed M17),
but scored `157/176` (`+1` vs M17 `156/176`, `0/44` unsupported) on the
four sealed M18 independent histories, missing the `≥ 173/176` gate. See
the [paired quality data](m18-quality.json), [scale runs](m18-scale.md),
[verification](m18-verification.md), and [scoreboard](m18-scoreboard.json).

The [M17 assessment](m17-results.md) covers the
[architecture](m17-architecture.md) and [implementation plan](m17-plan.md).
[Evidence selection](m17-quality.md) gained 15 passes on 44 known
histories. M16 and M17 each passed 158/176 on the four independent
histories. [Scheduled traffic](m17-service.md) used less peak
daemon memory. Long Recall, Capture and [archive maintenance](m17-memory.md)
still miss their targets. See the [paired quality data](m17-quality.json),
[archive and CLI runs](m17-scale.md), [tests and recovery](m17-checks.md),
[scoreboard](m17-scoreboard.json) and [reproduction guide](m17-verification.md).

The [M16 assessment](m16-results.md) covers the
[second review](m16-architecture.md) and its [evaluation plan](m16-plan.md).
It recovered four episode excerpts on known histories. M15 and M16
both passed 148/176 on four new histories. The [selection trace](m16-witness/independent.md)
found every required reference in the top three eligible records on
all 28 misses. Read the [quality comparison](m16-quality.md),
[paired results](m16-quality.json), [service trials](m16-service.md),
[archive and CLI measurements](m16-scale.md), [tests and recovery](m16-checks.md),
[combined scoreboard](m16-scoreboard.json) and [reproduction guide](m16-verification.md).

The [M15 assessment](m15-results.md) covers the
[reader and SQLite changes](m15-architecture.md). On 36 known
histories M15 gained two checks with no losses. The [four new
histories](m15-independent.md) showed no gain. After repairing
four identity strings, both readers passed 129/176. The [public
sample](m15-transfer.md) gained one related passage with a warning.
Fewer vectors arrived late on long [concurrent reads](m15-service.md),
but both long Recall and Capture p99 worsened. See the [scale
results](m15-scale.md), [test and recovery checks](m15-checks.md),
[verification procedure](m15-verification.md) and
[scoreboard](m15-scoreboard.json).

The [M14 assessment](m14-results.md) covers the
previous [reader](m14-architecture.md). It eliminated
five unsupported returns but lost nine supported responses in the
[first independent comparison](m14-independent.md). Read the
[regression results](m14-controls.md), [compatibility fixes](m14-compatibility.md),
[development findings](m14-development.md) and
[verification procedure](m14-verification.md) together. The
[LongMemEval diagnostic](m14-transfer/README.md) locates 21 lost
answers at the single-observation verifier.
The [paired service trials](m14-service.md) also found more reader
timeouts on the long list. The [archive results](m14-scale.md) and
[scoreboard](m14-scoreboard.json) include scale through 100k records.

The [M13 assessment](m13-results.md) covers the earlier reader.
The [regression comparison](m13-controls.md) shows six gains and no
losses on 1,232 previous checks. The [four new histories](m13-independent.md)
improved from 138 to 139 passes out of 176. The [paired service
results](m13-service.md) show little change to median Recall latency.

The [M12 assessment](m12-results.md) and [scoreboard](m12-scoreboard.json)
describe a different set of histories. Both engines passed
161/176 on the [first comparison](m12-independent.md), below the
minimum of 173. The candidate passed 1,044/1,056 on known histories.
Review the [evidence controls](m12-controls.md), [paired service
results](m12-service.md) and [scale checks](m12-scale.md) before deployment.

The [M10/M11 assessment](m10-m11-results.md),
[first independent comparison](m10-m11-independent.md) and
[scoreboard](m10-m11-scoreboard.json) describe a different evaluation.
M10/M11 passed 156/176 on those histories and M8/M9 passed 154/176.
Mixed daemon RSS was within budget at 100k. Median Recall still
exceeded 25 ms.

The [M8/M9 assessment](m8-m9-results.md),
[independent comparison](m8-m9-independent.md) and
[scoreboard](m8-m9-scoreboard.json) cover another evaluation.
On those histories M8/M9 passed 154/176 and M7 passed 149/176.

The [M7 assessment](m7-results.md), [independent evaluation](m7-audit-results.md)
and [scoreboard](m7-scoreboard.json) cover a different set of histories.
Both M6 and M7 passed 144/176 there. M7 passed 528/528 development checks.
The [regression results](m7-regression.md), [live extraction trial](m7-extraction.md)
and [reproduction guide](m7-reproduction.md) give the supporting evidence.

The original [M6 release assessment](final-report.md) and
[scoreboard](scoreboard.json) preserve the earlier 168/176 result on a
different set of questions. That set became part of the M7 development
checks.

The design notes below record the plan based on the audit of `c61defdc937b`. See [M1 measurements](m1-results.md), [M2 evidence and revision](m2-results.md), [M3 hydration](m3-results.md), [M4 retention and removal](m4-results.md), [M5 performance](m5-results.md) and [M6 integration](m6-results.md) for what shipped and the measured limits. The current [specifications](../../README.md), decision ledger and generated IDL still describe the product. These milestone numbers belong to this improvement effort and do not renumber the repository's P1a, P1b or P2 work.

## M10 and M11 in parallel

The [architecture](m10-m11-architecture.md) and
[work order and release checks](m10-m11-verification.md) describe
the evidence and CPU changes. See the [host guide](m10-m11-host.md)
for protocol 1.3, the [regression report](m10-m11-regression.md)
for 880 known checks and the [control report](m10-m11-checks.md)
for transfer, extraction and restart tests. The
[paired measurements](m10-m11-performance.md) and
[scale tests](m10-m11-scale.md) cover latency, resource consumption
and write capacity.

## M8 and M9 in parallel

Read the [evidence and time architecture](m8-m9-architecture.md), the
[work packages](m8-m9-work.md) and the [lead review and evaluation gates](m8-m9-verification.md).
The [host guide](m8-m9-host.md) covers the API contract. The
[regression report](m8-m9-regression.md) and
[paired checks](m8-m9-paired.md) isolate property and time errors.
Both milestones share one integration and release decision. The intended
long-lived host retains policy, identity, binding and commitment state even
when a factual request yields an abstention.

## Work order

```mermaid
flowchart LR
    A[M1 · Measure] --> B[M2 · Evidence and revision]
    B --> C[M3 · Hydrate and remind]
    C --> D[M4 · Retain and erase]
    D --> E[M5 · Profile and optimize]
    E --> F[M6 · Integrate]
    F --> G[Phase 3 · Verify and report]
    G --> H[M7 · Harden and evaluate]
    H --> I[M8 · Bind property evidence]
    H --> J[M9 · Resolve time and changes]
    I --> K[Joint assessment]
    J --> K
    K --> L[M10 · Evaluate evidence and uncertainty]
    K --> M[M11 · Reduce CPU and memory cost]
    L --> N[Independent evaluation and load tests]
    M --> N
```

| Read first | First assignment | Deliverable for the next milestone |
|---|---|---|
| [M1 · Persona evaluation](m1-evaluation.md) | Confirm one-to-one gold joins and reproduce the measured failures. | Frozen fixtures, report schema, control results, missing capabilities and reproduction commands. |
| [M2 · Accuracy](m2-accuracy.md) | Protect complete capture and apply one eligibility policy to all output surfaces. | Approved versioned assertions, read scope, provenance, confidence and abstention contract. |
| [M3 · Hydration](m3-hydration.md) | Freeze section ownership, pinned ETag and mandatory policy semantics. | Typed and rendered brief, invalidation dependencies, time-triggered commitment lifecycle. |
| [M4 · Hygiene](m4-hygiene.md) | Prove stale-worker rejection and historical privacy before compaction. | Reversible consolidation, protected retention, resumable erasure and multi-year scale results. |
| [M5 · Performance](m5-performance.md) | Profile novel local hybrid requests with the previous quality gates enabled. | Selected local defaults, latency and resource envelope, capacity and failure measurements. |
| [M6 · Integration](m6-integration.md) | Exercise a complete turn from a clean client against both protocol versions. | Generated contracts, working examples, migration and rollback guidance, Phase 3 evidence. |

The lead reviews each milestone's results before starting the next. Define wire fields and update codegen in the milestone that introduces them. M6 verifies them together. Privacy and crash safety apply from the first change.

## How to delegate a package

Give a worker this page, one numbered section from its milestone, the referenced source files, a frozen input/output example and the baseline checks below. Assign one writer to each changed file. Tasks can run concurrently once their shared types and ownership are fixed. Integrate the storage contract before its readers, and run time-sensitive measurements with an idle runner.

| Suggested model and effort | Scope | Escalate to the lead |
|---|---|---|
| Luna low | Count results independently, verify links, map fixtures to requirements and review scope. | Missing denominators, skipped tests or a mismatch between promise and evidence. |
| Luna medium | Build isolated tests, deterministic fixtures, CLI examples and reporting after semantics are fixed. | Any need to change expected behavior or the shared schema. |
| Sol medium | Implement a bounded module or backend adapter against a reviewed interface and parity tests. | Auth, migration, privacy, durability, shared ports or a cross-module change. |
| Lead | Own risky decisions, ordering, integration, experimental controls, review and release judgment. | Seek an explicit product decision when semantics or irreversible operations would change. |

A worker returns changed paths, tests and exit status, the smallest reproducer for each failure, the measured delta and any unverified assumption. A measured product defect remains a failure. Never edit a gold expectation to match the observed answer. No remote model calls on the read path. Keep the production runtime Rust-only and preserve `.github/unsafe.allow`.

## Keep, upgrade and simplify

| Keep | Upgrade | Simplify or retire only after parity |
|---|---|---|
| One store per agent, writer lanes, authenticated service, durable receipts and resumable jobs. | One eligibility and provenance decision for all surfaces, including cache hits and old snapshots. | Divergent per-surface filtering and repeated rule evaluation within one snapshot. |
| Lexical search, centered binary candidates, exact rescoring, graph paths and optional local reranking. | Calibrated support, temporal versions, explicit ambiguity and bounded evidence expansion. | Redundant retrieval knobs and unconditional reranking with no measured benefit. |
| Separate admin rules, self-model, notes and watchpoints. | User-specific state, commitment delivery, deterministic packing and guarded projections. | Rebuilding identical stable sections on every unchanged turn. |
| Existing redaction, trust checks, reflection restrictions and tier machinery. | Dependency-aware invalidation, bounded dirty queues and protection for rare critical memory. | Repeated whole-history scans for ordinary updates. Retain the independent deletion sweep. |
| Protocol and IDL as the integration boundary. | Typed lifecycle, capability negotiation and reliable offline states. | Duplicate client-side policy and handwritten schema mirrors. |

## Common verification gate

For every milestone freeze the base commit, modified file list, fixture and model hashes, platform limits, commands, seed, split, sizes, budget, cache state, worker counts and sync policy. Compare both to Phase 0 on unchanged measures and to the preceding milestone on new ones. Version incompatible metric definitions instead of subtracting them.

From the workspace root, point `AGENT_MEMORY_MODEL_DIR` at the pinned local model and choose a new result directory for every run. Use the [verification runbook](verification.md) for the expanded matrix and the [measured M1 results](m1-results.md) for comparison.

```sh
cargo test --locked --workspace --no-fail-fast
cargo run --locked -p agent-memory-codegen -- check
git diff --check
AGENT_MEMORY_GIT_SHA="$(git rev-parse HEAD)" cargo build --locked --release -p agent-memory-bench -p agent-memoryd
bench=target/release/agent-memory-bench
out="$(mktemp -d)"
"$bench" run --suite all --backend sqlite --out "$out/sqlite.json"
"$bench" run --suite all --backend memory --out "$out/memory.json"
"$bench" run --suite all --server --backend sqlite --out "$out/server.json"
"$bench" persona --backend sqlite --server --vectors on --split fit --iterations 2 --out "$out/persona.json"
```

1. Check both exit codes and parsed reports. Reconcile all pass, fail, skipped, unsupported, blocked and errored counts. Identify the first failed prerequisite and all affected checks. Run schema, security, access, privacy, crash and power-loss tests on capable runners. Report missing facilities.
2. Run the existing P1b, calendar, recorded extraction, natural-corpus, lexical, LongMemEval, scale, capacity, end-to-end and fusion checks. Keep vector-off and real-model results separate. Label subset sizes, cached embeddings and proxy transports. Do not mix in-process timing with client or fleet measurements.
3. Run M1 immediate and settled on both stores, plus SQLite reopen. Compare normalized IDs, policy outcomes and coverage by category. Repeat with background sizes 1k, 10k and 100k. Report novel/repeat latency, tokens, RSS, archive growth, failed calls, missed answers and injection. Repetitions measure variability and do not create independent users.
4. Tune only on fit. Select a configuration using confirmation data. Lock it before a held-out evaluation. Include varied natural interactions, independently annotated extraction and downstream answers before claiming general persona accuracy. Quantify uncertainty by resampling personas, not repeated calls. Publish every exception and one anonymized failing example per class.

A milestone report distinguishes a successful measurement from meeting a product target. Zero privacy, future-evidence, unacknowledged-loss and mandatory-rule violations are hard release requirements. The proposed 98% complete evidence target and latency budgets require measured proof. Never average a safety failure into a headline quality score.
