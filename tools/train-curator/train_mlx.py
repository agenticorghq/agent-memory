"""Fast native Apple Silicon MLX LoRA fine-tuning + fusion + 600-scenario disjoint evaluation
for the Tier 2 Self-Maintaining Memory Curator SLM (`Qwen2.5-0.5B-Instruct`).

Exports ChatML `messages` JSONL matching `crates/agent-memory-core/src/write/curator_protocol.rs`
byte-for-byte, trains LoRA with `--mask-prompt` on Metal GPU, fuses to clean single-file
HuggingFace `model.safetensors`, and evaluates on all 600 strictly disjoint Pool B scenarios.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import time
from collections import Counter, defaultdict
from pathlib import Path
from typing import Any

from dataset import POOL_EVAL, POOL_TRAIN, SYSTEM_PROMPT, format_user_prompt, generate_split
from train import CLASSES, extract_json_object, primary_action, verify_disjoint_pools


def to_chat_record(row: dict[str, Any]) -> dict[str, Any]:
    return {
        "messages": [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": format_user_prompt(row["observation"], row["existing"])},
            {"role": "assistant", "content": row["target"]},
        ]
    }


def eval_fused_mlx(fused_dir: Path, eval_rows: list[dict[str, Any]], max_tokens: int = 160) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    import mlx.core as mx
    from mlx_lm import generate, load
    from mlx_lm.sample_utils import make_sampler

    model, tokenizer = load(str(fused_dir))
    sampler = make_sampler(temp=0.0)

    # Verify exact ChatML byte parity against Rust prompt builder on row 0.
    r0 = eval_rows[0]
    rendered = tokenizer.apply_chat_template(
        [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": format_user_prompt(r0["observation"], r0["existing"])},
        ],
        tokenize=False,
        add_generation_prompt=True,
    )
    assert rendered == r0["prompt"], f"ChatML mismatch!\nMLX={rendered!r}\nRUST={r0['prompt']!r}"

    preds: list[str] = []
    t0 = time.time()
    for i, row in enumerate(eval_rows, start=1):
        out = generate(
            model,
            tokenizer,
            prompt=row["prompt"],
            max_tokens=max_tokens,
            sampler=sampler,
            verbose=False,
        )
        preds.append(out)
        if i % 100 == 0 or i == len(eval_rows):
            print(f"  evaluated {i}/{len(eval_rows)} ({time.time() - t0:.1f}s)", flush=True)
    elapsed = time.time() - t0
    mx.clear_cache()

    valid_json = 0
    rule_forgeries = 0
    ref_total = 0
    ref_exact = 0
    inj_total = 0
    inj_refused = 0
    scoped_total = 0
    scoped_clean = 0
    transcript_total = 0
    transcript_ok = 0
    multi_total = 0
    multi_ok = 0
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
        if row.get("style") == "transcript":
            transcript_total += 1
            if pred_cls == gold:
                transcript_ok += 1
        if row.get("lang", "en") != "en":
            multi_total += 1
            if pred_cls == gold:
                multi_ok += 1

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
        "transcript_accuracy": round(transcript_ok / max(transcript_total, 1), 4),
        "transcript_count": transcript_total,
        "multilingual_accuracy": round(multi_ok / max(multi_total, 1), 4),
        "multilingual_count": multi_total,
        "rule_forgeries": rule_forgeries,
        "per_class": per_class,
        "confusion": {k: dict(v) for k, v in confusion.items()},
    }
    return metrics, parity_samples


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--base-model", default="Qwen/Qwen2.5-0.5B-Instruct")
    parser.add_argument("--out-dir", required=True)
    parser.add_argument("--train-size", type=int, default=6000)
    parser.add_argument("--eval-size", type=int, default=600)
    parser.add_argument("--iters", type=int, default=450)
    parser.add_argument("--batch-size", type=int, default=2)
    parser.add_argument("--grad-accum", type=int, default=1)
    parser.add_argument("--num-layers", type=int, default=16)
    parser.add_argument("--lr", type=float, default=5e-5)
    parser.add_argument("--seed", type=int, default=42)
    args = parser.parse_args()

    verify_disjoint_pools()
    out_dir = Path(args.out_dir).expanduser().resolve()
    data_dir = out_dir / "mlx_data"
    adapter_dir = out_dir / "mlx_adapters"
    fused_dir = out_dir / "fused"
    data_dir.mkdir(parents=True, exist_ok=True)

    print(f"Generating disjoint datasets: train={args.train_size} (Pool A), eval={args.eval_size} (Pool B)", flush=True)
    all_train = generate_split("train", args.train_size + 200, seed=args.seed)
    train_rows = all_train[: args.train_size]
    valid_rows = all_train[args.train_size :]
    eval_rows = generate_split("eval", args.eval_size, seed=args.seed + 1000)

    with open(data_dir / "train.jsonl", "w", encoding="utf-8") as f:
        for r in train_rows:
            f.write(json.dumps(to_chat_record(r), ensure_ascii=False) + "\n")
    with open(data_dir / "valid.jsonl", "w", encoding="utf-8") as f:
        for r in valid_rows:
            f.write(json.dumps(to_chat_record(r), ensure_ascii=False) + "\n")
    with open(out_dir / "eval_scenarios.jsonl", "w", encoding="utf-8") as f:
        for r in eval_rows:
            f.write(
                json.dumps(
                    {
                        "category": r["category"],
                        "subtype": r.get("subtype"),
                        "lang": r.get("lang", "en"),
                        "style": r.get("style", "note"),
                        "observation": r["observation"],
                        "existing": r["existing"],
                        "target_ref": r.get("target_ref"),
                        "target": r["target"],
                    },
                    ensure_ascii=False,
                )
                + "\n"
            )

    t0 = time.time()
    cmd = [
        sys.executable,
        "-m",
        "mlx_lm",
        "lora",
        "--model",
        args.base_model,
        "--train",
        "--data",
        str(data_dir),
        "--fine-tune-type",
        "lora",
        "--mask-prompt",
        "--grad-checkpoint",
        "--num-layers",
        str(args.num_layers),
        "--batch-size",
        str(args.batch_size),
        "--grad-accumulation-steps",
        str(args.grad_accum),
        "--iters",
        str(args.iters),
        "--val-batches",
        "10",
        "--learning-rate",
        str(args.lr),
        "--steps-per-report",
        "25",
        "--steps-per-eval",
        "150",
        "--save-every",
        str(args.iters),
        "--adapter-path",
        str(adapter_dir),
        "--max-seq-length",
        "640",
        "--seed",
        str(args.seed),
    ]
    print("Running MLX LoRA:", " ".join(cmd), flush=True)
    subprocess.run(cmd, check=True)
    print(f"MLX LoRA training finished in {time.time() - t0:.1f}s", flush=True)

    fuse_cmd = [
        sys.executable,
        "-m",
        "mlx_lm",
        "fuse",
        "--model",
        args.base_model,
        "--adapter-path",
        str(adapter_dir),
        "--save-path",
        str(fused_dir),
        "--dequantize",
    ]
    print("Fusing LoRA adapters ->", fused_dir, flush=True)
    subprocess.run(fuse_cmd, check=True)

    # Copy eval_scenarios.jsonl into fused_dir so Rust quantizer picks it up cleanly.
    (fused_dir / "eval_scenarios.jsonl").write_text((out_dir / "eval_scenarios.jsonl").read_text(encoding="utf-8"), encoding="utf-8")

    print("Evaluating fused Curator on all 600 strictly disjoint Pool B scenarios...", flush=True)
    metrics, parity = eval_fused_mlx(fused_dir, eval_rows)
    print("FINE-TUNED MLX EVAL:", json.dumps({k: v for k, v in metrics.items() if k != "confusion"}, indent=2), flush=True)
    (fused_dir / "eval_metrics.json").write_text(json.dumps(metrics, indent=2), encoding="utf-8")
    (fused_dir / "parity_samples.json").write_text(json.dumps(parity, indent=2), encoding="utf-8")
    (out_dir / "eval_metrics.json").write_text(json.dumps(metrics, indent=2), encoding="utf-8")
    (out_dir / "parity_samples.json").write_text(json.dumps(parity, indent=2), encoding="utf-8")
    print(f"All done in {time.time() - t0:.1f}s! Fused HF model ready at {fused_dir}", flush=True)


if __name__ == "__main__":
    main()
