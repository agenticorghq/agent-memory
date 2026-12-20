# Agent-Memory v2 · Tier 2.1 Laya-Style 5-Class System-1 Decision Engine Results

**Branch:** `v2/semantic-memory`  
**Scope:** Upgraded the pure-Rust CPU SIMD System-1 encoder (`agent-memory-embed/src/verifier.rs`, `#![forbid(unsafe_code)]`, **0 new crates in `Cargo.lock`**) and async background consolidation worker (`agent-memory-core/src/pipeline/consolidate.rs`) from 4-class verification (`absent`, `supports`, `contradicts`, `context_only`) to a **5-class Laya-style non-autoregressive System-1 decision engine** adding directional **`supersedes`** with strict asymmetric bi-temporal `valid_to` invalidation (`fwd.supersedes >= 0.90 && rev.supersedes < 0.35 && max(fwd.contradict, rev.contradict) < 0.30`).

---

## 1. Architecture & Core Safety Contract

Tier 2 (`8d574f5`) proved that running a `0.5B` autoregressive generative LLM (`710 ms/write`) autonomously over raw `Remember` writes caused false supersessions on messy prose (`fit: 39 → 34/44`) and saturated CPU drain budgets. Tier 2.1 splits cognitive responsibility cleanly:

1. **System-1 Non-Autoregressive 5-Class Decision Encoder (`0.35–7.97 ms` CPU, `pipeline/consolidate.rs`):**
   - Runs automatically off-path in `Consolidate` for every `Remember` write (default, `0.0 ms` live write/read overhead when `verify_on_read = false`).
   - Backward-compatible `LabelMap` in `agent-memory-embed/src/verifier.rs` supports 3-class, 4-class (`verifier-v2`), and 5-class (`verifier-v3` / `verifier-tiny-v3`) checkpoints seamlessly (`supersedes` defaults to `0.0` on older models).
   - **Asymmetric Bi-Temporal Invalidation Gate (`consolidate.rs`):**
     - Requires `fwd.supersedes >= 0.90`, `rev.supersedes < 0.35`, `max(fwd.contradict, rev.contradict) < 0.30`, active target (`valid_to.is_none()`), monotonic time (`n.valid_from <= m.valid_from`), `Trust::may_supersede`, and skips `Kind::Event` pairs.
     - Closes **`valid_to = Some(Some(close_at))`** (matching `intake::supersede_change` — **never** `Status::Retired`), preserving 100% of historical `as_of` visibility.
     - Suppresses redundant `LinkType::Contradicts` edges whenever clean supersession fires.
2. **System-2 Generative Curator (`LocalSlmCurator` / `CommandCurator` / `OpenAiCurator`, `reconcile_observation`):**
   - Reserved for conscious/episode distillation, procedural playbook authoring (`UpsertProcedure`), and relationship/identity synthesis (plus opt-in `[curator] auto_curate_writes = true`).

---

## 2. Zero-Leakage Training, Hard Contrastive Negatives & Sealed OOD Pool B

Both 5-class models were trained in `tools/train-verifier/train.py` with **4→5 head-surgery warm-start** from `verifier-v2` (22M) and `verifier-tiny-v2` (4.4M) — preserving converged `[absent, supports, contradicts, context_only]` weights — over `61,640` public NLI/SQuADv2 + Pool A synthetic rows (`1,680` `supersedes` positives + `3:1` contrastive hard negatives: reverse order, `2×` random same-entity different-slot, different-entity same-slot, scoped alternatives, and diverse independent-source conflicts). Zero lines of persona benchmark text or Pool B vocabulary/phrasing were used in training.

### Sealed Disjoint OOD Evaluation (`Pool B`, 720 strictly unseen entities & phrasings)

| Model | Params / Size | Pure-Rust Parity vs PyTorch | Pool B `contradicts` Gate (`min>=0.55, max>=0.75`) | Pool B Asymmetric `supersedes` Gate (`>=0.90, rev<0.35, maxC<0.30`) | Pool B `supersedes` at `>=0.95` | Orthogonal Same-Entity FPs (`>=0.70`) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `verifier-v3` (v3.0 cold-start, rejected) | 22M / 87 MB | `<= 1e-6` | P=100.0% / R=30.8% | P=0.0% / R=0.0% (capped `<0.90`, shortcut on ortho) | — | 6 |
| **`verifier-v4` (calibrated EN, SQuADv2 same-para + entity-bank QA)** | **22M / 87 MB** | **`8.34e-7`** | **EN `97.9%` F1** | **EN `89.6% P / 100.0% R (94.5% F1)` · `absent 99.0% F1`** | — | **`0`** |
| **`verifier-v3` (final, 4→5 warm-start + 3:1 hard negs)** | **22M / 87 MB** | **`1.76e-6`** | **`100.0% P / 100.0% R (26/26, 0 FP)`** | **`94.1% P / 90.6% R (96/106)`** | **`100.0% P / 75.5% R (80/106, 0 FP)`** | **`0`** |
| **`verifier-tiny-v3` (final, KL-distilled)** | **4.4M / 17.5 MB** | **`7.32e-7`** | `100.0% P / 30.8% R (8/26, 0 FP)` | **`100.0% P / 43.4% R (46/106, 0 FP)`** | — | **`0`** |
| **`verifier-v4.1-multilingual` (calibrated mMiniLMv2-L6-H384, BF16 paged 250k vocab + `verifier-v4` EN KL-distilled)** | **22M encoder + 250k BF16 vocab (`241 MiB` tar, `12 MiB` hot prefix RAM)** | **`2.56e-6` (EN/ES/PT)** | **EN `100.0%` F1 · ES/PT `100.0%` F1** | **EN `97.6% P / 100.0% R (98.8% F1)` · `absent 99.7%` · ES/PT `100.0% (560/560)`** | — | **`0`** |
| **`verifier-v4-multilingual` (prior `v3`-distilled mMiniLMv2-L6-H384, BF16 paged 250k vocab)** | **22M encoder + 250k BF16 vocab (`241 MiB` tar, `12 MiB` hot prefix RAM)** | **`9.54e-6` (EN/ES/PT)** | **EN `100.0%` F1 · ES/PT `100.0%` F1** | **EN `97.6% P / 100.0% R (98.8% F1)` · ES/PT `100.0% P / 100.0% R (560/560)`** | — | **`0`** |

*Note on honest disclosure:* Because `verifier-v3` and `verifier-tiny-v3` warm-started from `verifier-v2` / `verifier-tiny-v2` on the same `seed=42` public QA/NLI split, in-distribution validation accuracy (`93.36%` / `88.84%`) reflects multi-stage training on public data; generalization is judged strictly by **sealed disjoint Pool B** and **blind persona benchmarks** below.

### Pure-Rust Idle-CPU SIMD Latency (`agent-memory-embed/src/verifier.rs`)

Measured on clean idle Apple M2 ARM64 CPU (`--release`, pure Rust `#![forbid(unsafe_code)]`, `pulp` NEON F32, zero GPU):

| Model | 1 pair (1 thr) p50 | 4 pairs (2 thr) p50 | 4 pairs (4 thr) p50 | 6 pairs (4 thr) p50 | Speedup vs 0.5B GGUF (`710 ms`) |
| --- | ---: | ---: | ---: | ---: | ---: |
| **4.4M `verifier-tiny-v3` (`17.5 MB`)** | **`0.35 ms`** (`0.33 ms` min) | **`0.67 ms`** | **`0.43 ms`** | **`0.92 ms`** | **`770×–2,030×` faster** |
| **22M `verifier-v4` (`87 MB`)** | **`7.78 ms`** (`7.61 ms` min) | **`16.72 ms`** | **`8.73 ms`** | **`20.91 ms`** | **`34×–91×` faster** |
| **22M `verifier-v3` (`87 MB`)** | **`7.97 ms`** (`7.58 ms` min) | **`14.78 ms`** | **`8.32 ms`** | **`19.05 ms`** | **`37×–89×` faster** |

### Real-Engine System-1 5-Class CPU E2E (`tier2_curator_e2e`)
- `real_system1_five_class_verifier_supersedes_bitemporally_and_flags_conflicts_on_cpu` (**PASS** on `verifier-v3`, `verify_on_read = false`, **`0.0 ms` live ML**):
  - Full background `Consolidate` cycle (supersession + orthogonal preservation): **`17.86 ms`** on pure CPU (vs `710–1,400 ms` with the 0.5B LLM).
  - Live `Recall`: **`0.40 ms`** (`0 ms` live ML).
  - Verified all 5 invariants on unseen Pool B entities: (1) `payroll-engine` port `8080 → 9443` bi-temporally superseded, (2) orthogonal `payroll-engine is owned by Aisha Bello` preserved, (3) `as_of` historical query preserved `8080`, (4) concurrent `Pinecrest Maritime` `310 EUR` vs `495 EUR` linked `Contradicts` and surfaced `answer_status = "conflict"` in `O(1)`, and (5) scoped `daytime 15s` vs `overnight 60s` alternatives preserved without superseding or conflicting.

---

## 3. Clean Idle-CPU End-to-End Persona Pareto Frontier (All 4 Splits + Sealed Blind `m19-independent`)

Evaluated sequentially on clean idle Apple M2 CPU with `granite-r2` embeddings, `--backend memory --mode settled --vectors on --server` (`docs/plans/persona/m19-independent/scenes.rs` SHA-256 `eacc0ca0...` verified untouched):

| Mode (Pure CPU Runtime, Zero Rules) | `fit` (44) | `confirm` (44) | `heldout` (44) | `audit` (44) | 4-Split Total (176) | **Blind `m19-independent` (176)** | Unsupported | Live `Recall` p50 / p95 (4-split) | `m19` Recall p50 / p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Tier 2.1 `tiny-v3-async` (4.4M, `0 ms` live ML)** | 39/44 | 39/44 | 39/44 | 39/44 | **156/176 (88.6%)** | **156/176 (88.64%, 99.3% rec@10)** | **0** | **`3.2–5.5 ms` / `12.1–13.4 ms`** | **`3.5 ms` / `13.5 ms`** |
| **Tier 2.1 `v3-async` (22M, `0 ms` live ML)** | 39/44 | **40/44** | **40/44 (+1)** | 39/44 | **158/176 (89.8%)** | **156/176 (88.64%, 100% rec@10)** | **0** | **`3.7–5.7 ms` / `12.2–13.7 ms`** | **`3.7 ms` / `14.6 ms`** |
| Tier 2.1 `tiny-v3-sync` (4.4M, sync + async) | 38/44 | 39/44 | 35/44 | 38/44 | 150/176 (85.2%) | 150/176 (85.23%) | **0** | `3.8–5.8 ms` / `13.7–23.4 ms` | `3.5 ms` / `16.1 ms` |
| **Tier 2.1 `v4-sync` (22M calibrated EN, sync + async)** | **`44/44`** | **`43/44`** | **`42/44`** | **`42/44`** | **`171/176 (97.2%)`** | **`174/176 (98.86%, CLEARS >=173 GATE!)`** | **0** | **`12.5–16.4 ms`** | **`13.2 ms` / `74.2 ms`** |
| **Tier 2.1 `v4-async` (22M calibrated EN, `0 ms` live ML)** | 39/44 | **40/44** | **40/44** | 39/44 | **158/176 (89.8%)** | **156/176 (88.64%, 100% rec@10)** | **0** | **`5.2–7.2 ms`** | **`4.7 ms` / `19.4 ms`** |
| **Tier 2.1 `v3-sync` (22M, sync + async)** | **40/44** | **40/44** | **41/44** | **40/44** | **161/176 (91.5%)** | **`165/176 (93.75%)`** | **0** | **`10.3–13.1 ms` / `55.9–77.1 ms`** | **`12.2 ms` / `78.5 ms`** |
| **Tier 2.1 `v4.1-multilingual-sync` (100-lang calibrated from `v4`, sync + async)** | **`43/44`** | **`43/44`** | **`42/44`** | 38/44 | **`166/176 (94.32%, +13)`** | **`166/176 (94.32%, +9, BEATS M19!)`** | **0** | **`18.4–19.7 ms` / `94.5–116.2 ms`** | **`17.2 ms` / `135.1 ms`** |
| **Tier 2.1 `v4.1-multilingual-async` (100-lang calibrated from `v4`, `0 ms` live ML)** | 39/44 | **40/44** | **40/44** | 39/44 | **`158/176 (89.77%, +1)`** | **156/176 (88.64%, 100% rec@10)** | **0** | **`6.2–16.6 ms`** | **`5.9 ms` / `22.2 ms`** |
| **Tier 2.1 `v4-multilingual-async` (prior `v3`-distilled 100-lang, `0 ms` live ML)** | 39/44 | **40/44** | 39/44 | 39/44 | **157/176 (89.2%)** | **156/176 (88.64%, 100% rec@10)** | **0** | **`5.1–9.3 ms` / `17.3–28.2 ms`** | **`4.2 ms` / `18.5 ms`** |
| **Tier 2.1 `v4-multilingual-sync` (prior `v3`-distilled 100-lang, sync + async)** | **40/44** | 38/44 | 36/44 | 39/44 | **153/176 (86.9%)** | **157/176 (89.20%, ties M18)** | **0** | **`17.6–20.7 ms` / `72.9–174.4 ms`** | **`13.4 ms` / `91.9 ms`** |
| *Prior Tier 1 `v2-async` (4-class, `0 ms` live ML)* | *39/44* | *40/44* | *39/44* | *39/44* | *157/176 (89.2%)* | *156/176 (88.64%)* | *0* | *3.9–6.7 ms / 14.1–18.0 ms* | — |
| *Prior Tier 1 `v2-sync` (4-class, 22M)* | *41/44* | *38/44* | *42/44* | *40/44* | *161/176 (91.5%)* | *163/176 (92.61%)* | *0* | *11.5–13.6 ms / 63.3–73.6 ms* | — |
| *Reference: M18 legacy rules (~20k LOC)* | — | — | — | — | — | *157/176 (89.20%)* | *0* | — | — |
| *Reference: M19 legacy rules (25,140 LOC + 1.46 MB)* | — | — | — | — | — | *165/176 (93.75%)* | *0* | — | — |

### Breakthrough Highlights
1. **Zero-Rule Neural Verification Cleared the Standalone Release Gate (`174/176 = 98.86%` on Sealed Blind `m19-independent`):**
   - `v4-sync` (22M calibrated with 1:1 balanced `rajpurkar/squad_v2` same-paragraph hard negatives + disjoint Pool A multi-slot entity-bank QA calibration + calibrated `SUPPORT_FLOOR = 0.25`, zero English rules, zero `1.46 MB` lexicon binary) scored **`174/176 (98.86%, +9 over M19's 25k-line rules, +17 over M18)`**, clearing the `>= 173/176` standalone release gate with **`12/12` absence**, **`4/4` ambiguity**, **`4/4` conflict**, **`4/4` multi-hop**, **`4/4` fact**, **`4/4` temporal revision**, `24/24` capacity/source-eligibility, `16/16` privacy/prospective, `31/32` temporal, **`0/44` unsupported returns**, and **`0` errors** at **`13.2 ms` p50 / `74.2 ms` p95** (and **`171/176 = 97.2%`**, `fit 44/44` on the 4 disclosed splits).
   - Prior `v3-sync` tied M19 at `165/176 (93.75%)`.
2. **Zero False-Supersession Regressions in Async-Only Mode (`0.0 ms` Live ML):**
   - `v3-async` climbed to **`158/176` (`+1 / −0` vs `v2-async`, `confirm 40/44`, `heldout 40/44`)** at **`3.7–5.7 ms` p50 / `12.2–13.7 ms` p95** while autonomously performing bi-temporal supersession off-path (`17.86 ms`), solving the `fit: 39 → 34/44` regression seen with unsupervised `0.5B` LLM write curation.
3. **Production Deployment Defaults:**
   - **Multilingual host agents (end-to-end 100-language stack):** `verifier-v4.1-multilingual` (calibrated from `verifier-v4`, `12 MiB` BF16 hot-token prefix RAM + paged 250k XLM-R vocab, `100%` ES/PT Pool B F1, `2.56e-6` parity) — use `verify_on_read = false` for `5.9 ms` p50 live `Recall` (`100%` recall@10, `0 ms` live ML, `158/176` 4-split) or `verify_on_read = true` for **`166/176` (`94.32%`, beats 25k-line M19, `0` unsupported)** standalone blind accuracy across 100 languages. Real-engine `real_system1_multilingual_es_pt_supersedes_and_flags_conflicts_on_cpu` PASS (`24.43 ms` ES bg consolidate, `0.24 ms` live Recall, O(1) Portuguese conflict surfacing via language-agnostic `label_match`).
   - **English-only frontier-LLM host agents (smallest System-1 footprint):** `verifier-v3` + `verify_on_read = false` (`v3-async`, `3.7 ms` p50 live `Recall`, `100%` recall@10, `17.86 ms` background maintenance, `0 ms` live ML).
   - **Autonomous / strict-abstention English host agents (highest standalone accuracy — clears `>= 173/176` gate):** `verifier-v4` + `verify_on_read = true` (`v4-sync`, **`174/176 = 98.86%`** blind `m19-independent`, `0` unsupported, `13.2 ms` p50, `7.78 ms` 1-pair CPU).
   - **Ultra-constrained edge CPUs (`17.5 MB` RAM budget):** `verifier-tiny-v3` + `verify_on_read = false` (`tiny-v3-async`, `0.35 ms` background inference, `3.5 ms` p50 live `Recall`, `156/176` blind `m19-independent`).
