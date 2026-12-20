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
