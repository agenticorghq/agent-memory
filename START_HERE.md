# Start here · [agenticorghq/agent-memory](https://github.com/agenticorghq/agent-memory)

Resume from [`main`](https://github.com/agenticorghq/agent-memory/tree/main).
[PR #31](https://github.com/agenticorghq/agent-memory/pull/31) contains
the M1–M17 work and its history.

**M17 is complete. Release is on hold.** [M18](#proposed-m18-work)
is a proposal. Work is paused here until the user asks to start it.

The M17 measurements used runtime commit `a490083`. Commit `6dd12c5`
published the [release assessment](docs/plans/persona/m17-results.md)
and [scoreboard](docs/plans/persona/m17-scoreboard.json). Both
revisions contain the same runtime and benchmark sources.

## Resume a session

1. On a new machine, clone `https://github.com/agenticorghq/agent-memory.git`
   and open `agent-memory/START_HERE.md` on `main`. In an existing
   checkout, check where you are and what has changed.
   Preserve existing work. If the branch or runtime has moved, inspect
   the newer commits before using the numbers below.

   ```sh
   git status --short --branch
   git log -5 --oneline
   git log -1 --oneline -- apps crates proto migrations Cargo.toml Cargo.lock
   git diff --stat a490083 -- apps crates proto migrations Cargo.toml Cargo.lock
   ```

2. Read the [M17 assessment](docs/plans/persona/m17-results.md) and the
   [baseline](#m17-baseline-and-remaining-gaps). The [milestone index](docs/plans/persona/README.md)
   holds the M1–M17 history. The [decision ledger](docs/REVIEW.md#current-decisions)
   and [specifications](docs/README.md) describe the product contract.
3. If continuing milestone work, check for a newer plan or result first.
   For measurements, [reproduce the baseline](#reproduce-the-baseline).
   For host integration, start with the [two-turn CLI and Rust example](docs/persona-quickstart.md)
   and [host guide](docs/plans/persona/m10-m11-host.md).

## What this subsystem must do

Give a long-running agent continuity across sessions, restarts and
changes of mind. Instances of the same named agent share state. Keep
other agents isolated. Preserve identity, mandatory rules, user and
relationship state, episode provenance, learned facts, procedures
and future commitments. Distinguish when a fact was true from when
the agent learned it. A correction must change the current answer
while preserving authorized history. Erasure must remove access across
all surfaces, including old snapshots and background work.

| Follow a turn | Start in the implementation |
| --- | --- |
| Authenticate, authorize and dispatch | [Server gateway](crates/agent-memory-server/src/gateway.rs), [core dispatch](crates/agent-memory-core/src/dispatch/mod.rs) |
| Hydrate rules, identity, state and reminders | [Context](crates/agent-memory-core/src/read/context.rs), [brief](crates/agent-memory-core/src/read/brief), [reminders](crates/agent-memory-core/src/read/reminders.rs) |
| Find, verify and pack cited evidence within budget | [Recall](crates/agent-memory-core/src/read/recall/mod.rs), [decision](crates/agent-memory-core/src/read/recall/decision.rs), [chronology](crates/agent-memory-core/src/read/recall/chronology.rs), [packing](crates/agent-memory-core/src/read/recall/pack.rs) |
| Capture episodes, remember facts and apply revisions | [Capture](crates/agent-memory-core/src/write/capture.rs), [Remember](crates/agent-memory-core/src/write/remember.rs), [revision](crates/agent-memory-core/src/write/revise.rs) |
| Extract, consolidate and maintain the store | [Pipeline](crates/agent-memory-server/src/pipeline.rs), [ingestion](crates/agent-memory-core/src/ingest), [extraction](crates/agent-memory-extract), [maintenance](crates/agent-memory-core/src/write/maintain.rs) |
| Check behavior through the public contract | [Protocol](proto), [CLI and SDK](crates/agent-memory-cli), [benchmark](apps/agent-memory-bench), [persona fixtures and scoring](crates/agent-memory-testkit/src/persona) |

## M17 baseline and remaining gaps

The [paired service trials](docs/plans/persona/m17-service.md) used
12,000 scheduled operations across two builds on a two-CPU Linux worker.
Recall times are median / p99. The [archive runs](docs/plans/persona/m17-scale.md)
include cleanup and the benchmark process. Keep these workloads separate.

| Measure | M16 | M17 | Goal |
| --- | ---: | ---: | ---: |
| Short Recall, ms | 25.72 / 65.65 | 25.32 / 60.91 | <25 / <75 |
| Long Recall, ms | 38.69 / 88.38 | 36.03 / 88.43 | <25 / <75 |
| Capture p99, short / long schedule, ms | 15.94 / 12.59 | 31.50 / 25.32 | <15 each |
| Warm daemon peak at 100k, MiB | 481.1 | 374.4 | ≤512 |
| Full vector archive peak at 100k, MiB | 795.0 | 731.3 | ≤512 |
| Durable writes/s, one / 100 agents | 3,971 / 2,225 | 3,089 / 2,555 | 2,000 / 10,000 |
| Known histories | 1,781/1,936 | 1,796/1,936 | Track gains and losses |
| Same four new histories | 158/176 | 158/176 | ≥173/176 |
| Unsupported returns on those new histories | 0/44 | 0/44 | 0 |

**The quality gain is concentrated.** Twelve of the 15 gains came
from two residence histories. On the new histories both readers
answered 58/72 supported requests. All 18 misses were abstentions,
including 14 answerable questions, three disagreements and one
ambiguity. The separate public sample still returned memories on
two of five unsupported queries. Earlier independent scores used
different histories. The goal is at least 98% on fresh histories
with zero unsupported returns, missing rules or forbidden evidence.

On the [same 44 known histories](docs/plans/persona/m17-quality.md#what-changed-since-m13),
M17 passed two more checks than M13. It returned evidence on 56 fewer
unsupported requests and gave 55 fewer supported answers. Track
[both measures by category](docs/plans/persona/m17-quality.json)
when deciding whether a retrieval change helped.

**Reliability evidence has limits.** The [test report](docs/plans/persona/m17-checks.md)
records 1,181 passing workspace tests. All six ignored tests passed
separately. Each trace mode passed 7,238 checks and skipped 61.
Fifty forced restarts preserved 117,624 acknowledged writes across
nine agents without duplicates. Network isolation, block faults and
power loss remain unverified. All 20 extraction replay inputs lacked
recorded responses. Repeat those checks on a suitable runner.

## Proposed M18 work

Start with `docs/plans/persona/m18-architecture.md` and
`docs/plans/persona/m18-plan.md`. Use the [M17 architecture](docs/plans/persona/m17-architecture.md)
and [evaluation plan](docs/plans/persona/m17-plan.md) as examples.
Specify interfaces, failure behavior, negative tests, ownership,
budgets, rollback and how to disprove each proposed improvement.

1. **Bound memory during secure deletion.** Start with the
   [memory trace and rejected experiments](docs/plans/persona/m17-memory.md),
   [SQLite compaction](crates/agent-memory-store-sqlite/src/store/vacuum.rs)
   and [store manager](crates/agent-memory-core/src/runtime/store_manager.rs).
   Reducing hot mappings from 64 to 16 MiB per connection helped the
   daemon. Anonymous memory still grew by 400 MiB during the final
   archive spike, consistent with a full in-memory vacuum. File-backed
   scratch could leave a named copy on failure. Incremental vacuum
   left deleted bytes. Prototype bounded scratch that guarantees
   anonymity before writing. Test open, unlink and disk-full failures,
   reader snapshots, WAL truncation, residual bytes and crash recovery.
2. **Reduce latency and improve durable capacity.** Replay consecutive
   Captures at indices 199 and 200 of trial 2. Separate server queueing,
   [writer acquisition](crates/agent-memory-core/src/runtime/lanes.rs),
   [commit](crates/agent-memory-store-sqlite/src/commit.rs), sync and
   reply times. Trace concurrent [query work](crates/agent-memory-core/src/runtime/query_pool.rs)
   and [encoder projections](crates/agent-memory-embed/src/granite/short.rs).
   Test one and 100 agents. Preserve durable acknowledgement, full
   vector work, fallback paths, token budgets and existing deadlines.
3. **Recover supported answers.** Follow the 18 [now disclosed cases](docs/plans/persona/m17-independent/scenes.rs)
   through eligibility, ranking, verification and final packing.
   Identify which premise was missing or rejected. Pair each proposed
   fix with a near match missing that premise. Preserve uncertainty,
   provenance, conflicting accounts and abstention when support is absent.
   The [M16 trace](docs/plans/persona/m16-witness/independent.md) is a
   diagnostic example from a different evaluation.

## How to run a milestone

* **Plan first.** The lead owns the architecture, detailed work order,
  shared interfaces, integration, personal review and release decision.
  Once the plan is reviewed, use cost-effective agents in parallel for
  independent work when authorized. Assign one writer per file. Keep
  fresh evaluation fixtures separate from implementation. See the
  [delegation guide](docs/plans/persona/README.md#how-to-delegate-a-package).
* **Protect the contract.** Keep production Rust-only and reads local.
  Respect the [unsafe allowlist](.github/unsafe.allow), [engineering rules](docs/agent-memory-implementation-plan.md)
  and 800-line target for Rust files. Keep generated protocol files
  synchronized. Preserve authorization, trust, redaction, idempotency,
  historical visibility, mandatory rules and deletion guarantees.
* **Freeze the comparison.** Record revisions, model and fixture hashes,
  seed, budgets, hardware, cache state and sync policy. M17's four
  histories are now regression data. Reserve new independent histories,
  preflight setup without scoring Recall, freeze both readers, retain
  the first evaluation and inspect every changed delivery. Never tune
  against hidden cases, encode benchmark-specific rules or move the gates.
* **Publish evidence.** Keep focused commits and push reviewed checkpoints
  to the working branch. Verify the remote head. Record failures, skips,
  unavailable inputs and before/after results. Update this page and the
  [milestone index](docs/plans/persona/README.md) with the tested revision,
  release decision and next action. Keep credentials, live stores, model
  files and private benchmark artifacts out of Git.

## Reproduce the baseline

Use the [M17 build and replay procedure](docs/plans/persona/m17-verification.md)
and [full verification runbook](docs/plans/persona/verification.md).
The M17 worker used Rust 1.100.1, x86-64 with AVX-512, Granite 384
and Python 3.12 for offline tooling. On the retained Cloud worker,
`../work/env` and `../work/m14/cargo-env` may still describe toolchain
and cache paths. Inspect them before reuse. A fresh checkout needs
its own toolchain, model, corpora and replay inputs.

From a clean M17 checkout, point `AGENT_MEMORY_MODEL_DIR` at the
[pinned local model](crates/agent-memory-embed/src/manifest.rs).
These commands check the fixture and run the core verification steps.

```sh
sha256sum --check docs/plans/persona/m17-independent.sha256
cargo fmt --all -- --check
cargo run --locked --release -p agent-memory-codegen -- check
AGENT_MEMORY_REQUIRE_MODEL=1 cargo test --locked --release --workspace \
  --no-fail-fast -- --test-threads=1
git diff --check
```

Run the separate ignored tests, trace suites, real-corpus controls,
matrix, archive sizes and paired service trials in the runbooks.
Use [the comparison tool](tools/m16/compare.py) on matched histories
and [the arrival runner](tools/m17/arrivals.py) with [its summarizer](tools/m17/summarize.py)
for latency and memory. Use disposable stores and distinct build
outputs for substituted fixtures. Run timed workloads one at a time.
Report missing inputs or host capabilities explicitly.
