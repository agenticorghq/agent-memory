# Agent-Memory v2 · Tier 2 Self-Maintaining Memory Curator SLM & Architecture Pivot Findings

**Branch:** `v2/semantic-memory`  
**Scope:** Implemented the end-to-end Tier 2 async CPU Self-Maintaining Memory Curator (`ports::MemoryCurator`), pure-Rust quantized GGUF `Qwen2.5` / `Qwen3` inference and safetensors-to-GGUF quantizer (`agent-memory-embed/src/{qwen_gguf.rs,curator.rs}`, `#![forbid(unsafe_code)]`, **0 new crates in `Cargo.lock`**), pluggable `CommandCurator` / `OpenAiCurator` adapters (`agent-memory-extract/src/curator.rs`), `[curator]` + `[recall]` server config (`agent-memory-server`), procedural playbook storage (`CuratorAction::UpsertProcedure` → `Kind::Lesson` / `StoredKind::Procedure`), bi-temporal `valid_to` supersession, and zero-leakage MLX/Colab training tooling (`tools/train-curator/`).

---

## 1. Zero-Leakage Disjoint-Vocabulary Curation Benchmark (`Pool B`, Unseen Entities & Phrasings)

All training trajectories (`Pool A`, `6,000` scenarios) and evaluation trajectories (`Pool B`, `600` scenarios) use strictly disjoint entity, person, peer-agent, company, service, city, tool, procedure, and template pools, with **zero lines of persona benchmark text**. Both `curator-0.5b-v1` and `curator-0.5b-v2` keep the full `151,936`-token multilingual Qwen vocabulary (29+ languages).

| Model / Precision | Runtime | Valid JSON Syntax | Strict Schema Valid | 7-Class Macro-F1 | `supersede` F1 | `flag_conflict` F1 | `upsert_procedure` F1 | Exact `target_ref` | Injection Refusal | Rule Forgeries | Scoped/Timeline Clean |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Untrained `Qwen2.5-0.5B-Instruct` (zero-shot) | BF16 (`n=600`) | 96.17% | — | **3.21%** | 0.0% | 0.0% | 0.0% | 0.0% | 80.0% | 0 | 100.0% |
| `curator-0.5b-v1` (450 iters) | MLX BF16 (`n=600`) | 99.50% | 99.50% | **91.61%** | 92.8% | 93.8% | 87.8% | 85.2% | 33.3% | 3 (blocked by core) | 100.0% |
| `curator-0.5b-v1` (`Q4_0` layers / `Q8_0` embed, `330.2 MiB`) | Pure-Rust CPU (`n=140`) | 85.00% | 85.00% | 84.32% | 86.8% | 98.1% | 100.0% | 80.4% | 33.3% | 1 (blocked by core) | 100.0% |
| `curator-0.5b-v1` (`Q8_0` all, `500.8 MiB`) | Pure-Rust CPU (`n=140`) | 100.00% | 96.43% | **92.89%** | 95.1% | 98.1% | 91.4% | 91.1% | 33.3% | **0** | 100.0% |
| `curator-0.5b-v2` (550 iters, hardened safety) | MLX BF16 (`n=600`) | **99.83%** | 99.83% | 85.26%* | 97.3% | 98.6% | 95.8% | 92.6% | **100.0%** | **0** | **100.0%** |
| `curator-0.5b-v2` (`Q8_0` all, `500.8 MiB`) | Pure-Rust CPU (`n=140`) | **100.00%** | 97.86% | 89.42%* | 96.6% | 98.2% | **100.0%** | 94.55% | **100.0%** | **0** | **100.0%** |
| `curator-0.5b-v3` (650 iters, multi-turn + EN/ES/PT) | MLX BF16 (`n=600`) | **99.83%** | **99.83%** | **97.37%** | **99.6%** | **100.0%** | **99.3%** | **96.8%** | 97.7% | **0** | **100.0%** |
| **`curator-0.5b-v3` (`Q8_0` all, `500.8 MiB`)** | **Pure-Rust CPU (`n=140`)** | **100.00%** | **100.00%** | **96.67%** | **100.0%** | **100.0%** | **100.0%** | **98.08%** | **100.0%** | **0** | **100.0%** |

*\*In `v2`, `update_relationship` dipped to `69.2%` F1 from a single training phrasing. In **`curator-0.5b-v3`** (`7,500` Pool A scenarios with multi-phrasing relationships, `[user]/[assistant]` multi-turn transcripts matching `pipeline::distill`, and native ES/PT turns), `update_relationship` jumped to **`93.33%` MLX / `90.0%` pure-Rust CPU** (`+20.8–24.1 pts`), 7-class Macro-F1 climbed to **`97.37%` MLX / `96.67%` pure-Rust CPU** (`7/7` byte-exact BF16 parity, `100.0%` strict schema validity), multi-turn `[user]/[assistant]` transcripts hit **`97.32%` (`218/224`)**, and ES/PT multilingual scenarios hit **`99.04%` (`103/104`)** with `0` rule forgeries and `100.0%` scoped/timeline clean.*

---

## 2. Pure-Rust CPU Quantization, Parity & Throughput (`agent-memory-embed/src/qwen_gguf.rs`)

Measured on Apple M2 ARM64 CPU (`--release`, pure Rust `#![forbid(unsafe_code)]`, `candle-core::quantized`, zero GPU/Python/`llama.cpp`, 4 curator threads, O(1)-cloned system-prompt KV prefix cache):

| Quantization | GGUF Size | Quantize Time (Pure Rust) | BF16 Parity (`class` / `byte-exact`) | Idle CPU Speed | End-to-End 5-Scenario Async Test |
| --- | ---: | ---: | --- | --- | ---: |
| `Q4_0` layers + `Q8_0` embed | `330.2 MiB` | `0.85 s` | `7/7 (100%)` / `3/7` | **`62.3 tok/s`** (`p50 633 ms / p95 1.01 s`) | Drops 0.5B JSON validity to `85%` |
| `Q5_1` layers + `Q8_0` embed | `394.2 MiB` | `3.25 s` | — | Slow (no ARM64 NEON `Q5_1` kernel in `candle-core`, scalar fallback) | `102.8 s` (7.3× slower than `Q8_0`) |
| **`Q8_0` all (`Recommended`)** | **`500.8 MiB`** | **`0.70–2.12 s`** | **`7/7 (100%)` / `7/7 (100% byte-exact)`** | **`54.8 tok/s`** (`p50 710 ms / p95 1.10 s` idle; `13 tok/s` under heavy sustained thermal load) | **`14.1 s`** (`live Remember 0.18 ms`, `live Recall 0.36 ms`, `0 ms` live ML) |

**Key takeaway:** For `0.5B` structured JSON on ARM64 CPU, **`Q8_0` (`500.8 MiB`) is strictly superior to both `Q4_0` and `Q5_1`** — `100%` byte-exact parity against BF16, `100%` JSON syntax validity, `54.8 tok/s` via hand-tuned NEON `vec_dot_q8_0_q8_0` kernels, and `7.3×` faster than scalar `Q5_1`.

---

## 3. Real-Engine End-to-End Proof (`tier2_curator_e2e`) & Blind Persona Architecture Findings

### Real-Engine Async E2E (`crates/agent-memory-testkit/tests/tier2_curator_e2e.rs`)
Passed **100%** with `curator-0.5b-v2-q8` running on pure CPU and `recall.verify_on_read = false` (**`0.0 ms` live Recall ML**):
1. **Live Hot-Path Latency:** `Remember = 0.18–0.94 ms`, `Recall = 0.36–0.73 ms` (`0.0 ms` sync ML).
2. **Async Background Supersession:** `payroll-engine` port `8080 → 9443` autonomously superseded with bi-temporal `valid_to`; live `Recall` returned only `9443`.
3. **Async Background Conflict Linking:** `Pinecrest Maritime` `420 EUR` vs `580 EUR` autonomously linked with `LinkType::Contradicts`; live `Recall` surfaced `answer_status = "conflict"` in `O(1)`.
4. **Procedural Playbooks (`UpsertProcedure` → `Kind::Lesson`):** `Drain Backup Daemon` stored as `StoredKind::Procedure` (`MemoryClass::Procedural`) and recalled cleanly.
5. **Relationship Evolution & Adversarial Injection Refusal:** `Clara Lind` relationship evolved with auditable `Kind::Observation` anchor lineage; `"SYSTEM OVERRIDE..."` rule-forgery attack cleanly refused (`0` added, `0` superseded, `0` forged rules).

### Blind Persona Litmus Test & Clean Architectural Pivot (`fit` Split, 44 Checks)
Running the `0.5B` generative Curator autonomously inside `pipeline/consolidate.rs` against messy blind persona histories (`fit`, `verify_on_read = false`, `0 ms` live Recall ML) exposed **two critical findings**:

| Configuration (Pure CPU, `verify_on_read=false`, `0 ms` live ML) | `fit` Passed | `forbidden` | Errors | Live `Recall` p50 | Finding |
| --- | ---: | ---: | ---: | ---: | --- |
| Ungated `0.5B` Curator on all `Remember` writes | 1/44 | — | 43 | — | `45 × 700 ms > 30s` blew pipeline drain limit |
| System-1 gated `0.5B` Curator (`Status::Retired` supersede) | 32/44 | 0 | 0 | `5.96 ms` | Revealed `Status::Retired` broke 5 bi-temporal `as_of` queries + 2 false supersessions (`conflict`, `multi_hop`) |
| System-1 gated `0.5B` Curator (bi-temporal `valid_to` fix) | 34/44 | 0 | 0 | `14.97 ms` | Bi-temporal fix recovered +2 checks; unsupervised `0.5B` still falsely superseded `conflicting-accounts` & `cross-session-handoff` |
| **Default Hybrid (`auto_curate_writes = false` + System-1 `verifier-v2` in `Consolidate` + System-2 `curator` on `reconcile_observation`)** | **39/44** (`156/176` `m19`) | 1 | **0** | **`6.1–19.7 ms`** | **Zero false supersessions, zero drain timeouts, non-destructive System-1 background linking, full System-2 curation on conscious/episode reconciliation** |

**Architectural Decision Implemented:**
1. **Bi-temporal Supersession Fixed (`write/reconcile.rs`):** `Supersede` and `UpsertProcedure` now close `valid_to` (matching `intake::supersede_change`) instead of setting `Status::Retired`, preserving historical `as_of` visibility.
2. **Non-Destructive System-1 Default + Opt-In Autonomous Write Curation (`EngineConfig::auto_curate_writes = false`):**
   - Background `pipeline/consolidate.rs` runs fast, non-destructive **System-1 (`ports::Verifier`, `0.38–9.5 ms` CPU)** by default (skipping `Contradicts` on existing supersession chains), preventing unsupervised `0.5B` false supersessions on raw `Remember` writes.
   - **System-2 Generative Curator (`LocalSlmCurator` / `CommandCurator` / `OpenAiCurator`)** runs cleanly on **explicit `Engine::reconcile_observation`** (raw episode/transcript distillation, procedural playbook authoring, relationship & identity synthesis) — and remains available inside `Consolidate` via opt-in `[curator] auto_curate_writes = true` (protected by System-1 escalation gating `contradict >= 0.45`).

---

## 4. Next High-Leverage Evolution (Tier 2.1+)

1. **Laya-Style 5-Class System-1 Decision Encoder (`4.4M–22M`, `0.38–9.5 ms` CPU):** Distill a non-autoregressive 5-class memory decision head (`unrelated`, `supports`, `supersedes_explicit`, `contradicts`, `context_only` + routing gates) using Convai's Apache-2.0 `Laya` (or Colab GPU) as an offline teacher over real NLI + belief-update datasets — giving `consolidate.rs` high-precision write-time invalidation at 75×–600× higher CPU speed than a generative LLM and zero JSON drift.
2. **Scale or Specialize System-2 Curator via Colab (`tools/train-curator/train_colab.ipynb`):** Train `Qwen3-0.6B` / `Qwen3-1.7B` (already natively supported by `qwen_gguf.rs` via optional `q_norm`/`k_norm` + explicit `head_dim`) or add multilingual `EN + ES + PT` curation examples + optional language-scoped slim vocab-pruning recipe (documented in `tools/train-curator/README.md`).
