# M18 · Implementation and evaluation plan

[Architecture](m18-architecture.md) · [M17 reference](m17-scoreboard.json) · [M17 results](m17-results.md)

## Freeze the comparison

* **Baseline**: M17 (`59fc8f2`, runtime identical to reviewed `a490083`, verified
  with `git diff --exit-code a490083 59fc8f2 -- apps crates proto Cargo.toml Cargo.lock`).
  Frozen M17 binaries (`agent-memoryd`, `agent-memory-bench`, `agent-memory`,
  `persona_pair`, `evidence_matrix`) are archived on macOS and in Linux Docker
  before any M18 runtime edits.
* **Disclosed histories**: all 12 groups (48 histories, 2,112 checkpoints):
  `fit`, `confirm`, `heldout`, `audit`, `M8/M9`, `M10`, `M12`, `M13`, `M14`,
  `M15 repaired` (SHA-256 `79caede439db4fdcf00abf62a0134823e9537acceda7d6b1fecfddb011704c3`),
  `M16`, and `M17`.
* **Sealed independent histories**: four fresh M18 histories authored by an
  isolated subagent, preflight-verified (`3/3` checks, `0` overlaps across
  all `1,872` prior queries and identifier fields, Recall never executed),
  and pinned at commit `04caba3` (`docs/plans/persona/m18-independent.sha256`,
  `scenes.rs` SHA-256 `b749977724b0633bd253bf34f35c73fb7aa545cdedcf92b8977b8db3d92ca5df`).
  Never read or executed until M18 runtime and comparison binaries are frozen.

## Execution order and file ownership

| Track | Primary files | Negative & fault tests (written alongside) |
| --- | --- | --- |
| Track 1: Bounded erasure memory | `crates/agent-memory-platform/src/{sys.rs,lib.rs}`, `crates/agent-memory-store-sqlite/src/{lib.rs,store.rs,store/vacuum.rs,store/anon_vfs.rs}`, `.github/unsafe.allow`, hook wiring in `server`/`testkit`/`bench` | Open failure, unlink failure, non-zero `nlink`, mid-vacuum `SQLITE_FULL` and real Linux `tmpfs` `ENOSPC`, `query_only`, `temp.keep`, live reader snapshot, zero residual bytes, WAL truncation, crash recovery |
| Track 2A: Encoder latency | `crates/agent-memory-embed/{Cargo.toml,src/granite.rs,src/granite/short.rs,src/granite/attention.rs,src/lib.rs}`, `crates/agent-memory-core/src/read/recall/vector.rs` | Parity vs PyTorch f32 (`min cosine >= 0.999`), query-vs-document parity (`> 0.99999`), token-boundary `1..=35`, scalar fallback parity, untouched document path & cache keys |
| Track 2B/2C: Capture p99 & 100-agent capacity | `crates/agent-memory-core/src/{pipeline/mod.rs,forget_person/job.rs,runtime/side_effects.rs,runtime/lanes.rs,runtime/store_manager.rs,dispatch/idempotency.rs,dispatch/mod.rs,write/remember.rs}`, `crates/agent-memory-store-sqlite/src/{store.rs,write.rs,commit.rs}` | `lanes.rs` rollback & group-commit tests, `write_statements.rs`, `crash_loop_fifty`, durability/powerloss controls, sliced side-effects yield under foreground write |
| Track 3: Recall evidence recovery | `crates/agent-memory-core/src/read/recall/decision/{place.rs,linked.rs,linked/handoff.rs,reports.rs,reports/attributed.rs,reports/quantity.rs,reports/alternatives.rs,plan.rs}`, `crates/agent-memory-core/src/read/recall/chronology{,.rs,/request.rs,/pair.rs,/source.rs,/roles.rs}` | Adversarial negatives per family: missing premise, wrong actor/object/modifier, provenance vs storage verb, hedged/negated/superseded/prospective statements, incompatible scope/date, non-competing facts, budget boundaries |

## Verification protocol

1. **Per-track gates** (before committing each track checkpoint):
   * Track 1: `agent-memory-platform` + `agent-memory-store-sqlite` tests +
     `engineering.rs` on macOS, AND Docker Linux (`rust:slim-bookworm`) test
     run including real `tmpfs` `ENOSPC` and 100k vector `VACUUM` measuring
     `/proc/<pid>/status` `VmHWM <= 512 MiB`.
   * Track 2: `agent-memory-embed` parity tests (`AGENT_MEMORY_REQUIRE_MODEL=1`),
     `recall_branch_timing` (`8, 16, 32` tokens), `lanes.rs`, `write_statements.rs`,
     `crash_loop_fifty`, paired `capacity` (macOS + Linux Docker), and Linux
     Docker `tools/m17/arrivals.py` Trial 2 Capture 199/200 verification.
   * Track 3: all unit + adversarial negative tests, `evidence_matrix` on both
     `memory` and `sqlite` (`>= 1,887/1,920`), `m13-wording.rs` (`108/108`),
     and all 12 disclosed persona groups via `persona_pair` + `tools/m16/compare.py`
     confirming zero regressions and `0` unsupported returns.
2. **Pre-freeze full workspace gates**:
   * `cargo fmt --all -- --check`, `git diff --check`,
     `cargo run --locked --release -p agent-memory-codegen -- check`.
   * Full workspace tests (`AGENT_MEMORY_REQUIRE_MODEL=1`, Granite-R2,
     `rerank-best`, `--locked --release --workspace -- --test-threads=1`).
   * `engineering.rs` (`9/9`), all 6 ignored tests, trace suites (`S7/S10/S11`),
     runtime mode / backend / vector controls.
3. **Freeze and single blind M18 scoring**:
   * Freeze M18 binaries and record SHA-256 digests.
   * Verify `shasum -a 256 -c docs/plans/persona/m18-independent.sha256` (`8/8 OK`).
   * Build substituted M17 and M18 readers in isolated disposable `/tmp`
     exports replacing only `crates/agent-memory-testkit/src/persona/audit/scenes.rs`.
   * Score sealed M18 histories **once** with `persona_pair` + `tools/m16/compare.py`
     and retain the first result unconditionally.
4. **Paired Linux Docker service, scale, memory, and capacity runs**:
   * Alternating M17-vs-M18 scheduled arrival trials (`tools/m17/arrivals.py` +
     `tools/m17/summarize.py`, Short & Long schedules, Trials 1–3, 12,000
     scheduled calls) on the frozen 100k fixture.
   * 1k, 10k, and 100k archive runs with vectors on and off (separate daemon,
     CLI, and archive process `VmHWM` peaks and sampled SQLite file sizes).
   * Paired 1-agent (16 clients) and 100-agent (1 writer each) 10-second
     `capacity` trials (pool 64) + 5-second pool sweep (`4, 16, 32, 64`).
   * Explicitly document host differences (Apple M2 ARM64 / Docker Linux
     ARM64 virtual disk vs reference x86-64 AVX-512 bare NVMe) and unavailable
     external corpora (`CORPORA_DIR`, `LME_DATA`, `EXTRACT_CACHE`).

## Release decision criteria

* **Memory**: 100k vector archive peak RSS `<= 512 MiB` and warm daemon
  `<= 512 MiB`, with verified anonymous scratch and zero residual bytes.
* **Latency**: Short & Long Recall `< 25 ms` p50 / `< 75 ms` p99; Short &
  Long Capture `< 15 ms` p99 (including consecutive Captures at Trial 2
  indices 199 and 200); zero unavailable vectors or durability weakening.
* **Durable capacity**: one agent `>= 2,000 acks/s`, 100 agents
  `>= 10,000 acks/s` (reported transparently alongside host bare `fdatasync`
  probe).
* **Quality**: sealed M18 `>= 173/176` (`>= 98%`) with `0/44` unsupported
  returns, `0` missing rules, `0` forbidden evidence, no regressions across
  the 12 disclosed groups (`2,112` checkpoints), `evidence_matrix >= 1,887/1,920`
  on both stores, and `m13-wording` `108/108`.
* **Delivery**: publish all `m18-*.md`, `m18-scoreboard.json`, and
  `m18-quality.json` reports, update `START_HERE.md` and
  `docs/plans/persona/README.md`, clean up `/tmp/am-*`, and keep all commits
  local on `m18/evidence-latency-memory` (no merge to `main`, no push).
