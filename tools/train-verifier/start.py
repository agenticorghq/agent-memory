#!/usr/bin/env python3
"""Train a verifier from a public language model, with nothing in its history that forbids commercial use.

    start.py --base <MiniLMv2 checkpoint> --out <dir> [--lang en]

The older verifiers go back to a model trained on MS MARCO and to XNLI, which allow non-commercial use only, and to share-alike
data. A verifier hands all of that on to whatever it teaches. So this one starts from a language model that has not been trained on
any task (Microsoft's MiniLMv2, MIT), and there is no teacher: every pair has a label. The data are the texts written for this
repository and those of `open_data.py`.

`answerability/dev.txt`, `banks-dev.txt`, `phrases-dev.txt` and `intent-dev.txt` are only used to measure, and no persona or benchmark
file is read.
"""

from __future__ import annotations

import argparse
import json
import random
import time
import zlib
from pathlib import Path

import torch
import torch.nn.functional as F
from safetensors.torch import save_file
from transformers import AutoModelForSequenceClassification, AutoTokenizer, get_cosine_schedule_with_warmup

import answerability as task
import contrast
import open_data
import train as base
from distill import keep, phrases
from thinned import words

LABELS = base.LABELS


def asked(rows, count: int, rng: random.Random):
    """Questions with texts that answer them and with texts that come close."""
    n = lambda share: int(count * share)
    return task.cut_answers(rows, n(0.65), rng) + task.near_misses(rows, n(0.25), rng) + task.renamed(rows, n(0.10), rng)


def gather(langs, scale: float, rng: random.Random):
    n = lambda k: int(k * scale)
    multi = langs != ["en"]
    items = [i for l in langs for i in task.read_items(task.HERE / f"{l}.txt")]
    public = open_data.sources(langs)
    events, kinds = task.comparisons(langs, task.NAMES, n(24), rng)
    queries = task.intents(langs, items, public, kinds, rng)
    english = public[0]
    rows = {
        "memories": contrast.examples(langs, 5 * scale, rng),
        "statements": task.handwritten(items, task.NAMES, n(6), rng),
        "of a kind": task.siblings(langs, task.NAMES, {l: [q for i in items if i[0] == l for q in i[3]] for l in langs}, n(6), rng),
        "two events": events,
        "phrases": phrases(langs, items, n(10000), rng),
        "kinds of query": rng.sample(queries, min(len(queries), n(24000))),
        "questions": asked(english, n(50000), rng) + contrast.passages(english, n(12000), rng) + contrast.sentences(english, n(12000), rng),
        "MultiNLI": task.nli(open_data.entailment("en"), n(75000), rng),
        "made memories": base.generate_synthetic_memory_pairs(rng, n(28000)) + base.generate_entity_bank_qa_calibration(rng, n(16000)),
    }
    if multi:
        rows["questions in other languages"] = [r for source, k in zip(public[1:], (24000, 24000, 32000)) for r in asked(source, n(k), rng)]
        rows["MultiNLI in other languages"] = [
            r for l in ["es", "pt", *open_data.others()] for r in task.nli(open_data.entailment(l), n(12000 if l in langs else 3000), rng)
        ]
        rows["made memories"] += base.generate_multilingual_memory_pairs(rng, n(16000))
        rows["across languages"] = [r for group in task.translated(items).values() for r in task.handwritten(group, task.NAMES, n(3), rng)]
        rows["across languages"] += task.siblings_across(task.NAMES, n(6), rng)
        for a, b in [(a, b) for a in langs for b in langs if a != b]:
            rows["across languages"] += asked(task.across_languages(a, b), n(6000), rng)
    return {k: [r for r in part if r[2] >= 0 and r[0].strip() and r[1].strip()] for k, part in rows.items()}


def save(model, start: Path, out: Path, report):
    out.mkdir(parents=True, exist_ok=True)
    # The many word vectors of a multilingual model in half the size: the daemon reads BF16.
    halved = lambda k, v: v.bfloat16() if ("word_embeddings" in k or "tok_embeddings" in k) and len(v) > 100_000 else v
    save_file({k: halved(k, v).contiguous() for k, v in model.state_dict().items()}, str(out / "model.safetensors"), metadata={"format": "pt"})
    config = model.config.to_dict() | {"query_intent": True, "architectures": [type(model).__name__]}
    (out / "config.json").write_text(json.dumps(config, indent=2, sort_keys=True) + "\n")
    (out / "tokenizer.json").write_bytes((start / "tokenizer.json").read_bytes())
    if (start / "tokenizer_config.json").exists():
        (out / "tokenizer_config.json").write_bytes((start / "tokenizer_config.json").read_bytes())
    (out / "metrics.json").write_text(json.dumps(report, indent=2) + "\n")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--lang", default="en,es,pt")
    ap.add_argument("--epochs", type=int, default=2)
    ap.add_argument("--scale", type=float, default=1.0)
    ap.add_argument("--lr", type=float, default=1e-4)
    ap.add_argument("--batch-size", type=int, default=64)
    ap.add_argument("--dropout", type=float, default=0.1)
    ap.add_argument("--seed", type=int, default=5)
    ap.add_argument("--checkpoint", type=Path, help="where to keep the state of the run; it goes on from there if the file exists")
    args = ap.parse_args()
    rng = random.Random(args.seed)
    torch.manual_seed(args.seed)
    torch.set_flush_denormal(True)
    langs = args.lang.split(",")
    names = {"num_labels": len(LABELS), "id2label": base.ID2LABEL, "label2id": base.LABEL2ID}
    tok = AutoTokenizer.from_pretrained(args.base)
    modern = json.loads((Path(args.base) / "config.json").read_text())["model_type"] == "modernbert"
    drop = {} if modern else {"hidden_dropout_prob": args.dropout, "attention_probs_dropout_prob": args.dropout}
    model = AutoModelForSequenceClassification.from_pretrained(args.base, attn_implementation="eager", **drop, **names).float()

    dev = [i for i in task.read_items(task.HERE / "dev.txt") if i[0] in langs]
    checks = {l: task.handwritten([i for i in dev if i[0] == l], task.DEV_NAMES, 1, random.Random(1)) for l in langs}
    checks["phrases"] = phrases(langs, dev, 900, random.Random(4), "phrases-dev.txt")
    checks["mentions"] = contrast.mentions(task.HERE / "mentions-dev.txt", langs, 2, random.Random(5))
    checks["reworded"] = contrast.reworded(task.HERE / "reworded-dev.txt", langs, 2, random.Random(5))
    pools = {"two memories": base.generate_disjoint_supersedes_eval(random.Random(1041))}
    if langs != ["en"]:
        pools["in es, pt"] = base.generate_disjoint_multilingual_eval(random.Random(2041))

    def evaluate():
        out = {k: task.report(k, model, tok, rows) for k, rows in checks.items()}
        out |= {k: contrast.ask_banks(k, model, tok, sets) for k, sets in contrast.bank_checks(langs != ["en"]).items()}
        out |= {k: task.relations(k, model, tok, rows) for k, rows in pools.items()}
        out["intent"] = task.kinds(model, tok, list(task.intent_dev(langs)))
        return out

    parts = gather(langs, args.scale, rng)
    for k, part in parts.items():
        print(f"  {k}: {len(part)} pairs,", ", ".join(f"{sum(r[2] == c for r in part)} {name}" for c, name in enumerate(LABELS)), flush=True)
    rows = [r for part in parts.values() for r in part]
    encoded = task.encode(tok, rows, 192)
    goal = torch.full((len(rows), len(LABELS)), 0.0075).scatter_(1, torch.tensor([r[2] for r in rows])[:, None], 0.97)
    if langs != ["en"]:  # 250,000 of them, most in no text here, and the daemon reads them from the disk
        words(model).requires_grad_(False)
    params = [p for p in model.parameters() if p.requires_grad]
    opt = torch.optim.AdamW(params, lr=args.lr, weight_decay=0.01)
    steps = args.epochs * ((len(rows) + args.batch_size - 1) // args.batch_size)
    sched = get_cosine_schedule_with_warmup(opt, steps // 20, steps)
    print(f"{len(rows)} pairs, {sum(len(e['input_ids']) for e in encoded) / len(rows):.0f} tokens each, {steps} steps", flush=True)
    t0, seen, total, each = time.time(), 0, 0.0, steps // args.epochs
    run = [args.lr, args.batch_size, args.epochs, zlib.crc32(repr(rows).encode())]
    if args.checkpoint and args.checkpoint.exists():
        saved = torch.load(args.checkpoint, weights_only=False)
        if saved["run"] != run:
            raise SystemExit(f"{args.checkpoint} is from another run")
        for part, name in ((model, "model"), (opt, "optimizer"), (sched, "schedule")):
            part.load_state_dict(saved[name])
        seen = saved["seen"]
        rng.setstate(saved["order"])
        print(f"going on after step {seen}", flush=True)

    def state(order):
        return {"model": model.state_dict(), "optimizer": opt.state_dict(), "schedule": sched.state_dict(), "seen": seen, "order": order, "run": run}

    report = {"args": {k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items()}, "pairs": {k: len(v) for k, v in parts.items()}}
    for epoch in range(seen // each, args.epochs):
        model.train()
        order = rng.getstate()
        for idx in task.batches(encoded, args.batch_size, rng)[seen - epoch * each :]:
            with torch.autocast("cpu", torch.bfloat16):
                logits = model(**task.pad(encoded, idx, tok.pad_token_id)).logits
            loss = F.kl_div(logits.float().log_softmax(-1), goal[idx], reduction="batchmean")
            loss.backward()
            torch.nn.utils.clip_grad_norm_(params, 1.0)
            opt.step()
            opt.zero_grad()
            sched.step()
            seen, total = seen + 1, total + loss.item()
            if seen % 250 == 0:
                print(f"  step {seen}/{steps} loss {total / 250:.4f} {time.time() - t0:.0f}s", flush=True)
                total = 0.0
                if args.checkpoint and seen % 500 == 0 and seen % each:
                    keep(args.checkpoint, state(order))
        print(f"after epoch {epoch + 1} ({time.time() - t0:.0f}s):")
        report["after"] = evaluate()
        save(model, Path(args.base), Path(args.out), report)
        if args.checkpoint:
            keep(args.checkpoint, state(rng.getstate()))


if __name__ == "__main__":
    main()
