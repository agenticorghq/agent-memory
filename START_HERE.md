# Start here · [agenticorghq/agent-memory](https://github.com/agenticorghq/agent-memory)

Resume from branch `m18/evidence-latency-memory` (branched from
[`main`](https://github.com/agenticorghq/agent-memory/tree/main) at `59fc8f2`,
which is runtime-identical to M17 `a490083`). [PR #31](https://github.com/agenticorghq/agent-memory/pull/31)
contains the M1–M17 history.

**M18 is complete on `m18/evidence-latency-memory` (not merged to `main`,
not pushed). Release remains on hold.** [M19](#proposed-m19-work) is a
proposal. Work is paused here until the user asks to start it.

The M18 measurements used frozen runtime commit `a416015`, paired against
M17 baseline `59fc8f2`. The [M18 release assessment](docs/plans/persona/m18-results.md)
and [M18 scoreboard](docs/plans/persona/m18-scoreboard.json) record the full
paired evidence and hardware disclosures.

## Resume a session

1. On a new machine, clone `https://github.com/agenticorghq/agent-memory.git`
   and check out the active branch (`m18/evidence-latency-memory` or `main`).
   In an existing checkout, check where you are and what has changed.
   Preserve existing work. If the branch or runtime has moved, inspect
   the newer commits before using the numbers below.

   ```sh
   git status --short --branch
   git log -5 --oneline
   git log -1 --oneline -- apps crates proto migrations Cargo.toml Cargo.lock
   git diff --stat a416015 -- apps crates proto migrations Cargo.toml Cargo.lock
   ```

2. Read the [M18 assessment](docs/plans/persona/m18-results.md) and the
   [baseline](#m18-baseline-and-remaining-gaps). The [milestone index](docs/plans/persona/README.md)
   holds the M1–M18 history. The [decision ledger](docs/REVIEW.md#current-decisions)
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

## M18 baseline and remaining gaps

The [paired service trials](docs/plans/persona/m18-service.md) ran
12,000 scheduled operations across frozen M17 (`59fc8f2`) and M18 (`a416015`)
on the same isolated 2-vCPU ARM64 Linux 6.18.58 container (`8 GiB` RAM,
virtual overlayfs, no AVX-512). Recall times are median / p99. The
[archive runs](docs/plans/persona/m18-scale.md) include compaction cleanup
and the benchmark process. Keep these workloads separate.

| Measure (paired 2-vCPU Linux ARM64) | M17 | M18 | Goal |
| --- | ---: | ---: | ---: |
| Short Recall, ms | 38.59 / 106.78 | 27.49 / 41.06 | <25 / <75 |
| Long Recall, ms | 48.90 / 106.99 | 34.10 / 59.10 | <25 / <75 |
| Late vectors (short / long, of 1,800 each) | 52 / 122 | 0 / 0 | 0 |
| Capture p99, short / long schedule, ms | 21.56 / 17.33 | 11.13 / 10.45 | <15 each |
| Warm daemon peak at 100k, MiB | 363.9 | 334.0 | ≤512 |
| Full vector archive peak at 100k, MiB | 736.9 | 297.5 | ≤512 |
| Durable writes/s, 1 / 100 agents (overlayfs) | 5,053 / 4,175 | 5,141 / 5,065 | 2,000 / 10,000 |
| Durable writes/s, 100 agents (`/dev/shm` ceiling) | 7,241 | 10,574 | 10,000 |
| Disclosed histories (12 groups, 48 histories) | 1,954/2,112 | 1,985/2,112 | Track gains and losses |
| Sealed M18 independent histories (4 new histories) | 156/176 | 157/176 | ≥173/176 |
| Unsupported returns on those new histories | 0/44 | 0/44 | 0 |

**Track 1 passed; Track 2 delivered major wins; Track 3 missed the independent
quality gate.**

* **Track 1 (Secure-deletion memory — PASS):** [Anonymous unlinked SQLite VFS](crates/agent-memory-store-sqlite/src/store/anon_vfs.rs)
  and dedicated maintenance `VACUUM` in [compaction](crates/agent-memory-store-sqlite/src/store/vacuum.rs)
  cut 100k vector archive peak RSS from `736.9` to `297.5 MiB` (`-59.6%`,
  `214.5 MiB` under the `512 MiB` budget) and 100k lexical archive peak RSS
  from `346.1` to `177.0 MiB`, with zero residual scratch files and fail-closed
  `ENOSPC`/non-zero `nlink` guards. See [M18 memory trace](docs/plans/persona/m18-memory.md).
* **Track 2 (Latency & durable capacity — MAJOR WIN):** Single-arena
  BF16-pair SIMD encoder projections, L1-tiled `fused_glu`, `embed_first = true`,
  lock-free `CommitPool`, inline foreground `Lanes`, `StoreManager` `RwLock` +
  atomic hot paths, and cached `WriterSlot::sync_full` eliminated all `174` late
  vectors (`0/3,600`), cut Recall p99 to `41.06 / 59.10 ms` (`0/3,600` calls
  `> 75 ms`), brought Capture p99 under `15 ms` (`11.13 / 10.45 ms`), and raised
  100-agent throughput to `5,065 acks/s` on virtual overlayfs (`10,574 acks/s`
  on `/dev/shm`). Bare-metal x86-64 AVX-512 NVMe confirmation of `< 25 ms`
  Recall medians and `10,000 acks/s` NVMe capacity remains open.
* **Track 3 (Recall quality — BLOCKS RELEASE):** M18 gained `+31` passes (`0`
  losses) across all 48 disclosed histories (`176/176` on disclosed M17,
  `1,887/1,920` on both `evidence_matrix` backends, `108/108` on `m13-wording`),
  but scored `157/176` (`+1` vs M17 `156/176`, `0/44` unsupported, `0` forbidden,
  `0` missing rules, `69.8%` abstention precision) on the four sealed M18
  independent histories (retained unconditionally on first run). All `19` misses
  were abstentions (`14` answerable, `4` conflicts, `1` ambiguity) caused by
  open-vocabulary phrasing outside closed lexical tables, confirming an empirical
  `~89%` ceiling for closed-word-list verification across M14–M18. See
  [M18 quality analysis](docs/plans/persona/m18-quality.md) and
  [paired quality counts](docs/plans/persona/m18-quality.json).

**Reliability evidence and open host checks.** The [M18 verification report](docs/plans/persona/m18-verification.md)
records **1,186 passing Linux workspace tests with zero failures**, all six
ignored tests passing separately, `persona_pair` (`2/2`), `engineering.rs`
(`9/9`), `agent-memory-codegen check`, all eight trace suites (`7,238/0/61` ×3
standard plus `S7 82`, `S10 54` ×3, `S11 122`), and 50 forced `kill -9` cycles
(`116,607` acknowledged writes across 9 agents, `0` lost, `0` duplicated).
Bare-metal x86-64 AVX-512 NVMe runs, external corpora (`CORPORA_DIR`,
`LME_DATA`, `EXTRACT_CACHE`, `CALENDAR_CACHE`), `dmsetup`/loop block faults,
`unshare -n` namespace isolation, and LazyFS power-loss verification were
unavailable on this host and remain open checks.

## Proposed M19 work

Start with `docs/plans/persona/m19-architecture.md` and
`docs/plans/persona/m19-plan.md`. Use the [M18 architecture](docs/plans/persona/m18-architecture.md)
and [evaluation plan](docs/plans/persona/m18-plan.md) as templates.

1. **Replace closed-world lexical tables in Recall verification (Primary
   release blocker).** Inspect all 19 [now disclosed M18 independent misses](docs/plans/persona/m18-independent/scenes.rs)
   catalogued in [M18 quality](docs/plans/persona/m18-quality.md). Because
   expanding static word tables (`location_verb`, `document`, `measured_unit`,
   `opposite`, action synonyms) saturates near `~89%` on unseen histories while
   memorizing disclosed groups, M19 should introduce a structured clause /
   constituent normalizer paired with bounded local semantic/NLI entailment and
   contradiction verification over the already-scoped candidate pool, preserving
   `0/44` unsupported returns, provenance, conflict reporting, and `< 75 ms` p99.
2. **Confirm Track 2 targets and open checks on the reference x86-64 NVMe
   runner.** Re-run paired `arrivals.py`, `capacity`, external corpora
   (`CORPORA_DIR`, `LME_DATA`, `EXTRACT_CACHE`, `CALENDAR_CACHE`), and
   privileged fault suites (`dmsetup`/loop, `unshare -n`, LazyFS) on bare-metal
   x86-64 AVX-512 NVMe hardware to confirm `< 25 ms` Recall p50 and
   `≥ 10,000 acks/s` durable 100-agent throughput.
3. **Fix pre-existing `fleet` bench panic and seal M19 histories.** Fix the
   zero-divisor panic in [latency_store.rs](crates/agent-memory-testkit/src/latency_store.rs#L33)
   observed during `fleet --memories 1000`, move M18's four independent histories
   into the regression suite, and seal four fresh open-vocabulary M19 independent
   histories before touching Recall code.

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
  seed, budgets, hardware, cache state and sync policy. M18's four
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

Use the [M18 build and replay procedure](docs/plans/persona/m18-verification.md)
and [full verification runbook](docs/plans/persona/verification.md).
The M18 paired Linux suite ran inside an isolated 2-vCPU ARM64 Linux 6.18.58
container (`8 GiB` RAM, virtual overlayfs, Rust `1.100.1`, Granite 384,
Python 3.12, no AVX-512). Bare-metal reference measurements should use x86-64
with AVX-512 and NVMe storage. A fresh checkout needs its own toolchain,
model, corpora and replay inputs.

From a clean M18 checkout (`a416015`), point `AGENT_MEMORY_MODEL_DIR` at the
[pinned local model](crates/agent-memory-embed/src/manifest.rs).
These commands check the sealed manifest and run the core verification steps.

```sh
sha256sum --check docs/plans/persona/m18-independent.sha256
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
