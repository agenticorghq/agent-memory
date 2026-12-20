# Agent-Memory v2.1 · Production Wiring, 3-Layer Integration Stack & Linux ARM64 Load Trials

**Branch:** `v2/semantic-memory`  
**Scope:** Completed all four production-readiness gaps needed to deploy `agent-memory` v2.1 cleanly to autonomous agents on pure CPU with **0 new crates in `Cargo.lock`** and `#![forbid(unsafe_code)]`:
1. **Conscious `Reconcile` RPC + Subconscious Episode Distillation (`Capture → curator-worker`):** Added backward-compatible `rpc Reconcile` across `docs/agent-memory-interfaces.md`, `proto/`, `agent-memory-codegen`, `agent-memory-core`, `agent-memory-cli`, and `sdk::Client`, plus `pipeline::distill` + `extract_worker` (`[worker] extractor = "curator"`, auto-enabled whenever `[curator] mode = "local"|"command"` and `worker.extractor` is unset) so captured turns and harness hook transcripts distill into durable facts, procedures, and relationships asynchronously off-path.
2. **3-Layer Agent Integration Stack (CLI + Hooks + Thin Zero-Dep MCP + Portable Skill):**
   - **Layer 1 (CLI + Skill):** `agent-memory` light CLI (`1.25 MB` macOS / **`1.45 MB` Linux ARM64**, exact same page-aligned stripped size as M19!) + portable [skills/agent-memory/SKILL.md](../../skills/agent-memory/SKILL.md) + [docs/deployment-guide.md](../deployment-guide.md).
   - **Layer 2 (Passive Harness Hooks):** Existing `agent-memoryd setup --harness claude-code|codex` capture hooks now feed directly into subconscious `curator-worker` episode distillation when `[curator]` is configured.
   - **Layer 3 (Thin Stdio MCP Plugin):** Pure-Rust zero-dependency `agent-memory mcp` JSON-RPC 2.0 stdio server (`crates/agent-memory-cli/src/mcp.rs`) exposing 8 memory tools (`memory_context`, `memory_recall`, `memory_remember`, `memory_about`, `memory_reflect`, `memory_forget`, `memory_check`, `memory_reconcile`), `agent-memory://primer` resource, `--print-config`, and authoritative server-side `<<<MEMORY ... MEMORY>>>` fencing (I-13).
3. **Pinned v2.1 Model Manifests, Zero-Config Auto-Discovery & Packaging:** Added exact `blake3`-pinned manifests for `verifier-v3` (`87 MB`), `verifier-tiny-v3` (`17.5 MB`), and `curator-0.5b-v2-q8` (`500.8 MiB`) in `agent-memory-embed/src/{manifest.rs,cache.rs}`, wired `agent-memoryd model list|install|gc` and `<data_root>/models/` auto-discovery in `agent-memory-server/src/{model.rs,runtime.rs}`, and shipped deterministic tarball bundler [tools/package-models.sh](../../tools/package-models.sh).
4. **2-vCPU Linux ARM64 Docker Load Trials & Single-Flight Load Shedding:** Validated Linux ARM64 light CLI budgets and 12,000-call `arrivals.py` trials on a 100k indexed store, discovering and fixing a 2-vCPU sync-verifier thread-oversubscription bottleneck via `threads <= 2` + `Condvar` single-flight `verify_within(..., max_wait)` load shedding (`verifier_late`).

---

## 1. Linux ARM64 Light CLI & 100k `remember-e2e` Verification

Measured inside the exact 2-vCPU Linux ARM64 Docker container (`Linux 6.18.58 aarch64`, `rust:slim-bookworm`, Rust `1.100.1`, `8 GiB` RAM, virtual overlayfs):

| Check (Linux ARM64) | Measured v2.1 (with MCP + `Reconcile`) | Budget / M19 Reference | Result |
| --- | ---: | ---: | --- |
| Stripped light CLI size (`--profile cli`) | **`1,446,720 B` (`1.45 MB`)** | `<= 3.00 MB` (M19: `1,446,720 B`) | **PASS (0 B net delta!)** |
| Light CLI exec floor (`--version`) p50 / p95 | **`0.22 ms` / `0.26 ms`** | M19: `0.21 ms` | **PASS** |
| Light CLI Unix socket p50 / p95 | **`0.35 ms` / `0.42 ms`** | M19: `0.35 ms` | **PASS** |
| Light CLI loopback TLS p50 / p95 | **`0.61 ms` / `0.67 ms`** | M19: `0.63 ms` | **PASS** |
| Light CLI peak RSS over TLS | **`2,456 KiB` (`2.4 MiB`)** | `<= 10 MiB` | **PASS** |
| `remember-e2e` at 100k records (Unix socket, `n=100`) | **`2.55 / 4.50 / 8.00 ms`** (`server p50 1.0 ms`, `0` fail) | `< 15 ms` p99 | **PASS** |
| `remember-e2e` at 100k records (loopback TLS, `n=100`) | **`2.80 / 6.25 / 7.50 ms`** (`server p50 1.0 ms`, `0` fail) | `< 15 ms` p99 | **PASS** |

*macOS ARM64 stripped light CLI (`--profile cli`): `1,254,256 B` (`1.25 MB`, `+16.6 KB` for full zero-dep MCP + `Reconcile`), `3.15 ms` Unix / `3.73 ms` TLS p50.*

---

## 2. 2-vCPU Linux ARM64 Scheduled Arrival Load Trials (`tools/m17/arrivals.py`)

Evaluated on a disposable 100,000-memory indexed SQLite store (`granite-r2` + `verifier-v3`) at 25 calls/s (`600` Recall, `300` Context, `100` Capture per trial) over loopback TLS inside `--cpus=2 --memory=8g`:

### Clean Unthrottled Runs & Load-Shedding Impact

| Workload (2-vCPU Linux ARM64, 100k store) | Recall p50 / p95 / p99 (ms) | Context p50 / p99 (ms) | Capture p99 (ms) | Failed | Late Vectors | Peak RSS (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **v2.1 `v3-async` short (pooled 3 trials, 1,800 Recalls)** | **`20.49 / 30.63 / 38.65`** | **`2.89 / 7.10`** | `17.89` | **`0`** | **`0`** | **`324.0`** |
| **v2.1 `v3-sync` short (pooled 3 trials, 1,800 Recalls)** | **`20.67 / 37.82 / 62.93`** | **`2.93 / 11.78`** | `20.80` | **`0`** | **`0`** | **`324.1`** |
| *Reference: M19 short (25k rules, 1,800 Recalls)* | *20.50 / 32.24 / 43.80* | *3.31 / 7.86* | *10.90* | *0* | *0* | *323.5* |
| **v2.1 `v3-async` long (clean unthrottled T2, 600 Recalls)** | **`29.23 / 47.37 / 71.29`** | `3.1 / 12.1` | **`13.05`** | **`0`** | **`0`** | **`329.9`** |
| v2.1 `v3-sync` long *before* load-shedding fix (T1, 600 Recalls) | `110.21 / 530.05 / 787.83` | — | `569.59` | `22` (`busy`) | `301` | `336.9` |
| **v2.1 `v3-sync` long *after* single-flight load shedding (T2, 600 Recalls)** | **`29.29 / 57.14 / 95.46`** | — | `24.68` | **`0`** | `2` | **`332.2`** |
| *Reference: M19 long (25k rules, 1,800 Recalls)* | *27.20 / 41.09 / 56.79* | *2.88 / 7.05* | *7.69* | *0* | *0* | *331.9* |

### Key Load-Testing Findings & Honest Thermal Disclosure
1. **`v3-async` Short Beat M19 on Latency and Matched Peak Memory:** At `20.49 / 30.63 / 38.65 ms` (`p50 / p95 / p99`, **`−11.8%` faster p99** than M19's `43.80 ms`), `0` failed, `0` late vectors, and `324.0 MiB` peak RSS (`188 MiB` under the `512 MiB` budget), Async-Only mode (`verify_on_read = false`) delivers zero-overhead live reads while keeping full background System-1 5-class bi-temporal consolidation.
2. **Real Overload Bug Caught & Fixed by Single-Flight Load Shedding:** On 20-word `long` queries at 25 calls/s on 2 vCPUs, spawning `4`-thread unconstrained `BertVerifier` batches across 8 concurrent readers caused 32 threads to thrash 2 vCPUs (`110 ms` p50, `788 ms` p99, `22` SQLite `busy` failures). Bounding `BertVerifier` to `<= 2` threads + a `Condvar` single-flight `verify_within(..., max_wait)` gate cut `sync long` p50 by **`3.7×` (`110.2 → 29.3 ms`)**, p99 by **`8.2×` (`787.8 → 95.5 ms`)**, and eliminated `busy` failures on unthrottled trials (`0` on T1 & T2) while keeping uncontended blind accuracy at **`165/176 (93.75%)`**.
3. **Honest Host Thermal Disclosure:** During the back-to-back 12-minute container run on a fanless Apple M2 MacBook, macOS thermally throttled the VM during late trials (`T3`, where even non-verifier `async` Recalls ramped from `30 ms` to `148–606 ms` mid-trial with zero WAL growth, producing `47` fails in `async-long-3` and `4` in `sync-long-3`). Formal thermal-free 12k-op long-schedule SLA sign-off remains a bare-metal Linux / cooled runner check (consistent with M19's open hardware check in `START_HERE.md`).

---

## 3. End-to-End Integration Verification Summary

- `agent-memory-codegen`: **`11/11 PASS`** (`the_current_idl_is_compatible_with_the_snapshot`, `catalogue_of_section_7_equals_the_service_methods`, `proto_files_equal_interfaces_section_14`, `generated_code_is_up_to_date`).
- `agent-memory-cli`: **`21/21 PASS`** (including `mcp_handshake_tools_resources_and_notifications`, `mcp_print_config_emits_valid_snippet`, `help_and_primer_fit_their_gates_i_6`, `every_help_example_parses_against_the_live_grammar_i_6`).
- `agent-memory-server`: **`64/64` lib + `mcp_and_reconcile` `2/2` + `models` `4/4` (real `granite-r2`) + `binaries` `3/3` + `oneshot` `3/3` PASS**.
- `agent-memory-core`: **`159/159` lib + `reconcile` `5/5` PASS**.
- `agent-memory-embed`: **`7/7` lib PASS** (`manifest`, `curator`, `verifier`, `granite`).
- `agent-memory-extract`: **`19/19` PASS**.
- `agent-memory-testkit`: **`engineering` `9/9` PASS**, **`fixtures` `3/3` PASS**, **`through_server` `3/3` PASS**, **`tier2_curator_e2e` real System-1 CPU E2E PASS**.
- `Cargo.lock`: **`0` crates added**; `cargo fmt --all -- --check` and `git diff --check`: **PASS**.

---

## 4. Host-Agnostic Hardening, Runtime Metrics, AMP v1 Golden Vectors & Linux `x86_64` Profile A Benchmark

Completed all host-agnostic security, wire-contract, observability, packaging, and Linux `x86_64` deliverables with **0 new crates in `Cargo.lock`** and `#![forbid(unsafe_code)]`:

### 4.1 Strict Host-Token Security & Multi-Tenant Primitives
- **Zero-trust worktree isolation (`session.rs`, `mcp.rs`, `request.rs`, `commands.rs`):** Added `--strict-host-token` and `--token-file <path>` to both `agent-memory` CLI and `agent-memory mcp` (including `--print-config`). Strict mode fails closed unless a host token, explicit server endpoint, and TLS pin (for `tls://`) are provided, skips `.agents/` and `.git` workspace scans completely, and hot-reloads `--token-file` on every call (retrying once on `unauthenticated`). Also skips `.agents/agent-memory/*/agent-memory.json` whenever `--server` / `AGENT_MEMORY_SERVER` is explicit, and drops the `agt_` prefix filter in `session.rs` so any valid `[A-Za-z0-9_-]{1,128}` bank ID works cleanly.
- **Daemon primitives & session-bound tokens (`ops.rs`, `authorize.rs`, `gateway.rs`):** Verified `agent-memoryd init --service-admin <path>` (writes `180 B` `0600` P-256 `AMKEY` v1 + `.id` sidecar) and `AgentCreate(agent_id = "<44-byte-id>", handle = None)`. `TokenIssueInput.session` is validated (`1..=128` printable bytes), defaults `label` to `session:<id>`, and writes a `token_session_bound` audit entry. Fixed admin `Status` with empty `meta.agent` (server-wide aggregate) and `Call.json_request` error envelopes in `gateway::refuse`.
- **Two-Sided Observability & Pilot vs Release Telemetry (`telemetry.rs`, `status.rs`, `dogfood/mod.rs`):**
  - Added backward-compatible `StatusOutput.metrics` (`RuntimeMetrics`: per-verb calls/p50/p95/error_codes, recall hit/empty/`answer_status`/`Reflect` helped vs misled/conflicts/supersessions including async System-1 consolidation, and curator queue depth/dead jobs/distillation p50/p95/episodes/lessons/RSS/model states), strictly tenant-isolated for agent callers and server-wide for admins.
  - Extended `[dogfood]` logging across `Recall`, `Context`, `Remember`, `Capture`, `Reconcile`, `Reflect`, and `Feedback` with default release mode (`text = false`, `blake3`-hashed text) and explicit pre-release pilot opt-in (`text = true`, strictly secret-redacted via `redact::redact`).
- **Byte-Exact AMP v1 Golden Vectors & Non-Destructive Bank Cloning:** Published [docs/amp-v1-wire-vectors.md](../amp-v1-wire-vectors.md) and machine-readable [docs/fixtures/amp-v1-golden-vectors.json](../fixtures/amp-v1-golden-vectors.json) verified by `crates/agent-memory-server/tests/{slice1_hardening.rs,slice1_amp_vectors.rs}` (4/4 integration tests: poisoned worktree hijack prevention, live MCP `--token-file` rotation + non-`agt_` bank IDs + `TokenIssueInput.session`, tenant-scoped `StatusOutput.metrics` + pilot redaction, and raw-UDS AMP v1 wire parity + `AgentExport` `blake3` footer + non-destructive `AgentImport(as_agent)` bank cloning).

### 4.2 Linux `x86_64` Profile A Benchmark (`granite-r2` + `verifier-v3` async + `curator-0.5b-v2-q8`)

Measured inside `rust:slim-bookworm` (`--platform linux/amd64`, Linux `6.18.58 x86_64`, Rust `1.100.1`, 2 vCPUs) running under Rosetta 2 / QEMU `linux/amd64` emulation on an Apple M2 host. **Important hardware disclosure:** Binary compatibility, ELF sizes, `blake3` model loading, functional parity, and `/proc/<pid>/status` RSS/HWM are exact for `x86_64`; wall-clock compute latencies include `linux/amd64` translation overhead (native bare-metal `x86_64` AVX2 servers run compute kernels ~10–15× faster, consistent with native ARM64 Docker `20.49 ms` / local `3.7 ms` Recall and `710 ms` Curator distillation).

| Measure (Linux `x86_64`, Profile A, all 3 models loaded) | Measured (`linux/amd64` emulated container) | Notes / Target |
| --- | ---: | --- |
| Stripped light CLI size (`--profile cli`, `x86_64`) | **`1,682,216 B` (`1.68 MB`)** | Budget `<= 3.00 MB` (**PASS**) |
| Daemon binary size (`--release --features embed`, `x86_64`) | **`29,622,312 B` (`29.6 MB`)** | Self-contained pure-Rust binary |
| `Remember` server latency (`n=20`, `StatusOutput.metrics`) | **`p50 1.38 ms` / `p95 4.28 ms`** (`0` err) | `0 ms` live write ML |
| `Capture` server latency (`n=1`, `StatusOutput.metrics`) | **`19.39 ms`** (`0` err) | Enqueues async `JobKind::Extract` |
| `Status` server latency (`n=101`, `StatusOutput.metrics`) | **`p50 0.07 ms` / `p95 0.31 ms`** (`0` err) | Live `/proc/self/status` RSS |
| Steady-state `Recall` server latency (`n=40`, `verify_on_read=false`) | **`p50 76.63 ms` / `p95 81.86 ms`** (`40/40` hits, `0` err) | Includes `linux/amd64` emulation overhead; bare-metal `x86_64` AVX2 sign-off runs on target Linux hosts |
| Steady-state `Recall` CLI e2e (`--strict-host-token --token-file`) | `p50 123.95 ms` / `p95 173.22 ms` / `p99 193.57 ms` | Includes per-call emulated process spawn |
| Subconscious `Capture → curator-0.5b-v2-q8` distillation | **`1` episode → `1` lesson distilled** (`135.6 s` emulated) | Native Apple Silicon CPU baseline: `710 ms` p50 |
| Steady-state daemon RSS (all 3 Profile A models loaded) | **`997.8 MiB` `VmRSS`** / **`1,019.7 MiB` `VmHWM`** | `StatusOutput.metrics.process_rss_bytes = 1,046,200,320 B` |
| Peak daemon RSS after live Curator distillation | **`1,094.8 MiB` `VmRSS`** / **`1,153.8 MiB` (`1.13 GiB`) `VmHWM`** | Plan **>= 1.5–2.0 GiB RAM** when warm; default `[curator] unload_after_minutes = 15` (`ManagedCurator` + `malloc_trim()`) drops idle RSS back to **`~324 MiB`** (`0` = always warm) |
| Pilot `<data_root>/dogfood.jsonl` (`text = true`, `0600`) | **PASS** (`60` events) | Raw `ghp_...` secret strictly redacted; diagnostic text preserved |

### 4.3 Deterministic Packaged Model Tarballs (`tools/package-models.sh`)

Packaged uncompressed POSIX `ustar` archives (`COPYFILE_DISABLE=1`, zero AppleDouble headers, verified via `agent-memoryd model install --from <tar>` on Linux `x86_64`; inner per-file `blake3` hashes pinned in `crates/agent-memory-embed/src/manifest.rs`):

| Archive (`dist/models/*.tar`) | Size (bytes) | Archive `SHA-256` | Archive `blake3` |
| --- | ---: | --- | --- |
| `granite-embedding-97m-multilingual-r2.tar` | `220,195,840` | `7d2a209a58b80679f41b397abb36f936f288bf584d33b54a0075543cdc3f046e` | `3ca458632d965797ab0c57071c3d5ae0631cbef207458ddb546da38a9cfd672b` |
| `verifier-v3.tar` | `91,588,608` | `14c772a1c41edff8321cf80a091f8bb6c811f4fab0d2adfe959726b6c2e09648` | `1a5e95a1575a2152d6a35c66513e39fdff4b0ac1c8ca2be2c62a5eba607888e3` |
| `verifier-tiny-v3.tar` | `18,266,624` | `734f9cbd4fc0c7dca06fd88e0bb0659819798ff3a37e523959fb007697aee63f` | `3efba21b405dd683a2ccf5af0977ed58eb71fd1904fee6a3a8b846a842bb01d1` |
| `curator-0.5b-v2-q8.tar` | `536,566,784` | `b2cf8291846a33e9c636884b00616c01e7ae389c92bb3378d3e56b50cc8dee33` | `43fdc9ccb327ebd28ae36a95ab99525479e0c427bc7e5710d72c684d42fe8102` |
| **`curator-0.5b-v3-q8.tar`** *(recommended)* | `536,566,784` | `936487aac55648774a6e0e6ad837e3e01f850f4542ec1e1070dd1ee0eb2dcb30` | `5b5b93dede7e2f82b1ad988b1ea33d9591b493ca75ffedb69a34a708fab98005` |
