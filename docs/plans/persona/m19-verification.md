# M19 · Verification, checks, and reproduction

[Results](m19-results.md) · [Quality](m19-quality.md) ·
[Service trials](m19-service.md) · [Scoreboard](m19-scoreboard.json)

## Revisions, host environment, and frozen binaries

* **M19 candidate runtime:** `a97b16eacc8b59ab92624254746df7abfbbc1c8e3be88497fbdd1e0b6d11cbcc`
  (branch `m19/semantic-recall-verification`).
* **M18 baseline:** `a4160154daeee4d703bce0f42c7dc0d31c70a1efca7678db75428696a0912018`
  (verified zero code diff against branch base `5bb15a1` via
  `git diff --exit-code a416015 5bb15a1 -- apps crates proto Cargo.toml Cargo.lock`).
* **Sealed M19 fixture:** pinned at `c54a1a0`;
  `shasum -a 256 -c docs/plans/persona/m19-independent.sha256` passed `8/8 OK`
  before build, before scoring, and after scoring
  (`scenes.rs` SHA-256 `eacc0ca0773c644888af01ac6e72458452a17dcb57d86d24238f024e42173885`).
* **Linux evaluation environment:** Docker `rust:slim-bookworm` on Apple M2
  (`Linux 6.18.58 aarch64 GNU/Linux`, `2 vCPUs`, `8 GiB` RAM, virtual
  overlayfs disk, Rust `1.100.1`, no AVX-512).
* **macOS host environment:** macOS ARM64 Apple M2 (`8 cores`, `24 GiB`
  RAM) used for paired persona quality comparisons (`m19-quality.json`).
* **Frozen executable SHA-256 digests** are recorded in
  [m19-quality.json](m19-quality.json) (both macOS and Linux ARM64 ordinary
  and substituted independent binaries). The stripped Linux ARM64 light CLI
  is `1,446,720` bytes with SHA-256
  `59d704df6f8dc700fce4eb45b59b78702a2a8a24092bfb7a61b1e11756615ab3`
  (byte-for-byte identical to M17 and M18; macOS CLI `4a6bf586...` is also
  byte-for-byte identical to M18).

## Workspace, trace, and reliability checks

All Linux runtime checks ran on the 2-vCPU Linux ARM64 container with
`AGENT_MEMORY_REQUIRE_MODEL=1`, `AGENT_MEMORY_MODEL_DIR=/models/granite-r2`,
and `AGENT_MEMORY_RERANK_DIR=/models/rerank-best`.

* **Formatting, diff, and codegen:** `cargo fmt --all -- --check`,
  `git diff --check`, and `agent-memory-codegen check` all passed.
* **Engineering ratchets (`engineering.rs`):** **`9/9` passed**
  (`file_size_ratchet <= 800 lines` across every non-generated `.rs` file,
  `unsafe_only_in_allow_listed_files`, `no_regex_and_no_os_conditionals_in_our_code`,
  `light_cli_closure_budget <= 25`, `server_closure` zero `candle-core`/`tokio`,
  `Cargo.lock` unchanged).
* **Locked Linux release workspace tests:** **`1,194 passed; 0 failed;
  6 ignored`** (with `python3` + `procps` installed so `exit_invariants`,
  `protocol`, and `binaries` all execute), plus **`2/2`** `persona_pair`
  example tests.
* **All 6 ignored tests passed separately on Linux:**
  1. `the_light_cli_meets_its_size_and_latency_budgets`: PASS (`1,446,720`
     B stripped, `0.21/0.35/0.63 ms` p50).
  2. `rerank::speed_report`: PASS (`2.57 s` total test wall time).
  3. `report_verification_cost`: PASS (SQLite direct `20 µs`, nominal
     `25 µs`, missing `20 µs`, pair `127 µs` p50).
  4. `recall_branch_timing`: PASS (`32/128/512` tokens, `0.0%` late,
     `0.0 ms` reader wait).
  5. `recall_latency_by_query_length`: PASS (`0/6,000` late vectors across
     `<=8..512` tokens, worst p95 `22.0 ms`).
  6. `crash_loop_fifty`: PASS (`50 kill -9 cycles`, `9` agents,
     **`105,125` acknowledged writes**, **`187,043` presence checks**,
     `0` lost, `0` duplicated).

### Trace suites (frozen Linux M19 `agent-memory-bench`)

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
   virtual overlayfs. Paired deltas between M18 and M19 are valid on this
   host; bare-metal x86-64 AVX-512 long Recall medians (`< 25 ms`) and
   dedicated NVMe 100-agent capacity (`10,000 acks/s`) remain open checks.
2. **Block-level power-loss (`blocklevel check`):** `dmsetup` and
   `/dev/loop-control` are absent in the container.
3. **Network namespace isolation & LazyFS physical power-loss:**
   `unshare -n` and LazyFS mount are unavailable in the container.
4. **External corpora (`CORPORA_DIR`, `LME_DATA`, `EXTRACT_CACHE`,
   `CALENDAR_CACHE`):** not present on this machine, so `s3-real`
   (BEIR NQ / codes), 10k corpus `scale`, `LongMemEval-S`, saved
   extraction replay, and standalone `event-dates` remain open checks.
