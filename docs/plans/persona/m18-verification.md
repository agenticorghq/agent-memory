# M18 · Verification, checks, and reproduction

[Results](m18-results.md) · [Quality](m18-quality.md) ·
[Service trials](m18-service.md) · [Memory trace](m18-memory.md) ·
[Scoreboard](m18-scoreboard.json)

## Revisions, host environment, and frozen binaries

* **M18 candidate runtime:** `a4160154daeee4d703bce0f42c7dc0d31c70a1efca7678db75428696a0912018`
  (branch `m18/evidence-latency-memory`).
* **M17 baseline:** `59fc8f29887b7e8c362a7b760f98c2351c8f695156be7603bd441230af8874bd`
  (`main`; verified zero code diff against `a490083` via
  `git diff --exit-code a490083 main -- apps crates proto Cargo.toml Cargo.lock`).
* **Sealed M18 fixture:** pinned at `04caba3`;
  `shasum -a 256 -c docs/plans/persona/m18-independent.sha256` passed `8/8 OK`
  (`scenes.rs` SHA-256 `b749977724b0633bd253bf34f35c73fb7aa545cdedcf92b8977b8db3d92ca5df`).
* **Linux evaluation environment:** Docker `rust:slim-bookworm` /
  `python:3.12-slim` on Apple M2 (`Linux 6.18.58 aarch64 GNU/Linux`,
  `2 vCPUs`, `8 GiB` RAM, virtual overlayfs disk with bare `fdatasync`
  p50 `0.28–0.54 ms`, Rust `1.100.1`, no AVX-512).
* **macOS host environment:** macOS ARM64 Apple M2 (`8 cores`, `24 GiB`
  RAM) used for paired persona quality comparisons (`m18-quality.json`).
* **Frozen executable SHA-256 digests** are recorded in
  [m18-quality.json](m18-quality.json) (both macOS and Linux ARM64
  ordinary and substituted independent binaries; stripped Linux ARM64
  CLI size `1,446,720` bytes, identical SHA-256 `59d704df...` to M17).

## Workspace, trace, and reliability checks

All runtime checks ran on the 2-vCPU Linux ARM64 container with
`AGENT_MEMORY_REQUIRE_MODEL=1`, `AGENT_MEMORY_MODEL_DIR=/models/granite-r2`,
and `AGENT_MEMORY_RERANK_DIR=/models/rerank-best`.

* **Formatting, diff, and codegen:** `cargo fmt --all -- --check`,
  `git diff --check`, and `agent-memory-codegen check` all passed.
* **Engineering ratchets (`engineering.rs`):** **`9/9` passed**
  (`file_size_ratchet <= 800 lines`, `unsafe_only_in_allow_listed_files`
  covering `popcount.rs`, `sys.rs`, and `anon_vfs.rs`,
  `no_regex_and_no_os_conditionals_in_our_code`,
  `light_cli_closure_budget`, `server_closure`, `Cargo.lock` unchanged).
* **Locked Linux release workspace tests:** **`1,186 passed; 0 failed;
  6 ignored`** (`1,183` in base `rust:slim-bookworm` plus the `3` tests
  requiring `python3`/`kill` — `exit_invariants`, `protocol`, `binaries` —
  verified with `python3` + `procps`), plus **`2/2`** `persona_pair`
  example tests.
* **All 6 ignored tests passed separately on Linux:**
  1. `the_light_cli_meets_its_size_and_latency_budgets`: PASS (`1,446,720`
     B stripped, `0.39/0.56/0.85 ms` p50, `2,464 KiB` peak RSS).
  2. `rerank::speed_report`: PASS (`20 pairs: 334.0 ms`).
  3. `report_verification_cost`: PASS (SQLite direct `21 µs`, nominal
     `26 µs`, missing `20 µs`, pair `24 µs` p50).
  4. `recall_branch_timing`: PASS (`8/16/32` tokens, `0.0 ms` reader wait).
  5. `recall_latency_by_query_length`: PASS (`0/6,000` late vectors).
  6. `crash_loop_fifty`: PASS (`50 kill -9 cycles`, `9` agents,
     **`116,607` acknowledged writes**, **`194,003` presence checks**,
     `0` lost, `0` duplicated).

### Trace suites (frozen Linux M18 `agent-memory-bench`)

| Trace suite | Passed | Failed | Skipped | Vectors |
| --- | ---: | ---: | ---: | --- |
| SQLite (`all`) | 7,238 | 0 | 61 | On |
| Memory (`all`) | 7,238 | 0 | 61 | On |
| SQLite through server (`all`) | 7,238 | 0 | 61 | On |
| Extended SQLite `S7` (`P1b`) | 82 | 0 | 0 | On |
| Extended SQLite `S10` (`P1b`) | 54 | 0 | 0 | On |
| Extended SQLite `S11` (`P1b`) | 122 | 0 | 0 | On |
| Extended memory `S10` (`P1b`) | 54 | 0 | 0 | On |
| Extended SQLite `S10` (`P1b`, model unavailable) | 54 | 0 | 0 | Off |

## Open checks and host disclosures

The following checks could not execute on this host and were neither
faked nor substituted:

1. **Bare-metal x86-64 AVX-512 + dedicated NVMe reference runner:**
   Container measurements ran on 2-vCPU ARM64 without AVX-512 and on
   virtual overlayfs (`fdatasync` p50 `0.28–0.54 ms`). Paired deltas
   between M17 and M18 are valid on this host; absolute short/long
   Recall medians and NVMe 100-agent capacity must be confirmed on the
   reference runner.
2. **Block-level power-loss (`blocklevel check`):** exited non-zero
   because `dmsetup` and `/dev/loop-control` are absent in the container.
3. **Network namespace isolation & LazyFS physical power-loss:**
   `unshare -n` and LazyFS mount are unavailable in the container.
4. **External corpora (`CORPORA_DIR`, `LME_DATA`, `EXTRACT_CACHE`,
   `CALENDAR_CACHE`):** not present on this machine, so `s3-real`
   (BEIR NQ / codes), 10k corpus `scale`, `LongMemEval-S`, saved
   extraction replay, and standalone `event-dates` remain open checks.
