# Agent-Memory v2 · Dedicated Semantic Architecture & Self-Maintaining Virtual Memory

## 1. Why we are removing the 25,140-line rule-based Recall verifiers

Across M8–M19, `crates/agent-memory-core/src/read/recall/{decision,chronology}` grew to
**`25,140` lines of Rust** plus a `1.46 MB` static WordNet binary attempting to solve open-ended
English natural-language inference (NLI), anaphora, temporal clause parsing, and contradiction
detection with deterministic string rules.

Empirical evidence from M14–M19 proved this architecture does not scale:
- Retrieval is **not** the bottleneck: hybrid lexical + Granite 384 + graph retrieval already places
  the required records in the top 3 nearly 100% of the time (`99.5%` recall@12k on LongMemEval-S).
- Hand-written clause verifiers overfit disclosed cohorts (`2,280/2,288`, `99.65%`) while still
  breaking on unseen English syntax (`165/176` on sealed M19: `"At what distance..."`,
  `"Which came first on <Scope>,..."`, cross-clause `"its"`, semicolon lead-in ellipsis).
- Keeping 25,000 lines of English grammar parsers inside `agent-memory-core` creates massive
  maintenance drag without giving the agent a self-maintaining memory.

## 2. Clean Architectural Boundary: Deterministic Policy vs. Neural Semantics

| Layer | Responsibility | Implementation |
| --- | --- | --- |
| **Hard Invariants (Deterministic Rust in `agent-memory-core`)** | Privacy, person erasure (`Forget`), trust ceilings (`External` never promoted), bi-temporal snapshots (`as_of` / `known_at_revision`), entity resolution & scoping, mandatory rule delivery, prompt-injection fencing, atomic packing within token budget, exact UTC calendar-day arithmetic on `valid_from` | `agent-memory-core` (`~450` lines in `read/recall/decision/`, zero ML/regex deps) |
| **Tier 1 · CPU-Only Semantic Verifier (`ports::Verifier`)** | Open-vocabulary entailment (`supports` vs `absent`), factual contradiction (`contradicts`), related-but-unverified context (`context_only`), scope-distinct ambiguity | Pure-Rust CPU SIMD (`NEON`/`AVX2`/`AVX-512`, `Bf16Pairs` + ragged-batch GEMM in `agent-memory-embed/src/verifier.rs`): **22M `MiniLM-L6-H384`** for async background consolidation & strict verification, plus **4.4M `BERT-Tiny L2-H128`** ultra-low-latency CPU option |
| **Tier 2 · Async Self-Maintaining Memory Curator (`ports::MemoryCurator` + `pipeline/consolidate.rs`)** | Continuous subconscious ingestion & graph maintenance: extract structured facts/events/preferences, **async background `LinkType::Contradicts` / `LinkType::Supports` & supersession**, sleep consolidation, organic relationship & emergent identity evolution | Runs **100% asynchronously off-transaction** in `pipeline/consolidate.rs` (`write/reconcile.rs`) — never blocks `Capture`, `Remember` (`< 1 ms`), or `Recall` (`verify_on_read = false` = `0 ms` live ML overhead with `O(1)` pre-computed conflict surfacing) |

## 3. Tier 1 · Dedicated 22M `agent-memory-verifier-v1` Model

Instead of using off-the-shelf declarative MNLI models (which miscalibrate on interrogative
questions vs. near-miss passages), we fine-tune **`cross-encoder/ms-marco-MiniLM-L6-v2`**
(`22M` params, `6` layers × `384` hidden, Apache-2.0 — already pretrained on 500k+ MS-MARCO
`(question, passage)` relevance pairs) into a **4-class Memory Semantic Verifier**:

| Class | Meaning | Recall Action |
| --- | --- | --- |
| `0: absent` | Passage does not answer the query (or misses the requested attribute/person/scope) | Withhold (preserve `0` unsupported returns) |
| `1: supports` | Passage directly answers or supplies a required hop/endpoint for the query | Include as grounded evidence (`answerable`; `ambiguous` if 2 distinct scoped answers; `Pair` if 2 dated events) |
| `2: contradicts` | Two passages assert incompatible claims for the same subject/slot/event | Pack both atomically with `answer_status = "conflict"` |
| `3: context_only` | Passage is related background discussion, not direct proof | Return only when conversational context is requested, marked `conversation_context_only` |

### Zero-Leakage Training Corpus (`tools/train-verifier/`)
Trained exclusively on **public + general synthetic data** (zero persona benchmark text):
1. **SQuAD 2.0 (`rajpurkar/squad_v2`)**: Real English `(question, context)` answerable (`supports`)
   and adversarial near-miss unanswerable (`absent`) pairs — directly teaches the exact
   near-miss abstention boundary.
2. **MultiNLI (`nyu-mll/multi_nli`)**: Real English `(premise, hypothesis)` contradiction
   (`contradicts`), entailment (`supports`), and neutral (`absent`/`context_only`) pairs —
   directly teaches open-vocabulary factual contradiction and semantic equivalence.
3. **General Synthetic Memory Relations**: Programmatically generated domain-general patterns
   covering bi-temporal revisions, circumstance-bound preferences (`before`/`after`/`while`/`unless`),
   multi-hop entity bridges, attributed conflicting reports, temporal event ordering/intervals,
   and first-person offer corroboration — using a completely disjoint vocabulary.

### Pure-Rust CPU-Only Inference & Async-First Execution (`agent-memory-embed/src/verifier.rs`)
- Exact `BertForSequenceClassification` (`num_labels = 4`) architecture — zero GPU, zero Python,
  zero ONNX, zero new Rust crates (`Cargo.lock` unchanged, light CLI `1.45 MB` untouched).
- **Async-First Execution (`recall.verify_on_read = false` / `AGENT_MEMORY_VERIFY_ON_READ=0`):**
  The background `Consolidate` pipeline (`pipeline/consolidate.rs`) runs `Verifier` + `MemoryCurator`
  **outside any write transaction**, pre-computing bidirectional `LinkType::Contradicts` and
  `LinkType::Supports` edges so live `Recall` detects contradictions in **`O(1)` microseconds**
  with **`0 ms`** live ML overhead.
- **CPU SIMD Ragged-Batch BF16 Optimization:** Packs layer weights as `Bf16Pairs` (50% lower RAM
  & DRAM bandwidth) and concatenates all candidate pairs into one unpadded ragged activation batch
  so weights stream once per layer instead of once per pair, with final-layer CLS-only Q pruning
  and deterministic Rust relative-day formatting (`today`/`yesterday`/`N days ago`).
- **Two CPU Model Sizes:** 22M `MiniLM-L6-H384` (`verifier-v1`, highest accuracy for async
  consolidation & strict verification) and 4.4M `BERT-Tiny L2-H128` (`verifier-tiny-v1`, ~30× fewer
  FLOPs for `< 2–4 ms` live CPU gating), strictly guarded by `verifier_budget_ms`.

## 4. Tier 2 · Self-Maintaining Memory Storage (`ports::MemoryCurator`)

To transform `agent-memory` from passive storage into a living virtual memory (knowing who it is,
how it should behave, relationships with people/agents, live projects, and procedures — updated
both consciously and subconsciously):

1. **Structured `CuratorAction` protocol in `agent-memory-core/src/ports.rs`:**
   - `Add { kind, text, triple, event_date, scope, about, salience }`
   - `Supersede { target_ref, new_text, triple, reason }` — revises outdated facts/preferences at write time
   - `FlagConflict { ref_a, ref_b, slot, summary }` — records an explicit `CONFLICTS_WITH` graph edge at write time so `Recall` detects disagreements in `O(1)`
   - `UpdateRelationship { counterpart, summary, trust_delta }` — evolves relationship core memories organically
   - `ProposeIdentity { facet, text, lineage_refs }` — feeds probationary core memories into the self-model under drift budgets and rule-precedence checks
   - `UpsertProcedure { trigger, title, steps, preconditions }` — maintains procedural "how things work" playbooks
2. **Deterministic Enforcement in `agent-memory-core/src/write/reconcile.rs`:**
   - Every curator action passes through hard core invariants: no external/untrusted promotion,
     no rule creation from extraction, mandatory quote/lineage verification, drift-budget capping
     for emergent identity, and transactional supersession/conflict-edge persistence.
3. **Training Path for the Dedicated Local Curator SLM (`0.6B–1.7B` LoRA):**
   - Fine-tune a small open-weight instruction model (e.g., `Qwen3-0.6B` / `Qwen2.5-1.5B-Instruct`)
     via `mlx-lm` / LoRA on synthetic multi-turn memory reconciliation trajectories emitting strict
     `CuratorAction` JSON. Runs asynchronously in the background worker so `Capture` stays `< 15 ms`.
