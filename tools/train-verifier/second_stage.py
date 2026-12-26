#!/usr/bin/env python3
"""Train a deeper 2nd-stage answerability checker (T-A678) as a LoRA adapter over
`ibm-granite/granite-embedding-97m-multilingual-r2` (the search model every server already loads).

Why a 2nd-stage adapter on Granite:
- Stage 1 (`verifier-v5-multilingual`) filters 16+ candidates down to 1–3 memories.
- Stage 2 re-reads only those 1–3 `(query, memory)` pairs through the 12-layer ModernBERT encoder
  with a small runtime LoRA adapter + multi-layer CLS readout (`AM2C` v1 binary, ~0.9 MiB).
- Zero extra base-model RAM; never mutates the shared embedding weights.
- Trained strictly on Apache-2.0 / commercially usable data (`tools/train-verifier/README.md`).
  Never reads any sealed blind test (`v22-blind*`, `tests/data/answerability`, persona histories).

Colab GPU quickstart (L4 / A100 bf16, or T4 fp16):
    pip install -q torch transformers safetensors blake3 datasets
    python tools/train-verifier/second_stage.py \
        --out artifacts/second_stage_granite_r2.bin \
        --device cuda --dtype auto --epochs 3 --batch 64 --rank 16

Optional Stage-1 hard-negative upweighting (pass a Stage-1 verifier dir):
    python tools/train-verifier/second_stage.py \
        --stage1 /path/to/verifier-v5-multilingual \
        --out artifacts/second_stage_granite_r2.bin

Local CPU smoke test (synthetic tiny model, <2s, no downloads):
    python tools/train-verifier/second_stage.py --smoke-test
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import random
import struct
import sys
import tempfile
import time
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

# Pinned `GRANITE_R2` constants from `crates/agent-memory-embed/src/manifest.rs`.
DEFAULT_MODEL = "ibm-granite/granite-embedding-97m-multilingual-r2"
DEFAULT_REVISION = "835ad14087e140460703cf0fae09f97d469d65c2"
GRANITE_R2_WEIGHTS_BLAKE3 = "c359dc278c8629c64f62073c112a7ac6eb2d2af01f45bddc683b5ff1470743ee"
GRANITE_R2_CLS_ID = 179_934
GRANITE_R2_SEP_ID = 179_938

# `AM2C` v1 binary constants (must stay in sync with `crates/agent-memory-embed/src/second_stage.rs`).
MAGIC = b"AM2C"
VERSION = 1
TARGET_WQKV = 1 << 0
TARGET_WO = 1 << 1
TARGET_WI = 1 << 2
TARGET_MLP_WO = 1 << 3
TARGET_MAP = {
    "wqkv": TARGET_WQKV,
    "wo": TARGET_WO,
    "wi": TARGET_WI,
    "mlp_wo": TARGET_MLP_WO,
}


def parse_targets(spec: str) -> int:
    mask = 0
    for name in spec.split(","):
        key = name.strip().lower()
        if not key:
            continue
        if key == "attn":
            mask |= TARGET_WQKV | TARGET_WO
        elif key == "all":
            mask |= TARGET_WQKV | TARGET_WO | TARGET_WI | TARGET_MLP_WO
        elif key in TARGET_MAP:
            mask |= TARGET_MAP[key]
        else:
            raise ValueError(f"unknown target {name!r}; expected attn, all, or comma list of {list(TARGET_MAP)}")
    if mask == 0:
        raise ValueError("targets must select at least one projection")
    return mask


class LoraLinear(nn.Module):
    """Wraps a frozen `nn.Linear` with `x @ A @ B * (alpha / rank)` (zero at init)."""

    def __init__(self, base: nn.Linear, rank: int, alpha: float, dropout: float):
        super().__init__()
        self.base = base
        self.in_features = base.in_features
        self.out_features = base.out_features
        self.rank = rank
        self.scale = alpha / float(rank)
        self.drop = nn.Dropout(dropout)
        self.a = nn.Parameter(torch.randn(self.in_features, rank) / math.sqrt(self.in_features))
        self.b = nn.Parameter(torch.zeros(rank, self.out_features))

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        base_out = self.base(x)
        delta = (self.drop(x).to(self.a.dtype) @ self.a @ self.b) * self.scale
        return base_out + delta.to(base_out.dtype)

    def exported_ab(self) -> tuple[torch.Tensor, torch.Tensor]:
        """Returns `(A, B * scale)` in CPU float32, matching Rust `out += (x @ A) @ B`."""
        return self.a.detach().float().cpu(), (self.b.detach().float().cpu() * self.scale)


class SecondStageModel(nn.Module):
    """Frozen ModernBERT (`granite-embedding-97m-multilingual-r2`) + runtime LoRA + CLS readout."""

    def __init__(
        self,
        encoder: nn.Module,
        first_layer: int,
        num_layers: int,
        rank: int,
        alpha: float,
        targets_mask: int,
        num_states: int,
        dropout: float = 0.1,
    ):
        super().__init__()
        self.encoder = encoder.requires_grad_(False)
        cfg = encoder.config
        self.hidden = cfg.hidden_size
        self.intermediate = cfg.intermediate_size
        self.total_layers = cfg.num_hidden_layers
        if first_layer + num_layers > self.total_layers:
            raise ValueError(f"layers {first_layer}..{first_layer + num_layers} exceed depth {self.total_layers}")
        if not (1 <= num_states <= self.total_layers):
            raise ValueError(f"num_states {num_states} outside 1..={self.total_layers}")
        self.first_layer = first_layer
        self.num_layers = num_layers
        self.rank = rank
        self.targets_mask = targets_mask
        self.num_states = num_states

        self.adapted: list[dict[str, LoraLinear]] = []
        for idx in range(first_layer, first_layer + num_layers):
            layer = self.encoder.layers[idx]
            slot: dict[str, LoraLinear] = {}
            if targets_mask & TARGET_WQKV:
                layer.attn.Wqkv = LoraLinear(layer.attn.Wqkv, rank, alpha, dropout)
                slot["wqkv"] = layer.attn.Wqkv
            if targets_mask & TARGET_WO:
                layer.attn.Wo = LoraLinear(layer.attn.Wo, rank, alpha, dropout)
                slot["wo"] = layer.attn.Wo
            if targets_mask & TARGET_WI:
                layer.mlp.Wi = LoraLinear(layer.mlp.Wi, rank, alpha, dropout)
                slot["wi"] = layer.mlp.Wi
            if targets_mask & TARGET_MLP_WO:
                layer.mlp.Wo = LoraLinear(layer.mlp.Wo, rank, alpha, dropout)
                slot["mlp_wo"] = layer.mlp.Wo
            self.adapted.append(slot)

        self.readout_drop = nn.Dropout(dropout)
        self.readout = nn.Linear(num_states * self.hidden, 1)
        nn.init.zeros_(self.readout.weight)
        nn.init.zeros_(self.readout.bias)

    def trainable_params(self) -> list[nn.Parameter]:
        return [p for p in self.parameters() if p.requires_grad]

    def forward(self, input_ids: torch.Tensor, attention_mask: torch.Tensor) -> torch.Tensor:
        out = self.encoder(input_ids=input_ids, attention_mask=attention_mask, output_hidden_states=True)
        # Guarantee exact parity with Rust `granite.rs`: last layer uses `final_norm(x)` (`last_hidden_state`),
        # preceding `num_states - 1` layers use their post-MLP residual hidden states, and each CLS state
        # receives parameter-free `F.layer_norm(..., eps=1e-5)` before concatenation.
        states = list(out.hidden_states[-self.num_states :])
        states[-1] = out.last_hidden_state
        cls_parts = [F.layer_norm(s[:, 0, :].float(), (self.hidden,), eps=1e-5) for s in states]
        feats = torch.cat(cls_parts, dim=-1)
        return self.readout(self.readout_drop(feats)).squeeze(-1)


def to_bf16_le_bytes(t: torch.Tensor) -> bytes:
    """Packs a float32 tensor as little-endian BF16 bytes (round-to-nearest-even)."""
    u16 = t.detach().float().contiguous().to(torch.bfloat16).view(torch.uint16).cpu().numpy()
    return np.asarray(u16, dtype="<u2").tobytes()


def export_am2c(
    model: SecondStageModel,
    out_path: Path,
    weights_blake3_hex: str,
    max_tokens: int,
    query_max_tokens: int,
) -> bytes:
    """Writes the exact `AM2C` v1 binary read by `crates/agent-memory-embed/src/second_stage.rs`."""
    digest = bytes.fromhex(weights_blake3_hex)
    if len(digest) != 32:
        raise ValueError(f"weights_blake3 must be 64 hex chars, got {len(weights_blake3_hex)}")
    header = struct.pack(
        "<4s11I32s",
        MAGIC,
        VERSION,
        model.hidden,
        model.intermediate,
        model.first_layer,
        model.num_layers,
        model.rank,
        model.targets_mask,
        model.num_states,
        max_tokens,
        query_max_tokens,
        0,  # reserved
        digest,
    )
    assert len(header) == 80
    chunks = [header]
    for slot in model.adapted:
        for name, bit in (
            ("wqkv", TARGET_WQKV),
            ("wo", TARGET_WO),
            ("wi", TARGET_WI),
            ("mlp_wo", TARGET_MLP_WO),
        ):
            if model.targets_mask & bit:
                a, b = slot[name].exported_ab()
                chunks.append(to_bf16_le_bytes(a))
                chunks.append(to_bf16_le_bytes(b))
    w = model.readout.weight.detach().float().cpu().reshape(-1).numpy()
    b = model.readout.bias.detach().float().cpu().reshape(-1).numpy()
    chunks.append(np.asarray(w, dtype="<f4").tobytes())
    chunks.append(np.asarray(b, dtype="<f4").tobytes())
    payload = b"".join(chunks)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(payload)
    return payload


def encode_pair_ids(
    tokenizer,
    query: str,
    memory: str,
    cls_id: int,
    sep_id: int,
    max_tokens: int,
    query_max_tokens: int,
) -> list[int]:
    """Builds `[CLS] q_ids [SEP] m_ids [SEP]` identically to Rust `GraniteEmbedder::score_second_stage`."""
    q_cap = max(1, min(query_max_tokens, max_tokens - 3))
    q_ids = tokenizer.encode(query, add_special_tokens=False)[:q_cap]
    m_cap = max(0, max_tokens - 3 - len(q_ids))
    m_ids = tokenizer.encode(memory, add_special_tokens=False)[:m_cap]
    return [cls_id, *q_ids, sep_id, *m_ids, sep_id]


def collate_ids(seqs: list[list[int]], pad_id: int, device: torch.device) -> tuple[torch.Tensor, torch.Tensor]:
    longest = max(len(s) for s in seqs)
    ids = torch.full((len(seqs), longest), pad_id, dtype=torch.long)
    mask = torch.zeros((len(seqs), longest), dtype=torch.long)
    for row, seq in enumerate(seqs):
        n = len(seq)
        ids[row, :n] = torch.tensor(seq, dtype=torch.long)
        mask[row, :n] = 1
    return ids.to(device), mask.to(device)


def resolve_device_and_dtype(device_arg: str, dtype_arg: str) -> tuple[torch.device, torch.dtype | None, bool]:
    """Returns `(device, autocast_dtype_or_None, use_grad_scaler)`."""
    if device_arg == "auto":
        if torch.cuda.is_available():
            device = torch.device("cuda")
        elif getattr(torch.backends, "mps", None) and torch.backends.mps.is_available():
            device = torch.device("mps")
        else:
            device = torch.device("cpu")
    else:
        device = torch.device(device_arg)

    if dtype_arg == "fp32":
        return device, None, False
    if dtype_arg == "bf16":
        return device, torch.bfloat16, False
    if dtype_arg == "fp16":
        return device, torch.float16, device.type == "cuda"

    # auto dtype selection
    if device.type == "cuda":
        if torch.cuda.is_bf16_supported():
            return device, torch.bfloat16, False
        return device, torch.float16, True
    if device.type == "cpu" and hasattr(torch.ops, "mkldnn") and torch.ops.mkldnn._is_mkldnn_bf16_supported():
        return device, torch.bfloat16, False
    return device, None, False


WHEN_TEMPLATES = {
    "en": ("When was {A}?", "What date was {A}?", "How long ago was {A}?", "What day was {A}?"),
    "es": ("¿Cuándo fue {A}?", "¿Qué día fue {A}?", "¿En qué fecha fue {A}?", "¿Hace cuánto fue {A}?"),
    "pt": ("Quando foi {A}?", "Que dia foi {A}?", "Em que data foi {A}?", "Há quanto tempo foi {A}?"),
}
WHEN_LEAD = ("when ", "cuando ", "quando ")


def dated_event_when_pairs(langs: list[str], copies: int, rng: random.Random) -> list[tuple[str, str, int]]:
    """Generates balanced 50/50 single-event temporal `(query, memory, label)` pairs from `events.txt`.

    Teaches Stage 2 that Recall's `[Event ... (YYYY-MM-DD) | Today YYYY-MM-DD]` prefix answers past
    `WHEN` questions about that event, whereas an undated copy or a dated *other* event does not.
    """
    import answerability as task

    by_lang: dict[str, list[tuple[str, list[str]]]] = {}
    for line in (task.HERE / "events.txt").read_text().splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        lang, stmt, names_raw = line.split(" | ")
        if lang not in langs or lang not in WHEN_TEMPLATES:
            continue
        phrases_list = [p.strip() for p in names_raw.split(";") if p.strip()]
        noun_phrases = [p for p in phrases_list if not p.lower().startswith(WHEN_LEAD)] or phrases_list
        by_lang.setdefault(lang, []).append((stmt.strip(), noun_phrases))

    out: list[tuple[str, str, int]] = []
    for lang, events in by_lang.items():
        if len(events) < 2:
            continue
        templates = WHEN_TEMPLATES[lang]
        for _ in range(copies):
            for idx, (stmt_a, noun_a) in enumerate(events):
                other_idx = rng.choice([j for j in range(len(events)) if j != idx])
                stmt_b, _ = events[other_idx]
                n = rng.choice(task.NAMES)
                fill = lambda s: s.replace("{N}", n)
                t1, t2 = rng.sample(templates, 2)
                q1 = fill(t1.replace("{A}", rng.choice(noun_a)))
                q2 = fill(t2.replace("{A}", rng.choice(noun_a)))
                a_text = fill(stmt_a)
                b_text = fill(stmt_b)
                out.append((q1, task.dated(a_text, rng), 1))
                out.append((q2, task.dated(a_text, rng), 1))
                out.append((q1, a_text, 0))
                out.append((q2, task.dated(b_text, rng), 0))
    return out


def build_training_pairs(
    langs: list[str],
    copies: float,
    with_open_data: bool,
    seed: int,
    reworded_extra: float = 1.0,
    across_extra: float = 0.5,
) -> list[tuple[str, str, int]]:
    """Collects Apache-2.0 / commercially clean `(query, memory, label)` pairs (`1 = answers`, `0 = absent`)."""
    import answerability as task
    import contrast
    from distill import phrases

    rng = random.Random(seed)
    raw: list[tuple[str, str, int]] = []

    # 1. Contrastive minimal pairs (memories, mentions, reworded, cross-lingual).
    for q, m, y in contrast.examples(langs, copies, rng):
        if y in (task.ABSENT, task.SUPPORTS):
            raw.append((q, m, 1 if y == task.SUPPORTS else 0))

    # 1b. Extra reworded & cross-lingual coverage so the 97M Granite adapter does not over-decline
    # paraphrases (`reworded-dev`) or cross-lingual bank queries (`banks across`) relative to Stage 1.
    if reworded_extra > 0.0:
        for name, share in (("reworded.txt", 3), ("reworded-auto.txt", 2)):
            extra_n = max(1, round(copies * reworded_extra * share))
            for q, m, y in contrast.reworded(task.HERE / name, langs, extra_n, rng):
                if y in (task.ABSENT, task.SUPPORTS):
                    raw.append((q, m, 1 if y == task.SUPPORTS else 0))
    if across_extra > 0.0 and len(langs) > 1:
        extra_apart = max(1, round(copies * across_extra))
        for (asked, stored), groups in contrast.across(task.HERE / "memories-across.txt", langs).items():
            if asked != stored:
                for q, m, y in contrast.contrasted(groups, extra_apart, rng, asked, stored):
                    if y in (task.ABSENT, task.SUPPORTS):
                        raw.append((q, m, 1 if y == task.SUPPORTS else 0))

    # 2. Handwritten answerability + siblings + cross-lingual items.
    items = [item for lang in langs for item in task.read_items(task.HERE / f"{lang}.txt")]
    copies_int = max(1, round(copies))
    for q, m, y in task.handwritten(items, task.NAMES, copies_int, rng):
        if y in (task.ABSENT, task.SUPPORTS):
            raw.append((q, m, 1 if y == task.SUPPORTS else 0))
    others = {lang: [q for item in items if item[0] == lang for q in item[3]] for lang in langs}
    for q, m, y in task.siblings(langs, task.NAMES, others, copies_int, rng):
        if y in (task.ABSENT, task.SUPPORTS):
            raw.append((q, m, 1 if y == task.SUPPORTS else 0))
    if len(langs) > 1:
        lang_set = set(langs)
        for (src_lang, dst_lang), group in task.translated(items).items():
            if src_lang in lang_set and dst_lang in lang_set:
                for q, m, y in task.handwritten(group, task.NAMES, copies_int, rng):
                    if y in (task.ABSENT, task.SUPPORTS):
                        raw.append((q, m, 1 if y == task.SUPPORTS else 0))
        for q, m, y in task.siblings_across(task.NAMES, copies_int, rng):
            if y in (task.ABSENT, task.SUPPORTS):
                raw.append((q, m, 1 if y == task.SUPPORTS else 0))

    # 3. Temporal event queries (`[Event ... | Today ...]`) and two-event comparisons.
    raw.extend(dated_event_when_pairs(langs, max(4, copies_int * 8), rng))
    events, _ = task.comparisons(langs, task.NAMES, max(4, copies_int * 8), rng)
    for q, m, y in events:
        if y in (task.ABSENT, task.SUPPORTS):
            raw.append((q, m, 1 if y == task.SUPPORTS else 0))

    # 4. Short keyword / phrase queries (`phrases.txt`), matching Stage-1 `start.py`.
    for q, m, y in phrases(langs, items, max(1_000, round(6_000 * copies)), rng):
        if y in (task.ABSENT, task.SUPPORTS):
            raw.append((q, m, 1 if y == task.SUPPORTS else 0))

    # 5. Synthetic Pool-A entity-bank QA calibration (multi-slot banks, provisional prefs, 2-hop negatives).
    try:
        import train as base

        if hasattr(base, "generate_entity_bank_qa_calibration"):
            for q, m, y in base.generate_entity_bank_qa_calibration(rng, max(1_000, round(6_000 * copies))):
                if y in (task.ABSENT, task.SUPPORTS):
                    raw.append((q, m, 1 if y == task.SUPPORTS else 0))
    except Exception as exc:
        print(f"[warn] skipping entity_bank_qa_calibration ({exc})", flush=True)

    # 6. Optional open news/story QA (QAMR Wikinews MIT + FairytaleQA Apache 2.0),
    # transformed via the same cut-answer / near-miss / renamed generators as `start.py`.
    if with_open_data:
        try:
            import open_data

            buckets = open_data.sources(langs)
            per_bucket = max(400, int(2_400 * copies / max(1, len(buckets))))
            for bucket in buckets:
                open_pairs = (
                    task.cut_answers(bucket, int(per_bucket * 0.65), rng)
                    + task.near_misses(bucket, int(per_bucket * 0.25), rng)
                    + task.renamed(bucket, int(per_bucket * 0.10), rng)
                )
                for q, m, y in open_pairs:
                    if y in (task.ABSENT, task.SUPPORTS):
                        raw.append((q, m, 1 if y == task.SUPPORTS else 0))
        except Exception as exc:
            print(f"[warn] skipping open_data ({exc}); continuing with local curated sets", flush=True)

    rng.shuffle(raw)
    return raw


def build_dev_checks(langs: list[str]) -> dict[str, list[tuple[str, str, int]]]:
    """Builds held-out dev sets (`dev.txt`, `mentions-dev.txt`, `reworded-dev.txt`, `phrases-dev.txt`).
    Never trained on; reports wrong answers and wrongly declined separately."""
    import answerability as task
    import contrast
    from distill import phrases

    checks: dict[str, list[tuple[str, str, int]]] = {}
    dev_items = [it for it in task.read_items(task.HERE / "dev.txt") if it[0] in langs]
    checks["dev"] = [
        (q, m, 1 if y == task.SUPPORTS else 0)
        for q, m, y in task.handwritten(dev_items, task.DEV_NAMES, 1, random.Random(5))
        if y in (task.ABSENT, task.SUPPORTS)
    ]
    checks["mentions"] = [
        (q, m, 1 if y == task.SUPPORTS else 0)
        for q, m, y in contrast.mentions(task.HERE / "mentions-dev.txt", langs, 2, random.Random(5))
        if y in (task.ABSENT, task.SUPPORTS)
    ]
    checks["reworded"] = [
        (q, m, 1 if y == task.SUPPORTS else 0)
        for q, m, y in contrast.reworded(task.HERE / "reworded-dev.txt", langs, 2, random.Random(5))
        if y in (task.ABSENT, task.SUPPORTS)
    ]
    checks["phrases"] = [
        (q, m, 1 if y == task.SUPPORTS else 0)
        for q, m, y in phrases(langs, dev_items, 900, random.Random(4), "phrases-dev.txt")
        if y in (task.ABSENT, task.SUPPORTS)
    ]
    return checks


def balance_sample_weights(
    rows: list[tuple[str, str, int]],
    weights: list[float],
    pos_weight_scale: float = 1.0,
) -> list[float]:
    """Normalizes positive and negative sample weights so `sum(w_pos) / sum(w_neg) == pos_weight_scale`
    and overall mean weight is `1.0`. Prevents hard-negative mining from shifting the effective prior
    and inflating `wrongly_declined` at the `p >= 0.5` boundary."""
    if len(rows) != len(weights):
        raise ValueError(f"rows ({len(rows)}) and weights ({len(weights)}) length mismatch")
    if pos_weight_scale <= 0.0:
        raise ValueError(f"pos_weight_scale must be > 0, got {pos_weight_scale}")
    pos_sum = sum(w for (_, _, y), w in zip(rows, weights) if y == 1)
    neg_sum = sum(w for (_, _, y), w in zip(rows, weights) if y == 0)
    if pos_sum <= 0.0 or neg_sum <= 0.0:
        return list(weights)
    # Target total weight = len(rows), split as pos_share / (1 - pos_share) = pos_weight_scale.
    total = float(len(rows))
    target_pos = total * (pos_weight_scale / (1.0 + pos_weight_scale))
    target_neg = total - target_pos
    pos_factor = target_pos / pos_sum
    neg_factor = target_neg / neg_sum
    return [w * (pos_factor if y == 1 else neg_factor) for (_, _, y), w in zip(rows, weights)]


@torch.no_grad()
def score_stage1_pairs(
    s1_model,
    tok,
    pairs: list[tuple[str, str]],
    device: torch.device,
    batch_size: int = 128,
) -> list[float]:
    """Scores `(query, memory)` pairs with Stage 1 and returns `P(SUPPORTS)` per pair."""
    import answerability as task

    out: list[float] = []
    for start in range(0, len(pairs), batch_size):
        chunk = pairs[start : start + batch_size]
        enc = tok(
            [q for q, _ in chunk],
            [m for _, m in chunk],
            padding=True,
            truncation=True,
            max_length=160,
            return_tensors="pt",
        ).to(device)
        out.extend(s1_model(**enc).logits.float().softmax(dim=-1)[:, task.SUPPORTS].cpu().tolist())
    return out


@torch.no_grad()
def mine_stage1_weights(
    stage1_dir: Path,
    rows: list[tuple[str, str, int]],
    device: torch.device,
    batch_size: int = 128,
    hard_neg_weight: float = 1.75,
    hard_pos_weight: float = 1.75,
    pos_weight_scale: float = 1.0,
    s1_bundle: tuple | None = None,
) -> list[float]:
    """Upweights both Stage-1 false positives (`y == 0 and p >= 0.25`) and borderline/hard positives
    (`y == 1 and p < 0.85`), then normalizes class weight sums via `balance_sample_weights` so the
    calibrated `p >= 0.5` boundary does not drift toward over-declining."""
    owns_model = s1_bundle is None
    if owns_model:
        from transformers import AutoTokenizer

        from thinned import load as load_thinned

        tok = AutoTokenizer.from_pretrained(str(stage1_dir))
        s1 = load_thinned(str(stage1_dir)).to(device).eval()
    else:
        tok, s1 = s1_bundle

    probs = score_stage1_pairs(s1, tok, [(q, m) for q, m, _ in rows], device, batch_size=batch_size)
    weights = [1.0] * len(rows)
    hard_negs = 0
    hard_pos = 0
    for idx, (p, (_, _, y)) in enumerate(zip(probs, rows)):
        if y == 0 and p >= 0.25:
            weights[idx] = hard_neg_weight
            hard_negs += 1
        elif y == 1 and p < 0.85:
            weights[idx] = hard_pos_weight
            hard_pos += 1
    if owns_model:
        del s1
        if device.type == "cuda":
            torch.cuda.empty_cache()
    balanced = balance_sample_weights(rows, weights, pos_weight_scale=pos_weight_scale)
    pos_total = sum(w for (_, _, y), w in zip(rows, balanced) if y == 1)
    neg_total = sum(w for (_, _, y), w in zip(rows, balanced) if y == 0)
    print(
        f"[stage1] mined {hard_negs} hard negs ({hard_neg_weight:.2f}x) & {hard_pos} hard pos ({hard_pos_weight:.2f}x) "
        f"of {len(rows)} pairs; balanced pos_prior={pos_total / max(1e-9, pos_total + neg_total):.3f}",
        flush=True,
    )
    return balanced


def summarize_dev_decisions(
    checks: dict[str, list[tuple[str, str, int]]],
    decisions: dict[str, list[bool]],
) -> dict[str, dict[str, int]]:
    """Aggregates boolean `(answers?)` decisions on `dev_checks` into wrong answers and wrongly declined."""
    summary: dict[str, dict[str, int]] = {}
    for name, rows in checks.items():
        if not rows:
            continue
        preds = decisions[name]
        if len(preds) != len(rows):
            raise ValueError(f"decision count mismatch for dev slice {name!r}: {len(preds)} != {len(rows)}")
        fp = fn = pos = neg = 0
        for pred, (_, _, y) in zip(preds, rows):
            if y == 0:
                neg += 1
                fp += int(bool(pred))
            else:
                pos += 1
                fn += int(not bool(pred))
        summary[name] = {
            "wrong_answers": fp,
            "unanswerable_total": neg,
            "wrongly_declined": fn,
            "answerable_total": pos,
        }
    return summary


def summarize_bank_decisions(
    bank_sets: dict[str, list],
    decisions: dict[str, list[bool]],
) -> dict[str, dict[str, int]]:
    """Aggregates boolean `(answers?)` decisions on `contrast.bank_checks(...)` into wrong answers and declined."""
    summary: dict[str, dict[str, int]] = {}
    for name, sets in bank_sets.items():
        takes = iter(decisions[name])
        out = dict.fromkeys(("answered", "absent", "declined", "answerable"), 0)
        for texts, asked in sets:
            for _, right in asked:
                got = {k for k in range(len(texts)) if next(takes)}
                out["answerable" if right else "absent"] += 1
                out["declined"] += int(bool(right and not (got & right)))
                out["answered"] += int(bool(got and not right))
        summary[name] = out
    return summary


def dev_selection_score(
    dev: dict[str, dict[str, int | float]],
    dev_banks: dict[str, dict[str, int | float]],
    fn_weight: float = 1.25,
) -> float:
    """Computes a lower-is-better macro error score strictly on held-out dev + dev_banks slices.

    Slightly upweights wrongly-declined (`fn_weight=1.25`) because in a Stage-1 -> Stage-2 cascade,
    Stage-2 false negatives add directly on top of Stage-1 misses while false positives are gated by both.
    """
    rates: list[float] = []
    denom = 1.0 + fn_weight
    for stats in dev.values():
        fp_rate = stats["wrong_answers"] / max(1, stats["unanswerable_total"])
        fn_rate = stats["wrongly_declined"] / max(1, stats["answerable_total"])
        rates.append((fp_rate + fn_weight * fn_rate) / denom)
    for stats in dev_banks.values():
        fp_rate = stats["answered"] / max(1, stats["absent"])
        fn_rate = stats["declined"] / max(1, stats["answerable"])
        rates.append((fp_rate + fn_weight * fn_rate) / denom)
    if not rates:
        return float("inf")
    return sum(rates) / len(rates)


def _safe_logit(p: float, eps: float = 1e-6) -> float:
    pc = min(max(float(p), eps), 1.0 - eps)
    return math.log(pc / (1.0 - pc))


def evaluate_stage1_stage2_dev_diagnostics(
    dev_checks: dict[str, list[tuple[str, str, int]]],
    bank_sets: dict[str, list],
    s1_dev_probs: dict[str, list[float]],
    s2_dev_probs: dict[str, list[float]],
    s1_bank_probs: dict[str, list[float]],
    s2_bank_probs: dict[str, list[float]],
) -> dict[str, object]:
    """Dev-only diagnostic comparing Stage 1 alone, Stage 2 alone, hard 0.50 cascade veto,
    asymmetric confident-absent Stage-2 vetoes, and Stage-1/Stage-2 log-odds fusion.

    Strictly uses dev + dev_banks probabilities; never reads any blind test set."""
    modes: dict[str, object] = {
        "stage1_only": lambda p1, _p2: p1 >= 0.5,
        "stage2_only": lambda _p1, p2: p2 >= 0.5,
        "cascade_hard_050": lambda p1, p2: p1 >= 0.5 and p2 >= 0.5,
        "cascade_veto_040": lambda p1, p2: p1 >= 0.5 and p2 >= 0.40,
        "cascade_veto_035": lambda p1, p2: p1 >= 0.5 and p2 >= 0.35,
        "cascade_veto_030": lambda p1, p2: p1 >= 0.5 and p2 >= 0.30,
        "cascade_veto_020": lambda p1, p2: p1 >= 0.5 and p2 >= 0.20,
        "fused_gated_w035": lambda p1, p2: p1 >= 0.5 and (0.35 * _safe_logit(p2) + 0.65 * _safe_logit(p1) >= 0.0),
        "fused_gated_w050": lambda p1, p2: p1 >= 0.5 and (0.50 * _safe_logit(p2) + 0.50 * _safe_logit(p1) >= 0.0),
        "fused_gated_w065": lambda p1, p2: p1 >= 0.5 and (0.65 * _safe_logit(p2) + 0.35 * _safe_logit(p1) >= 0.0),
        "fused_open_w050": lambda p1, p2: (0.50 * _safe_logit(p2) + 0.50 * _safe_logit(p1) >= 0.0),
    }
    report: dict[str, dict[str, object]] = {}
    best_gated_name = None
    best_gated_score = float("inf")
    for mode_name, rule in modes.items():
        dev_dec = {
            k: [rule(p1, p2) for p1, p2 in zip(s1_dev_probs[k], s2_dev_probs[k])]
            for k, rows in dev_checks.items()
            if rows
        }
        bank_dec = {
            k: [rule(p1, p2) for p1, p2 in zip(s1_bank_probs[k], s2_bank_probs[k])]
            for k in bank_sets
        }
        dev_sum = summarize_dev_decisions(dev_checks, dev_dec)
        bank_sum = summarize_bank_decisions(bank_sets, bank_dec)
        score = dev_selection_score(dev_sum, bank_sum)
        report[mode_name] = {
            "dev_score": round(score, 6),
            "dev": dev_sum,
            "dev_banks": bank_sum,
        }
        if mode_name.startswith(("cascade_", "fused_gated_")) and score < best_gated_score:
            best_gated_score = score
            best_gated_name = mode_name
    return {
        "best_gated_mode": best_gated_name,
        "best_gated_score": round(best_gated_score, 6) if best_gated_name is not None else None,
        "modes": report,
    }


@torch.no_grad()
def score_dev_banks_probs(
    model: SecondStageModel,
    tokenizer,
    bank_sets: dict[str, list],
    cls_id: int,
    sep_id: int,
    pad_id: int,
    max_tokens: int,
    query_max_tokens: int,
    device: torch.device,
    amp_dtype: torch.dtype | None,
    batch_size: int = 128,
) -> dict[str, list[float]]:
    """Computes Stage-2 `sigmoid(logit)` probabilities for every pair in `bank_sets`."""
    model.eval()
    probs_by_bank: dict[str, list[float]] = {}
    for name, sets in bank_sets.items():
        pairs = [(q, text) for texts, asked in sets for q, _ in asked for text in texts]
        probs: list[float] = []
        for start in range(0, len(pairs), batch_size):
            chunk = pairs[start : start + batch_size]
            seqs = [encode_pair_ids(tokenizer, q, m, cls_id, sep_id, max_tokens, query_max_tokens) for q, m in chunk]
            ids, mask = collate_ids(seqs, pad_id, device)
            with torch.autocast(device.type, dtype=amp_dtype, enabled=amp_dtype is not None):
                probs.extend(model(ids, mask).float().sigmoid().cpu().tolist())
        probs_by_bank[name] = probs
    return probs_by_bank


@torch.no_grad()
def evaluate_dev_banks(
    model: SecondStageModel,
    tokenizer,
    langs: list[str],
    cls_id: int,
    sep_id: int,
    pad_id: int,
    max_tokens: int,
    query_max_tokens: int,
    device: torch.device,
    amp_dtype: torch.dtype | None,
    batch_size: int = 128,
    bank_sets: dict[str, list] | None = None,
) -> dict[str, dict[str, int]]:
    """Evaluates held-out small banks (`banks-dev.txt`, `banks-dev-across.txt`) at `p >= 0.5`,
    reporting `answered` (wrong answers on absent) and `declined` (wrongly declined on answerable)."""
    import contrast

    sets = bank_sets if bank_sets is not None else contrast.bank_checks(len(langs) > 1)
    probs = score_dev_banks_probs(
        model, tokenizer, sets, cls_id, sep_id, pad_id, max_tokens, query_max_tokens, device, amp_dtype, batch_size
    )
    decisions = {name: [p >= 0.5 for p in ps] for name, ps in probs.items()}
    return summarize_bank_decisions(sets, decisions)


@torch.no_grad()
def score_dev_probs(
    model: SecondStageModel,
    tokenizer,
    checks: dict[str, list[tuple[str, str, int]]],
    cls_id: int,
    sep_id: int,
    pad_id: int,
    max_tokens: int,
    query_max_tokens: int,
    device: torch.device,
    amp_dtype: torch.dtype | None,
    batch_size: int = 128,
) -> dict[str, list[float]]:
    """Computes Stage-2 `sigmoid(logit)` probabilities for every pair in `checks`."""
    model.eval()
    probs_by_check: dict[str, list[float]] = {}
    for name, rows in checks.items():
        if not rows:
            continue
        probs: list[float] = []
        for start in range(0, len(rows), batch_size):
            chunk = rows[start : start + batch_size]
            seqs = [encode_pair_ids(tokenizer, q, m, cls_id, sep_id, max_tokens, query_max_tokens) for q, m, _ in chunk]
            ids, mask = collate_ids(seqs, pad_id, device)
            with torch.autocast(device.type, dtype=amp_dtype, enabled=amp_dtype is not None):
                probs.extend(model(ids, mask).float().sigmoid().cpu().tolist())
        probs_by_check[name] = probs
    return probs_by_check


@torch.no_grad()
def evaluate_dev(
    model: SecondStageModel,
    tokenizer,
    checks: dict[str, list[tuple[str, str, int]]],
    cls_id: int,
    sep_id: int,
    pad_id: int,
    max_tokens: int,
    query_max_tokens: int,
    device: torch.device,
    amp_dtype: torch.dtype | None,
    batch_size: int = 128,
) -> dict[str, dict[str, int]]:
    """Reports wrong answers (FP on unanswerable) and wrongly declined (FN on answerable) separately."""
    probs = score_dev_probs(
        model, tokenizer, checks, cls_id, sep_id, pad_id, max_tokens, query_max_tokens, device, amp_dtype, batch_size
    )
    decisions = {name: [p >= 0.5 for p in ps] for name, ps in probs.items()}
    return summarize_dev_decisions(checks, decisions)


def compute_weights_blake3(model_path_or_id: str, override: str | None) -> str:
    if override:
        return override
    candidate = Path(model_path_or_id) / "model.safetensors"
    if candidate.is_file():
        try:
            import blake3

            h = blake3.blake3()
            with candidate.open("rb") as f:
                while buf := f.read(1 << 20):
                    h.update(buf)
            return h.hexdigest()
        except ImportError:
            pass
    if model_path_or_id == DEFAULT_MODEL:
        return GRANITE_R2_WEIGHTS_BLAKE3
    raise ValueError("pass --weights-blake3 <64-hex> or install `blake3` when training from a local custom model")


def run_smoke_test() -> None:
    """Fast CPU self-test (<2s): verifies ModernBERT LoRA forward, backward, and AM2C binary layout."""
    from types import SimpleNamespace

    class TinyAttn(nn.Module):
        def __init__(self, h: int):
            super().__init__()
            self.Wqkv = nn.Linear(h, 3 * h, bias=False)
            self.Wo = nn.Linear(h, h, bias=False)

        def forward(self, x: torch.Tensor) -> torch.Tensor:
            q, k, v = self.Wqkv(x).chunk(3, dim=-1)
            scores = (q @ k.transpose(-1, -2)) / math.sqrt(q.shape[-1])
            return self.Wo(scores.softmax(dim=-1) @ v)

    class TinyMlp(nn.Module):
        def __init__(self, h: int, inter: int):
            super().__init__()
            self.Wi = nn.Linear(h, 2 * inter, bias=False)
            self.Wo = nn.Linear(inter, h, bias=False)

        def forward(self, x: torch.Tensor) -> torch.Tensor:
            a, g = self.Wi(x).chunk(2, dim=-1)
            return self.Wo(F.silu(a) * g)

    class TinyLayer(nn.Module):
        def __init__(self, h: int, inter: int):
            super().__init__()
            self.attn = TinyAttn(h)
            self.mlp = TinyMlp(h, inter)

        def forward(self, x: torch.Tensor) -> torch.Tensor:
            x = x + self.attn(x)
            return x + self.mlp(x)

    class TinyEncoder(nn.Module):
        def __init__(self, vocab: int = 32, h: int = 16, inter: int = 32, layers: int = 4):
            super().__init__()
            self.config = SimpleNamespace(hidden_size=h, intermediate_size=inter, num_hidden_layers=layers)
            self.emb = nn.Embedding(vocab, h)
            self.layers = nn.ModuleList([TinyLayer(h, inter) for _ in range(layers)])
            self.final_norm = nn.LayerNorm(h, elementwise_affine=True, bias=False)

        def forward(self, input_ids: torch.Tensor, attention_mask: torch.Tensor, output_hidden_states: bool = True):
            x = self.emb(input_ids)
            hs = [x]
            for layer in self.layers:
                x = layer(x)
                hs.append(x)
            return SimpleNamespace(last_hidden_state=self.final_norm(x), hidden_states=tuple(hs))

    torch.manual_seed(0)
    enc = TinyEncoder()
    model = SecondStageModel(enc, first_layer=1, num_layers=3, rank=4, alpha=8.0, targets_mask=TARGET_WQKV | TARGET_WO, num_states=2)
    ids = torch.tensor([[1, 4, 5, 2, 7, 8, 2], [1, 3, 2, 9, 10, 11, 2]])
    mask = torch.ones_like(ids)
    y = torch.tensor([1.0, 0.0])
    opt = torch.optim.AdamW(model.trainable_params(), lr=1e-2)
    for _ in range(3):
        opt.zero_grad()
        loss = F.binary_cross_entropy_with_logits(model(ids, mask), y)
        loss.backward()
        opt.step()

    fake_hash = hashlib.sha256(b"smoke").hexdigest()
    with tempfile.TemporaryDirectory() as td:
        tmp_out = Path(td) / "am2c_smoke_test.bin"
        payload = export_am2c(model, tmp_out, fake_hash, max_tokens=64, query_max_tokens=16)
    magic, ver, h, inter, fl, nl, r, tmask, ns, mt, qmt, res, digest = struct.unpack("<4s11I32s", payload[:80])
    assert (magic, ver, h, inter, fl, nl, r, tmask, ns, mt, qmt, res) == (MAGIC, VERSION, 16, 32, 1, 3, 4, 3, 2, 64, 16, 0)
    assert digest.hex() == fake_hash
    expected_lora_elems = 3 * ((16 * 4 + 4 * 48) + (16 * 4 + 4 * 16))
    expected_len = 80 + expected_lora_elems * 2 + (2 * 16 + 1) * 4
    assert len(payload) == expected_len, f"{len(payload)} != {expected_len}"
    print(f"SMOKE_TEST_OK: AM2C v1 ({len(payload)} bytes), loss={loss.item():.4f}", flush=True)


def main() -> None:
    ap = argparse.ArgumentParser(description="Train Granite-R2 2nd-stage answerability LoRA adapter (T-A678)")
    ap.add_argument("--smoke-test", action="store_true", help="Run a fast CPU synthetic self-test and exit")
    ap.add_argument("--base", default=DEFAULT_MODEL, help="Local Granite-R2 directory or HuggingFace model ID")
    ap.add_argument("--revision", default=DEFAULT_REVISION, help="HuggingFace revision when loading from Hub")
    ap.add_argument("--weights-blake3", default=None, help="64-hex blake3 of base model.safetensors")
    ap.add_argument("--stage1", type=Path, default=None, help="Optional Stage-1 verifier dir for hard-example mining")
    ap.add_argument("--hard-neg-weight", type=float, default=1.75, help="Loss weight on Stage-1 false positives")
    ap.add_argument("--hard-pos-weight", type=float, default=1.75, help="Loss weight on borderline/hard positives")
    ap.add_argument(
        "--pos-weight-scale",
        type=float,
        default=1.0,
        help="Target ratio sum(w_pos)/sum(w_neg) after class-weight balancing (1.0 = exact 50/50 prior)",
    )
    ap.add_argument("--out", type=Path, default=Path("second_stage_granite_r2.bin"), help="Output AM2C .bin path")
    ap.add_argument("--checkpoint", type=Path, default=None, help="Optional checkpoint .pt path for resume")
    ap.add_argument("--langs", default="en,es,pt", help="Comma-separated languages (default: en,es,pt)")
    ap.add_argument("--copies", type=float, default=1.0, help="Sampling multiplier for contrastive examples")
    ap.add_argument(
        "--reworded-extra",
        type=float,
        default=1.0,
        help="Extra sampling multiplier for reworded.txt / reworded-auto.txt pairs (default: 1.0)",
    )
    ap.add_argument(
        "--across-extra",
        type=float,
        default=0.5,
        help="Extra sampling multiplier for cross-lingual memories-across.txt pairs (default: 0.5)",
    )
    ap.add_argument("--no-open-data", action="store_true", help="Skip downloading Wikinews/FairytaleQA open data")
    ap.add_argument("--first-layer", type=int, default=0, help="First ModernBERT layer to adapt (0..11)")
    ap.add_argument("--num-layers", type=int, default=12, help="Number of adapted layers")
    ap.add_argument("--rank", type=int, default=16, help="LoRA rank")
    ap.add_argument("--alpha", type=float, default=32.0, help="LoRA scaling alpha")
    ap.add_argument("--targets", default="attn", help="Adapted projections: attn, all, or wqkv,wo,wi,mlp_wo")
    ap.add_argument("--num-states", type=int, default=3, help="Trailing layers' CLS states fed to readout")
    ap.add_argument("--max-tokens", type=int, default=256, help="Max combined [CLS] q [SEP] m [SEP] tokens")
    ap.add_argument("--query-max-tokens", type=int, default=64, help="Max query tokens before truncation")
    ap.add_argument("--epochs", type=int, default=3)
    ap.add_argument("--batch", type=int, default=64)
    ap.add_argument("--grad-accum", type=int, default=1)
    ap.add_argument("--lr", type=float, default=5e-4)
    ap.add_argument("--weight-decay", type=float, default=0.05)
    ap.add_argument("--dropout", type=float, default=0.1)
    ap.add_argument("--label-smooth", type=float, default=0.03)
    ap.add_argument("--seed", type=int, default=42)
    ap.add_argument("--device", default="auto", choices=["auto", "cuda", "mps", "cpu"])
    ap.add_argument("--dtype", default="auto", choices=["auto", "bf16", "fp16", "fp32"])
    ap.add_argument("--grad-checkpoint", action="store_true", help="Enable gradient checkpointing on encoder")
    ap.add_argument(
        "--no-select-best",
        action="store_true",
        help="Always export the last epoch instead of selecting the best epoch by dev_selection_score",
    )
    args = ap.parse_args()

    if args.smoke_test:
        run_smoke_test()
        return

    from transformers import AutoModel, AutoTokenizer, get_cosine_schedule_with_warmup

    torch.manual_seed(args.seed)
    random.seed(args.seed)
    np.random.seed(args.seed)

    device, amp_dtype, use_scaler = resolve_device_and_dtype(args.device, args.dtype)
    print(f"[init] device={device} amp_dtype={amp_dtype} grad_scaler={use_scaler}", flush=True)

    load_kwargs = {} if Path(args.base).is_dir() else {"revision": args.revision}
    weights_hash = compute_weights_blake3(args.base, args.weights_blake3)
    tokenizer = AutoTokenizer.from_pretrained(args.base, **load_kwargs)
    encoder = AutoModel.from_pretrained(args.base, **load_kwargs)
    if args.grad_checkpoint and hasattr(encoder, "gradient_checkpointing_enable"):
        encoder.gradient_checkpointing_enable(gradient_checkpointing_kwargs={"use_reentrant": False})
        if hasattr(encoder, "enable_input_require_grads"):
            encoder.enable_input_require_grads()

    cls_id = tokenizer.cls_token_id if tokenizer.cls_token_id is not None else GRANITE_R2_CLS_ID
    sep_id = tokenizer.sep_token_id if tokenizer.sep_token_id is not None else GRANITE_R2_SEP_ID
    pad_id = tokenizer.pad_token_id if tokenizer.pad_token_id is not None else encoder.config.pad_token_id

    targets_mask = parse_targets(args.targets)
    model = SecondStageModel(
        encoder,
        first_layer=args.first_layer,
        num_layers=args.num_layers,
        rank=args.rank,
        alpha=args.alpha,
        targets_mask=targets_mask,
        num_states=args.num_states,
        dropout=args.dropout,
    ).to(device)
    trainable = sum(p.numel() for p in model.trainable_params())
    print(f"[model] trainable_params={trainable:,} targets={args.targets} (mask={targets_mask})", flush=True)

    import contrast

    langs = [l.strip() for l in args.langs.split(",") if l.strip()]
    train_rows = build_training_pairs(
        langs,
        args.copies,
        not args.no_open_data,
        args.seed,
        reworded_extra=args.reworded_extra,
        across_extra=args.across_extra,
    )
    dev_checks = build_dev_checks(langs)
    dev_bank_sets = contrast.bank_checks(len(langs) > 1)
    print(f"[data] train_pairs={len(train_rows):,} dev_sets={ {k: len(v) for k, v in dev_checks.items()} }", flush=True)

    s1_dev_probs: dict[str, list[float]] | None = None
    s1_bank_probs: dict[str, list[float]] | None = None
    if args.stage1 is not None:
        from thinned import load as load_thinned

        s1_tok = AutoTokenizer.from_pretrained(str(args.stage1))
        s1_model = load_thinned(str(args.stage1)).to(device).eval()
        sample_weights = mine_stage1_weights(
            args.stage1,
            train_rows,
            device,
            hard_neg_weight=args.hard_neg_weight,
            hard_pos_weight=args.hard_pos_weight,
            pos_weight_scale=args.pos_weight_scale,
            s1_bundle=(s1_tok, s1_model),
        )
        s1_dev_probs = {
            name: score_stage1_pairs(s1_model, s1_tok, [(q, m) for q, m, _ in rows], device)
            for name, rows in dev_checks.items()
            if rows
        }
        s1_bank_probs = {
            name: score_stage1_pairs(
                s1_model,
                s1_tok,
                [(q, text) for texts, asked in sets for q, _ in asked for text in texts],
                device,
            )
            for name, sets in dev_bank_sets.items()
        }
        del s1_model, s1_tok
        if device.type == "cuda":
            torch.cuda.empty_cache()
        s1_dev_sum = summarize_dev_decisions(dev_checks, {k: [p >= 0.5 for p in ps] for k, ps in s1_dev_probs.items()})
        s1_bank_sum = summarize_bank_decisions(
            dev_bank_sets, {k: [p >= 0.5 for p in ps] for k, ps in s1_bank_probs.items()}
        )
        print(
            f"[stage1-dev] dev_score={dev_selection_score(s1_dev_sum, s1_bank_sum):.4f} "
            f"dev={json.dumps(s1_dev_sum)} dev_banks={json.dumps(s1_bank_sum)}",
            flush=True,
        )
    else:
        sample_weights = balance_sample_weights(
            train_rows, [1.0] * len(train_rows), pos_weight_scale=args.pos_weight_scale
        )
        pos_total = sum(w for (_, _, y), w in zip(train_rows, sample_weights) if y == 1)
        neg_total = sum(w for (_, _, y), w in zip(train_rows, sample_weights) if y == 0)
        print(
            f"[weights] balanced pos_prior={pos_total / max(1e-9, pos_total + neg_total):.3f} "
            f"(pos_weight_scale={args.pos_weight_scale:.2f})",
            flush=True,
        )

    optimizer = torch.optim.AdamW(model.trainable_params(), lr=args.lr, weight_decay=args.weight_decay)
    steps_per_epoch = math.ceil(len(train_rows) / (args.batch * args.grad_accum))
    total_steps = max(1, args.epochs * steps_per_epoch)
    scheduler = get_cosine_schedule_with_warmup(optimizer, max(1, total_steps // 10), total_steps)
    scaler = torch.amp.GradScaler("cuda", enabled=use_scaler)

    select_best = not args.no_select_best
    start_epoch = 0
    best_score = float("inf")
    best_epoch = 0
    best_dev: dict[str, dict[str, int]] = {}
    best_dev_banks: dict[str, dict[str, int]] = {}
    best_diag: dict[str, object] | None = None
    epoch_history: list[dict[str, object]] = []
    if args.checkpoint and args.checkpoint.is_file():
        ckpt = torch.load(args.checkpoint, map_location=device, weights_only=True)
        model.load_state_dict(ckpt["model"], strict=False)
        optimizer.load_state_dict(ckpt["optimizer"])
        scheduler.load_state_dict(ckpt["scheduler"])
        if use_scaler and "scaler" in ckpt:
            scaler.load_state_dict(ckpt["scaler"])
        start_epoch = ckpt["epoch"] + 1
        best_score = float(ckpt.get("best_score", float("inf")))
        best_epoch = int(ckpt.get("best_epoch", 0))
        best_dev = ckpt.get("best_dev", {})
        best_dev_banks = ckpt.get("best_dev_banks", {})
        best_diag = ckpt.get("best_diag")
        epoch_history = ckpt.get("epoch_history", [])
        print(
            f"[resume] resumed from {args.checkpoint} at epoch {start_epoch} "
            f"(best_epoch={best_epoch}, best_score={best_score:.4f})",
            flush=True,
        )

    t0 = time.time()
    order = list(range(len(train_rows)))
    rng = random.Random(args.seed + 1)
    last_dev: dict[str, dict[str, int]] = best_dev
    last_dev_banks: dict[str, dict[str, int]] = best_dev_banks
    total_micro_batches = math.ceil(len(order) / args.batch)
    for epoch in range(start_epoch, args.epochs):
        model.train()
        rng.shuffle(order)
        total_loss = 0.0
        n_batches = 0
        optimizer.zero_grad(set_to_none=True)
        for step_idx, start in enumerate(range(0, len(order), args.batch)):
            window_start = (step_idx // args.grad_accum) * args.grad_accum
            window_size = min(args.grad_accum, total_micro_batches - window_start)
            idxs = order[start : start + args.batch]
            seqs = [
                encode_pair_ids(tokenizer, train_rows[i][0], train_rows[i][1], cls_id, sep_id, args.max_tokens, args.query_max_tokens)
                for i in idxs
            ]
            ids, mask = collate_ids(seqs, pad_id, device)
            y = torch.tensor([float(train_rows[i][2]) for i in idxs], device=device)
            w = torch.tensor([sample_weights[i] for i in idxs], device=device)
            aim = y * (1.0 - 2.0 * args.label_smooth) + args.label_smooth
            with torch.autocast(device.type, dtype=amp_dtype, enabled=amp_dtype is not None):
                logits = model(ids, mask)
                raw_loss = (F.binary_cross_entropy_with_logits(logits, aim, reduction="none") * w).mean()
                loss = raw_loss / window_size
            scaler.scale(loss).backward()
            total_loss += raw_loss.item()
            n_batches += 1
            if (step_idx + 1) % args.grad_accum == 0 or start + args.batch >= len(order):
                scaler.unscale_(optimizer)
                torch.nn.utils.clip_grad_norm_(model.trainable_params(), 1.0)
                scale_before = scaler.get_scale() if use_scaler else 0.0
                scaler.step(optimizer)
                scaler.update()
                if not use_scaler or scaler.get_scale() >= scale_before:
                    scheduler.step()
                optimizer.zero_grad(set_to_none=True)

        s2_dev_probs = score_dev_probs(
            model, tokenizer, dev_checks, cls_id, sep_id, pad_id, args.max_tokens, args.query_max_tokens, device, amp_dtype
        )
        s2_bank_probs = score_dev_banks_probs(
            model, tokenizer, dev_bank_sets, cls_id, sep_id, pad_id, args.max_tokens, args.query_max_tokens, device, amp_dtype
        )
        last_dev = summarize_dev_decisions(dev_checks, {k: [p >= 0.5 for p in ps] for k, ps in s2_dev_probs.items()})
        last_dev_banks = summarize_bank_decisions(
            dev_bank_sets, {k: [p >= 0.5 for p in ps] for k, ps in s2_bank_probs.items()}
        )
        epoch_loss = total_loss / max(1, n_batches)
        epoch_score = dev_selection_score(last_dev, last_dev_banks)
        epoch_diag = None
        if s1_dev_probs is not None and s1_bank_probs is not None:
            epoch_diag = evaluate_stage1_stage2_dev_diagnostics(
                dev_checks, dev_bank_sets, s1_dev_probs, s2_dev_probs, s1_bank_probs, s2_bank_probs
            )
        print(
            f"[epoch {epoch + 1}/{args.epochs}] loss={epoch_loss:.4f} dev_score={epoch_score:.4f} "
            f"elapsed={time.time() - t0:.1f}s dev={json.dumps(last_dev)} dev_banks={json.dumps(last_dev_banks)}",
            flush=True,
        )
        if epoch_diag is not None:
            best_mode = epoch_diag["best_gated_mode"]
            modes = epoch_diag["modes"]
            hard_m = modes["cascade_hard_050"]
            best_m = modes[best_mode]
            print(
                f"[stage1+2 epoch {epoch + 1}] hard_050_score={hard_m['dev_score']:.4f} "
                f"best_gated={best_mode} ({best_m['dev_score']:.4f}) "
                f"best_dev={json.dumps(best_m['dev'])} best_banks={json.dumps(best_m['dev_banks'])}",
                flush=True,
            )
        hist_entry: dict[str, object] = {
            "epoch": epoch + 1,
            "train_loss": round(epoch_loss, 6),
            "dev_score": round(epoch_score, 6),
            "dev": last_dev,
            "dev_banks": last_dev_banks,
        }
        if epoch_diag is not None:
            hist_entry["cascade_hard_050_score"] = epoch_diag["modes"]["cascade_hard_050"]["dev_score"]
            hist_entry["best_gated_mode"] = epoch_diag["best_gated_mode"]
            hist_entry["best_gated_score"] = epoch_diag["best_gated_score"]
        epoch_history.append(hist_entry)

        if (not select_best) or (epoch_score < best_score):
            best_score = epoch_score
            best_epoch = epoch + 1
            best_dev = last_dev
            best_dev_banks = last_dev_banks
            best_diag = epoch_diag
            export_am2c(model, args.out, weights_hash, args.max_tokens, args.query_max_tokens)
            print(
                f"[export] wrote epoch {best_epoch} (dev_score={best_score:.4f}, select_best={select_best}) -> {args.out}",
                flush=True,
            )
        else:
            print(
                f"[keep] keeping epoch {best_epoch} (best_score={best_score:.4f} <= {epoch_score:.4f})",
                flush=True,
            )

        if args.checkpoint:
            args.checkpoint.parent.mkdir(parents=True, exist_ok=True)
            ckpt_payload = {
                "epoch": epoch,
                "best_score": best_score,
                "best_epoch": best_epoch,
                "best_dev": best_dev,
                "best_dev_banks": best_dev_banks,
                "best_diag": best_diag,
                "epoch_history": epoch_history,
                "model": {
                    k: v
                    for k, v in model.state_dict().items()
                    if "encoder." not in k or k.endswith((".a", ".b"))
                },
                "optimizer": optimizer.state_dict(),
                "scheduler": scheduler.state_dict(),
            }
            if use_scaler:
                ckpt_payload["scaler"] = scaler.state_dict()
            torch.save(ckpt_payload, args.checkpoint)

    meta_path = args.out.with_suffix(".json")
    meta_payload: dict[str, object] = {
        "base": args.base,
        "revision": args.revision,
        "weights_blake3": weights_hash,
        "targets": args.targets,
        "rank": args.rank,
        "alpha": args.alpha,
        "lr": args.lr,
        "epochs": args.epochs,
        "first_layer": args.first_layer,
        "num_layers": args.num_layers,
        "num_states": args.num_states,
        "max_tokens": args.max_tokens,
        "query_max_tokens": args.query_max_tokens,
        "hard_neg_weight": args.hard_neg_weight,
        "hard_pos_weight": args.hard_pos_weight,
        "pos_weight_scale": args.pos_weight_scale,
        "reworded_extra": args.reworded_extra,
        "across_extra": args.across_extra,
        "select_best": select_best,
        "selected_epoch": best_epoch,
        "best_dev_score": round(best_score, 6) if math.isfinite(best_score) else None,
        "dev": best_dev,
        "dev_banks": best_dev_banks,
        "last_dev": last_dev,
        "last_dev_banks": last_dev_banks,
        "epoch_history": epoch_history,
    }
    if best_diag is not None:
        meta_payload["stage1_stage2_dev_diagnostics"] = best_diag
    meta_path.write_text(json.dumps(meta_payload, indent=2) + "\n")
    print(
        f"[done] wrote {args.out} ({args.out.stat().st_size:,} bytes, epoch {best_epoch}/{args.epochs}) and {meta_path}",
        flush=True,
    )


if __name__ == "__main__":
    main()
