# Tier 2 Self-Maintaining Memory Curator SLM · Training & Quantization Guide

Trains a dedicated async background `ports::MemoryCurator` model (`Qwen2.5-0.5B-Instruct` or `Qwen3-0.6B` / `1.7B`) that emits strict `{"actions":[...]}` JSON matching `crates/agent-memory-core/src/write/curator_protocol.rs` byte-for-byte.

- **Zero data leakage:** `dataset.py` enforces strictly disjoint Pool A (`train`) and Pool B (`eval`) vocabularies and contains zero text from `crates/agent-memory-testkit/src/persona/` or `docs/plans/persona/`.
- **Multilingual by default:** Default checkpoints keep the full `151,936`-token multilingual Qwen vocabulary (29+ languages) so deployments work across languages without swapping tokenizers.

---

## 1. Train Locally on Apple Silicon (`mlx-lm`, ~8–10 min for 0.5B)

```bash
uv venv /tmp/am-v2-curator-venv --python 3.12
uv pip install --python /tmp/am-v2-curator-venv/bin/python mlx mlx-lm transformers safetensors

/tmp/am-v2-curator-venv/bin/python -u tools/train-curator/train_mlx.py \
  --base-model Qwen/Qwen2.5-0.5B-Instruct \
  --out-dir ~/.cache/agent-memory/models/curator-0.5b-v1-hf \
  --train-size 6000 --eval-size 600 --iters 450 --batch-size 2 --grad-accum 1 --num-layers 16 --lr 5e-5
```

> **Note:** `mlx-lm` defaults to LoRA `scale=20.0`, so `lr=5e-5` is calibrated for stable convergence (`val_loss ~0.02`).

## 2. Train Larger Checkpoints on Google Colab GPU (T4 / L4 / A100)

Open `tools/train-curator/train_colab.ipynb` in Google Colab (works out of the box with `Qwen/Qwen2.5-0.5B-Instruct`, `Qwen/Qwen2.5-1.5B-Instruct`, `Qwen/Qwen3-0.6B`, and `Qwen/Qwen3-1.7B`), download the merged HuggingFace directory (`model.safetensors`, `config.json`, `tokenizer.json`), and quantize locally with Step 3 below.

## 3. Quantize to Pure-Rust CPU GGUF (Zero `llama.cpp` Required)

`agent-memory-embed` includes a pure-Rust `#![forbid(unsafe_code)]` safetensors-to-GGUF quantizer powered by `candle-core::quantized` (supports both `Qwen2.5` and `Qwen3` QK-Norm):

```bash
AGENT_MEMORY_CURATOR_HF_DIR=~/.cache/agent-memory/models/curator-0.5b-v1-hf/fused \
AGENT_MEMORY_CURATOR_OUT_GGUF=~/.cache/agent-memory/models/curator-0.5b-v1/model.gguf \
cargo test --release -p agent-memory-embed --test curator_gguf quantize_curator_hf_to_gguf -- --ignored --nocapture
```

Optional overrides:
- `AGENT_MEMORY_CURATOR_LAYER_DTYPE=q4_0|q8_0|q4_k` (default `q4_0` — repacked NEON/AVX kernels, works on all Qwen2.5 & Qwen3 dims).
- `AGENT_MEMORY_CURATOR_EMBED_DTYPE=q8_0|q4_0` (default `q8_0` for razor-sharp logits; set `q4_0` to trim ~68 MiB).

---

## 4. Saved Optional Edge Recipe · Language-Scoped Slim Curator (`~215 MB`)

Use this optional recipe **only** for single-language / tight-RAM edge deployments when full 29-language coverage is not needed (keep the full `151,936`-token vocabulary for multilingual deployments):

1. **Collect target-language token set:** Tokenize a representative corpus of the target language(s) + all ASCII/JSON punctuation + all ChatML special tokens (`<|im_start|>`, `<|im_end|>`, `<|endoftext|>`) to select the top `24,576`–`32,768` token IDs (must be a multiple of `32` for `Q4_0`/`Q8_0`).
2. **Slice `model.embed_tokens.weight` (and `lm_head.weight` if untied):** Re-index rows `[old_vocab, hidden] -> [new_vocab, hidden]`, remap `tokenizer.json` vocab + BPE merges + special token IDs, and update `vocab_size` in `config.json`.
   - Shrinks the tied embedding/LM-head table from `136M` params (`144 MB` Q8_0) to `~22M` params (`~23 MB` Q8_0 / `~12 MB` Q4_0), cutting total GGUF size from **`~345 MB` → `~215 MB`** and speeding up per-token `lm_head` CPU projection by **~5×**.
3. **Recovery fine-tune:** Run a short `150–250` iter LoRA pass over the pruned model on `train_mlx.py` or `train_colab.ipynb` to verify zero loss in JSON validity or Macro-F1, then quantize via Step 3.
4. **(Optional) System-1 Decision Distillation (Laya-style):** Distill a 5-class non-autoregressive decision head (`unrelated`, `supports`, `supersedes`, `contradicts`, `context_only` + routing gates) into `agent-memory-embed`'s `4.4M`/`22M` CPU encoder (`0.38–9.5 ms`) so background `consolidate.rs` handles routine supersessions/conflicts at System-1 speed and only wakes the generative Curator SLM for text synthesis (`UpsertProcedure`, `UpdateRelationship`, `ProposeIdentity`, raw episode distillation).
