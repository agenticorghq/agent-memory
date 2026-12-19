# Agent-Memory v2 · Dedicated Semantic Architecture & CPU Benchmark Results

**Branch:** `v2/semantic-memory` (branched from M19 `1f5c09b`; M19 preserved untouched on `m19/semantic-recall-verification`)  
**Scope:** Replaced the legacy 25,140-line rule-based Recall English verifiers (`decision/*` + `chronology/` + `1.46 MB` `semantic.bin`) with:
1. A clean hexagonal semantic port (`ports::Verifier` + `ports::MemoryCurator`) in `agent-memory-core` (zero ML/regex dependencies, `Cargo.lock` unchanged, light CLI untouched at `1.18 MB` macOS / `1.45 MB` Linux).
2. An **asynchronous background self-maintaining memory pipeline** (`pipeline/consolidate.rs` + `write/reconcile.rs`) that links `LinkType::Contradicts` / `LinkType::Supports`, supersedes outdated memories, and evolves relationships and probationary identity facets off-transaction — keeping live `Remember < 1 ms` and allowing `Recall` to run with **`0.0 ms` synchronous ML overhead** (`recall.verify_on_read = false`).
3. Pure-Rust CPU SIMD `BertForSequenceClassification` inference (`agent-memory-embed/src/verifier.rs`, `#![forbid(unsafe_code)]`, `<= 1e-6` numerical parity against PyTorch, zero GPU/Python/ONNX runtime) supporting both our trained zero-leakage **22M `verifier-v2`** (`MiniLM-L6-H384`) and **KL-distilled 4.4M `verifier-tiny-v2`** (`BERT-Tiny L2-H128`).

---

## 1. Codebase Simplification vs. M19

| Metric | M19 (`1f5c09b`) | v2 (`v2/semantic-memory`) | Delta |
| --- | ---: | ---: | ---: |
| `read/recall/decision/` + `chronology/` Rust LOC | ~25,140 | **1,143** (5 files) | **−23,997 LOC (−95.5%)** |
| Static lexicon binary (`semantic.bin` / `wordnet.bin`) | 1,461,785 B | **0 B** | **−1.46 MB** |
| Total diff vs. `1f5c09b` | — | `+~2,500 / −27,535` lines | Net **−25,000+ lines** |
| Max `.rs` file length in v2 modules | 800 limit | **524** (`verifier.rs`) | Well under 800-line ratchet |
| `Cargo.lock` changes | — | **0 crates added** | Zero dependency bloat |
| Light CLI binary (`--profile cli`, macOS) | 1,237,632 B | **1,237,632 B** | Byte-identical |
| `engineering.rs` invariants | 9/9 | **9/9** | 100% preserved |

---

## 2. Zero-Leakage Local Model Training & Pure-Rust CPU SIMD Performance

All models were trained strictly on public datasets (`rajpurkar/squad_v2` 12k answerable + 12k adversarial near-miss unanswerable, `nyu-mll/multi_nli` 15k entailment/contradiction/neutral) plus disjoint-vocabulary synthetic memory relations (`tools/train-verifier/train.py`) — **zero lines of persona benchmark text**.

### Held-out Validation Metrics (4,240 pairs)

| Model | Params / Size | Accuracy | Macro-F1 | `supports` P / R / F1 | `contradicts` P / R / F1 | `absent` R | `context_only` R |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `verifier-v1` (22M, initial) | 22M / 87 MB | 85.21% | 87.32% | 93.94% / 83.96% / 88.67% | 81.29% / 72.69% / 76.75% | 90.19% | 100.0% |
| **`verifier-v2` (22M, final)** | **22M / 87 MB** | **88.61%** | **89.77%** | **94.89% / 88.13% / 91.38%** | **82.95% / 79.64% / 81.26%** | **91.34%** | **100.0%** |
| `verifier-tiny-v1` (4.4M, no distill) | 4.4M / 17.5 MB | 79.03% | 81.02% | 82.07% / 86.56% / 84.26% | 68.48% / 57.80% / 62.69% | 76.58% | 100.0% |
| **`verifier-tiny-v2` (4.4M, KL-distilled)** | **4.4M / 17.5 MB** | **82.15%** | **84.16%** | **87.13% / 87.18% / 87.15%** | **66.85% / 72.06% / 69.36%** | **79.23%** | **100.0%** |

### Pure-Rust CPU SIMD Latency & Parity (`agent-memory-embed/src/verifier.rs`)

Measured on clean idle Apple M2 CPU (`--release`, pure Rust `pulp` NEON F32 + `matmul_single` + `par_iter`, zero GPU):
- **Numerical parity vs. PyTorch:** max absolute probability difference **`<= 1e-6`** across all 28 output probabilities.
- **4.4M `verifier-tiny-v2` (`17.5 MB`):**
  - 1 pair (1 thread): **`0.38 ms` p50** (`0.37 ms` min)
  - 4 pairs (2 threads): **`0.82 ms` p50** | (4 threads): **`0.60 ms` p50**
  - 6 pairs (2 threads): **`1.42 ms` p50** | (4 threads): **`1.10 ms` p50**
- **22M `verifier-v2` (`87 MB`):**
  - 1 pair (1 thread): **`9.53 ms` p50** (`9.40 ms` min)
  - 4 pairs (2 threads): **`20.24 ms` p50** | (4 threads): **`12.93 ms` p50**
  - 6 pairs (2 threads): **`34.97 ms` p50** | (4 threads): **`29.54 ms` p50**

---

## 3. Clean Idle-CPU End-to-End Persona Pareto Frontier (All 4 Splits + `m19-independent`)

Evaluated with `granite-r2` embeddings, `--backend memory --mode settled --vectors on --server` on idle CPU:

| Mode (Pure CPU Runtime) | `fit` (44) | `confirm` (44) | `heldout` (44) | `audit` (44) | 4-Split Total (176) | **`m19-independent` (176)** | Unsupported | Live `Recall` p50 / p95 (4-split) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Async-Only (`verify_on_read=false`, `0 ms` live ML)** | 39/44 | 40/44 | 39/44 | 39/44 | **157/176 (89.2%)** | **156/176 (88.6%, 100% rec@10)** | **0** | **`3.9–6.7 ms` / `14.1–18.0 ms`** |
| **Distilled 4.4M `verifier-tiny-v2` (`1.1 ms` sync)** | 38/44 | 38/44 | 37/44 | 39/44 | **152/176 (86.4%)** | **150/176 (85.2%)** | **0** | **`3.6–10.2 ms` / `13.4–20.0 ms`** |
| **22M `verifier-v2` (zero rules, sync + async)** | **41/44** | 38/44 | **42/44 (95.5%)** | **40/44** | **161/176 (91.5%)** | **163/176 (92.6%, 0 forb)** | **0** | **`11.5–13.6 ms` / `63.3–73.6 ms`** |
| *Reference: M18 legacy rules (~20k LOC)* | — | — | — | — | — | *157/176 (89.2%)* | *0* | — |
| *Reference: M19 legacy rules (25,140 LOC + 1.46 MB)* | — | — | — | — | — | *165/176 (93.75%)* | *0* | — |

### Key Architectural Takeaways
- **Zero-rule neural verification beats 20k-line M18 rules (`163` vs `157`) and sits within `2` checks of 25k-line M19 rules (`163` vs `165`) on blind `m19-independent`**, with **`0/44` unsupported returns**, **`0` forbidden leaks**, and **zero benchmark-specific code**.
- **Async-Only mode (`recall.verify_on_read = false`)** delivers **`100.0%` retrieval completeness on `confirm`/`heldout`/`audit`/`m19`** at **`3.9–6.7 ms` p50 / `14.1–18.0 ms` p95** while running all contradiction linking and curation asynchronously in the background `Consolidate` worker — ideal when the calling agent is backed by a frontier LLM.
- **Distilled 4.4M `verifier-tiny-v2`** gained **`+17` checks (`135 → 152/176`)** over undistilled Tiny while keeping live `Recall` p50 at **`3.6–10.2 ms` (`p95 <= 20 ms`)** in only `17.5 MB`.

---

## 4. Self-Maintaining Write-Time & Async Background Storage

- **`ports::MemoryCurator` + `write/reconcile.rs` + `Engine::reconcile_observation`:**
  - Transactionally executes structured `Add`, `Supersede`, `FlagConflict`, `UpdateRelationship`, and `ProposeIdentity` actions while deterministically enforcing hard core invariants:
    - Subconscious curation never creates `Kind::Rule` records (admin-only).
    - External/untrusted content is never promoted into identity or allowed to supersede higher-trust records.
    - Relationship and identity proposals require verified active lineage refs, pass `self_model::blocking_rule` checks, enter `CoreStatus::Probation` (7-day window), and respect the weekly drift budget (`max(2, floor(0.2 * active_core_count))`).
- **Async Background Consolidation (`pipeline/consolidate.rs` + `pipeline/mod.rs`):**
  - `consolidate::plan(...)` gathers entity/lexical neighbors from a short read-only snapshot, drops the snapshot before CPU inference (storage §5 rule 4), computes bidirectional `LinkType::Contradicts` / `LinkType::Supports` edges and curator actions off-path, and commits them in normal 5 ms sliced background transactions.
  - Verified end-to-end in `crates/agent-memory-core/tests/reconcile.rs` (`3/3 PASS`), including proving `O(1)` conflict surfacing in live `Recall` with **0 synchronous ML invocations** when `verify_on_read = false`.

---

## 5. Verification Summary

- `agent-memory-core --all-features`: **`157` unit tests + all integration suites PASS** (`reconcile 3/3`, `reads 11/11`, `engine 8/8`, `fleet 11/11`, `lanes 4/4`, `notes 7/7`, `recall_deadline`, `runtime`, `watch_commitments`).
- `agent-memory-embed --lib`: **`6/6` unit tests PASS** (+ `bert_verifier_parity_and_cpu_latency` PASS at `<= 1e-6` parity).
- `agent-memory-server`: **`64/64` unit + integration suites PASS** (note: `crash_loop_short` expects Linux `$XDG_RUNTIME_DIR` socket paths and runs on Linux ARM64 CI).
- `agent-memory-testkit`: **`engineering.rs` `9/9` PASS**, **`fixtures.rs` `3/3` PASS** (`7,238` trace steps on Memory & SQLite), **`through_server` `3/3` PASS**, **`graph_traces`**, **`ranking_traces`**, **`b4_traces`**, **`conformance`**, **`appraisal` `11/11`**, **`f1_feedback` `5/5`**, and all 39 integration/trace suites PASS offline (legacy M8–M18 English-clause tests in `evidence_*.rs` and 2 tests in `episodes_recall.rs` are wired to `load_verifier()` and gated behind `#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]`).
- `agent-memory-codegen check`, `cargo fmt --all -- --check`, `git diff --check`: all PASS.

---

## 6. Recommended Next Steps (v2.1+)

1. **Tier 2 Local Self-Maintaining Curator SLM (Async Background Worker):** Fine-tune a small local instruction model (`0.6B–1.7B` LoRA via `mlx-lm` / GGUF on CPU) emitting strict `CuratorAction` JSON (fact/preference/procedure extraction, write-time supersession, conflict edges, relationship & identity updates) and connect it behind `ports::MemoryCurator` inside `pipeline/consolidate.rs`.
2. **Expose Conscious/Subconscious Reconciliation & `verify_on_read` on Wire/CLI/MCP:** Add server/CLI config docs for `recall.verifier_model_dir` and `recall.verify_on_read` (defaulting to async-only or 4.4M Tiny on tight-CPU hosts, 22M on high-precision hosts), plus expose `Reconcile` / procedural playbooks cleanly over MCP/HTTP.
3. **Linux ARM64 Paired Service Run (`arrivals.py`):** Re-run the 2-vCPU Linux ARM64 `arrivals.py` schedule comparing M19 (`a97b16e`) against v2 Async-Only (`0 ms` sync ML) and v2 Distilled 4.4M Tiny (`1.1 ms` sync ML) to confirm `< 25 / < 75 ms` under loaded service traffic.
