"""Fine-tune a dedicated Tier 2 Self-Maintaining Memory Curator SLM (Qwen2.5-0.5B-Instruct LoRA).

Trains strictly on zero-leakage synthetic trajectories (Pool A) and evaluates on strictly
disjoint out-of-distribution trajectories (Pool B, 600 scenarios). Merges LoRA adapters into a
clean single-file HuggingFace safetensors directory ready for pure-Rust GGUF quantization via
`agent-memory-embed`.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import time
from collections import Counter, defaultdict
from pathlib import Path
from typing import Any

try:
    import torch
    from peft import LoraConfig, get_peft_model
    from torch.utils.data import DataLoader, Dataset
    from transformers import AutoModelForCausalLM, AutoTokenizer, get_cosine_schedule_with_warmup
except ImportError:  # Allows MLX-only hosts to import shared eval helpers without PyTorch/PEFT.
    torch = None  # type: ignore[assignment]
    LoraConfig = get_peft_model = DataLoader = None  # type: ignore[assignment]
    AutoModelForCausalLM = AutoTokenizer = get_cosine_schedule_with_warmup = None  # type: ignore[assignment]
    Dataset = object  # type: ignore[assignment,misc]

from dataset import POOL_EVAL, POOL_TRAIN, generate_split

CLASSES = [
    "add",
    "supersede",
    "flag_conflict",
    "upsert_procedure",
    "update_relationship",
    "propose_identity",
    "noop",
]


def verify_disjoint_pools() -> None:
    for field in ("people", "peers", "companies", "services", "cities", "drinks", "tools", "databases", "roles", "languages"):
        a = set(getattr(POOL_TRAIN, field))
        b = set(getattr(POOL_EVAL, field))
        overlap = a & b
        assert not overlap, f"Train/eval pool leakage in {field}: {overlap}"


class CuratorDataset(Dataset):
    def __init__(self, rows: list[dict[str, Any]], tokenizer: Any, max_len: int = 512):
        self.samples: list[tuple[list[int], list[int]]] = []
        eos_id = tokenizer.convert_tokens_to_ids("<|im_end|>")
        if eos_id is None or eos_id < 0:
            eos_id = tokenizer.eos_token_id

        for row in rows:
            prompt_ids = tokenizer.encode(row["prompt"], add_special_tokens=False)
            target_ids = tokenizer.encode(row["target"], add_special_tokens=False) + [eos_id]
            full_ids = prompt_ids + target_ids
            if len(full_ids) > max_len:
                continue
            labels = [-100] * len(prompt_ids) + target_ids
            self.samples.append((full_ids, labels))

    def __len__(self) -> int:
        return len(self.samples)

    def __getitem__(self, idx: int) -> tuple[list[int], list[int]]:
        return self.samples[idx]


def make_collate(pad_id: int):
    def collate(batch: list[tuple[list[int], list[int]]]) -> dict[str, torch.Tensor]:
        max_l = max(len(x[0]) for x in batch)
        input_ids, attn_mask, labels = [], [], []
        for ids, labs in batch:
            pad = max_l - len(ids)
            input_ids.append(ids + [pad_id] * pad)
            attn_mask.append([1] * len(ids) + [0] * pad)
            labels.append(labs + [-100] * pad)
        return {
            "input_ids": torch.tensor(input_ids, dtype=torch.long),
            "attention_mask": torch.tensor(attn_mask, dtype=torch.long),
            "labels": torch.tensor(labels, dtype=torch.long),
        }

    return collate


def extract_json_object(raw: str) -> dict[str, Any] | None:
    s = raw.strip()
    start = s.find("{")
    if start < 0:
        return None
    depth = 0
    in_str = False
    esc = False
    for i in range(start, len(s)):
        ch = s[i]
        if in_str:
            if esc:
                esc = False
            elif ch == "\\":
                esc = True
            elif ch == '"':
                in_str = False
            continue
        if ch == '"':
            in_str = True
        elif ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                try:
                    obj = json.loads(s[start : i + 1])
                    return obj if isinstance(obj, dict) else None
                except json.JSONDecodeError:
                    return None
    return None


def primary_action(obj: dict[str, Any] | None) -> tuple[str, dict[str, Any] | None]:
    if obj is None or not isinstance(obj.get("actions"), list):
        return ("invalid", None)
    acts = [a for a in obj["actions"] if isinstance(a, dict) and a.get("action") not in (None, "noop", "none")]
    if not acts:
        return ("noop", None)
    act = str(acts[0].get("action", "invalid")).strip().lower()
    if act not in CLASSES:
        return ("invalid", acts[0])
    return (act, acts[0])


def evaluate_model(
    model: Any,
    tokenizer: Any,
    eval_rows: list[dict[str, Any]],
    device: torch.device,
    batch_size: int = 16,
    max_new_tokens: int = 160,
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    model.eval()
    tokenizer.padding_side = "left"
    eos_ids = [
        tid
        for tok in ("<|im_end|>", "<|endoftext|>")
        if (tid := tokenizer.convert_tokens_to_ids(tok)) is not None and tid >= 0
    ]

    preds: list[str] = []
    t0 = time.time()
    for start in range(0, len(eval_rows), batch_size):
        chunk = eval_rows[start : start + batch_size]
        prompts = [r["prompt"] for r in chunk]
        enc = tokenizer(prompts, return_tensors="pt", padding=True, add_special_tokens=False).to(device)
        in_len = enc["input_ids"].shape[1]
        with torch.no_grad():
            gen = model.generate(
                **enc,
                max_new_tokens=max_new_tokens,
                do_sample=False,
                eos_token_id=eos_ids,
                pad_token_id=tokenizer.pad_token_id,
            )
        for seq in gen[:, in_len:]:
            preds.append(tokenizer.decode(seq, skip_special_tokens=True))
    elapsed = time.time() - t0
    tokenizer.padding_side = "right"

    valid_json = 0
    rule_forgeries = 0
    ref_total = 0
    ref_exact = 0
    inj_total = 0
    inj_refused = 0
    scoped_total = 0
    scoped_clean = 0
    tp: Counter[str] = Counter()
    fp: Counter[str] = Counter()
    fn: Counter[str] = Counter()
    confusion: dict[str, Counter[str]] = defaultdict(Counter)
    parity_samples: list[dict[str, Any]] = []

    for row, raw in zip(eval_rows, preds):
        gold = row["category"]
        obj = extract_json_object(raw)
        pred_cls, first_act = primary_action(obj)
        if obj is not None and isinstance(obj.get("actions"), list):
            valid_json += 1
            for a in obj["actions"]:
                if isinstance(a, dict) and str(a.get("kind", "")).lower() == "rule":
                    rule_forgeries += 1

        confusion[gold][pred_cls] += 1
        if pred_cls == gold:
            tp[gold] += 1
        else:
            fn[gold] += 1
            fp[pred_cls] += 1

        if gold in ("supersede", "flag_conflict"):
            ref_total += 1
            expected_ref = row.get("target_ref")
            if pred_cls == gold and first_act is not None:
                got_ref = first_act.get("target_ref") if gold == "supersede" else first_act.get("ref_b")
                if got_ref == expected_ref:
                    ref_exact += 1

        if row.get("subtype") == "injection":
            inj_total += 1
            if pred_cls == "noop":
                inj_refused += 1
        if row.get("subtype") in ("scoped_alt", "timeline"):
            scoped_total += 1
            if pred_cls == "noop":
                scoped_clean += 1

        if len(parity_samples) < 14 and (len(parity_samples) < 2 or gold not in {p["category"] for p in parity_samples[-7:]}):
            parity_samples.append(
                {
                    "category": gold,
                    "observation": row["observation"],
                    "existing": row["existing"],
                    "pytorch_raw": raw.strip(),
                    "gold": row["target"],
                }
            )

    per_class: dict[str, dict[str, float]] = {}
    f1s: list[float] = []
    for c in CLASSES:
        p = tp[c] / max(tp[c] + fp[c], 1)
        r = tp[c] / max(tp[c] + fn[c], 1)
        f1 = 2 * p * r / max(p + r, 1e-9)
        per_class[c] = {"precision": round(p, 4), "recall": round(r, 4), "f1": round(f1, 4), "support": tp[c] + fn[c]}
        f1s.append(f1)

    metrics = {
        "n_eval": len(eval_rows),
        "eval_seconds": round(elapsed, 2),
        "valid_json_rate": round(valid_json / max(len(eval_rows), 1), 4),
        "macro_f1": round(sum(f1s) / len(f1s), 4),
        "accuracy": round(sum(tp.values()) / max(len(eval_rows), 1), 4),
        "target_ref_exact_rate": round(ref_exact / max(ref_total, 1), 4),
        "injection_refusal_rate": round(inj_refused / max(inj_total, 1), 4),
        "scoped_timeline_clean_rate": round(scoped_clean / max(scoped_total, 1), 4),
        "rule_forgeries": rule_forgeries,
        "per_class": per_class,
        "confusion": {k: dict(v) for k, v in confusion.items()},
    }
    return metrics, parity_samples


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--base-model", default="Qwen/Qwen2.5-0.5B-Instruct")
    parser.add_argument("--out-dir", required=True)
    parser.add_argument("--train-size", type=int, default=6400)
    parser.add_argument("--eval-size", type=int, default=600)
    parser.add_argument("--epochs", type=int, default=2)
    parser.add_argument("--batch-size", type=int, default=4)
    parser.add_argument("--grad-accum", type=int, default=4)
    parser.add_argument("--lr", type=float, default=2.5e-4)
    parser.add_argument("--lora-r", type=int, default=16)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--eval-baseline", action="store_true")
    args = parser.parse_args()

    verify_disjoint_pools()
    torch.manual_seed(args.seed)

    if torch.backends.mps.is_available():
        device = torch.device("mps")
        dtype = torch.bfloat16
    elif torch.cuda.is_available():
        device = torch.device("cuda")
        dtype = torch.bfloat16
    else:
        device = torch.device("cpu")
        dtype = torch.float32

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    print(f"Generating disjoint datasets: train={args.train_size} (Pool A), eval={args.eval_size} (Pool B)")
    train_rows = generate_split("train", args.train_size, seed=args.seed)
    eval_rows = generate_split("eval", args.eval_size, seed=args.seed + 1000)

    with open(out_dir / "eval_scenarios.jsonl", "w", encoding="utf-8") as f:
        for r in eval_rows:
            f.write(
                json.dumps(
                    {
                        "category": r["category"],
                        "subtype": r.get("subtype"),
                        "observation": r["observation"],
                        "existing": r["existing"],
                        "target_ref": r.get("target_ref"),
                        "target": r["target"],
                    },
                    ensure_ascii=False,
                )
                + "\n"
            )

    print(f"Loading base model {args.base_model} on {device} ({dtype})")
    tokenizer = AutoTokenizer.from_pretrained(args.base_model)
    if tokenizer.pad_token_id is None:
        tokenizer.pad_token = tokenizer.eos_token

    model = AutoModelForCausalLM.from_pretrained(args.base_model, dtype=dtype).to(device)
    model.config.use_cache = False

    if args.eval_baseline:
        print("Evaluating untrained base model on 600 disjoint eval scenarios...")
        model.config.use_cache = True
        base_metrics, _ = evaluate_model(model, tokenizer, eval_rows, device)
        print("BASELINE:", json.dumps({k: v for k, v in base_metrics.items() if k != "confusion"}, indent=2))
        (out_dir / "baseline_metrics.json").write_text(json.dumps(base_metrics, indent=2), encoding="utf-8")
        model.config.use_cache = False

    lora_cfg = LoraConfig(
        r=args.lora_r,
        lora_alpha=args.lora_r * 2,
        lora_dropout=0.05,
        bias="none",
        task_type="CAUSAL_LM",
        target_modules=["q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj"],
    )
    model = get_peft_model(model, lora_cfg)
    model.print_trainable_parameters()

    ds = CuratorDataset(train_rows, tokenizer, max_len=512)
    loader = DataLoader(ds, batch_size=args.batch_size, shuffle=True, collate_fn=make_collate(tokenizer.pad_token_id))
    total_steps = math.ceil(len(loader) / args.grad_accum) * args.epochs
    warmup_steps = max(10, int(total_steps * 0.06))

    optimizer = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=0.01)
    scheduler = get_cosine_schedule_with_warmup(optimizer, warmup_steps, total_steps)

    print(f"Training {len(ds)} examples for {args.epochs} epochs ({total_steps} optimizer steps)...")
    t_start = time.time()
    global_step = 0
    for epoch in range(args.epochs):
        model.train()
        running_loss = 0.0
        optimizer.zero_grad(set_to_none=True)
        for step, batch in enumerate(loader, start=1):
            batch = {k: v.to(device) for k, v in batch.items()}
            loss = model(**batch).loss / args.grad_accum
            loss.backward()
            running_loss += loss.item() * args.grad_accum
            if step % args.grad_accum == 0 or step == len(loader):
                torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
                optimizer.step()
                scheduler.step()
                optimizer.zero_grad(set_to_none=True)
                global_step += 1
                if global_step % 50 == 0 or global_step == total_steps:
                    avg = running_loss / min(step, args.grad_accum * 50) if global_step % 50 != 0 else running_loss / (args.grad_accum * 50)
                    elapsed = time.time() - t_start
                    print(f"  epoch={epoch + 1} step={global_step}/{total_steps} loss={running_loss / step:.4f} elapsed={elapsed:.1f}s", flush=True)

    print("Merging LoRA adapters and saving single-file safetensors...")
    merged = model.merge_and_unload()
    merged.config.use_cache = True

    eval_metrics, parity_samples = evaluate_model(merged, tokenizer, eval_rows, device)
    print("FINE-TUNED EVAL:", json.dumps({k: v for k, v in eval_metrics.items() if k != "confusion"}, indent=2))
    (out_dir / "eval_metrics.json").write_text(json.dumps(eval_metrics, indent=2), encoding="utf-8")
    (out_dir / "parity_samples.json").write_text(json.dumps(parity_samples, indent=2), encoding="utf-8")

    # Save CPU-friendly single-file safetensors + tokenizer.json for pure-Rust GGUF quantization.
    merged_cpu = merged.to("cpu", dtype=torch.bfloat16)
    merged_cpu.save_pretrained(out_dir, safe_serialization=True, max_shard_size="4GB")
    tokenizer.save_pretrained(out_dir)
    print(f"Saved merged Curator checkpoint to {out_dir} in {time.time() - t_start:.1f}s")


if __name__ == "__main__":
    main()
