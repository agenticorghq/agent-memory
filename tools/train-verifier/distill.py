#!/usr/bin/env python3
"""Distill a verifier into a thinner one: the same layers, with fewer attention heads and feed-forward neurons.

    distill.py --teacher <verifier> [<verifier> ...] --out <dir> [--lang en] [--epochs 2]

The student starts as a copy of the teacher without the parts that the others can best make up for, and learns to give
the teacher's answers. (Leaving out whole layers was tried first and lost much more.) No label is used, so a pair of
texts only has to look like what the verifier is asked: a query with a memory, a query with its kind (`[intent]`), and
two memories with each other. They come from the sources of `answerability.py` and `train.py` and from the statements of
`tools/train-slots`, more of each, because the teacher labels as many as we like. Its inner states are learned too: they
are what `tools/train-slots` starts from.

The word vectors stay as they are. `answerability/dev.txt` and `intent-dev.txt` are only used to measure, and no persona
or benchmark file is read.
"""

from __future__ import annotations

import argparse
import copy
import json
import random
import re
import sys
import time
from pathlib import Path

import torch
import torch.nn.functional as F
from safetensors.torch import load_file, save_file
from transformers import AutoTokenizer, get_cosine_schedule_with_warmup

import answerability as task
import open_data
import train as base
from public_data import parquet
from thinned import load, words

sys.path.insert(0, str(Path(__file__).parent.parent / "train-slots"))
import fit as slots  # noqa: E402


def as_stored(text: str, rng: random.Random) -> str:
    """Now and then the form that Recall gives to an event or to a message."""
    r = rng.random()
    if text.startswith("[") or r > 0.12:
        return text
    return task.dated(text, rng) if r < 0.08 else f"[Speaker: {rng.choice(task.NAMES)}] {text}"


def asked(rows, rng: random.Random):
    """More pairs from pairs of a query and a text: the query with another row's text, and with two texts in one, as Recall
    joins the memories of a chain or of a comparison."""
    out = []
    for i, (q, text, _) in enumerate(rows):
        near = rows[min(len(rows) - 1, max(0, i + rng.choice([-3, -2, -1, 1, 2, 3])))][1]
        r = rng.random()
        if r < 0.10:
            out.append((q, as_stored(near, rng)))
        elif r < 0.20:
            two = [as_stored(text, rng), as_stored(near, rng)]
            rng.shuffle(two)
            out.append((q, " ".join(two)))
        out.append((q, as_stored(text, rng)))
    return out


def banks(items, count: int, rng: random.Random):
    """Questions with all of the memories about one person, as Recall asks them: most are about something else."""
    by_lang = {}
    for item in items:
        by_lang.setdefault(item[0], []).append(item)
    out = []
    while len(out) < count:
        n, m = rng.sample(task.NAMES, 2)
        fill = lambda s: s.replace("{N}", n).replace("{M}", m)
        bank = rng.sample(by_lang[rng.choice(list(by_lang))], 8)
        stored = [as_stored(fill(text), rng) for _, text, _, _ in bank]
        for _, _, yes, no in rng.sample(bank, 3):
            q = fill(rng.choice(yes + no))[: -1 if rng.random() < 0.15 else None]
            out += [(q, text) for text in stored]
    return out


def phrases(langs, items, count: int, rng: random.Random, source: str = "phrases.txt"):
    """Phrases that only name something, with the answer. v4.2 finds support for some of them in statements about something
    else, so here its answer is not the one to learn."""
    by = {}
    for line in (task.HERE / source).read_text().splitlines():
        if line and not line.startswith("#"):
            lang, kind, values = line.split(" | ")
            by[lang, kind] = values.split("; ")
    others = task.intent_phrases(langs)
    words = lambda text: {w[:5] for w in re.findall(r"\w{4,}", text.lower())}
    out = []
    while len(out) < count:
        lang = rng.choice(langs)
        fill = lambda s: s.replace("{N}", rng.choice(task.NAMES)).replace("{M}", rng.choice(task.NAMES))
        (a, b), (p, q) = rng.sample(by[lang, "thing"], 2), rng.sample(by[lang, "place"], 2)
        says = lambda thing, place: as_stored(fill(rng.choice(by[lang, "says"])).replace("{T}", thing).replace("{P}", place), rng)
        named = f"{a} {p}"
        out += [(named, says(a, p), task.SUPPORTS), (a, says(a, q), task.SUPPORTS), (named, says(b, p), task.ABSENT), (a, says(b, q), task.ABSENT)]
        for name in (named, a, rng.choice(others[lang, rng.choice(["label", "topic", "noun"])])):
            text = as_stored(fill(rng.choice([i for i in items if i[0] == lang])[1]), rng)
            if not words(name) & words(text):
                out.append((fill(name), text, task.ABSENT))
    return [(name.capitalize() if rng.random() < 0.3 else name, text, label) for name, text, label in out]


def gather(langs, scale: float, rng: random.Random, people=()):
    """All pairs, in no order, each with its answer or -1 where the teacher's counts. `scale` 1 gives about 400,000 in three
    languages. `people` are the `cases` of `contrast.py`."""
    n = lambda k: int(k * scale)
    multi = langs != ["en"]
    items = [i for l in langs for i in task.read_items(task.HERE / f"{l}.txt")]
    parts = {"one person": banks(items, n(110000), rng), "handwritten": asked(task.handwritten(items, task.NAMES, n(12), rng), rng)}
    others = {l: [q for i in items if i[0] == l for q in i[3]] for l in langs}
    parts["of a kind"] = asked(task.siblings(langs, task.NAMES, others, n(8), rng), rng)
    if multi:
        groups = task.translated(items)
        rows = [r for group in groups.values() for r in task.handwritten(group, task.NAMES, n(6), rng)]
        parts["across languages"] = asked(rows + task.siblings_across(task.NAMES, n(24), rng), rng)
        parts["one person"] += [r for group in groups.values() for r in banks(group, n(40000) // len(groups), rng)]
    import contrast  # it takes some things from here

    parts["memories"] = [r[:2] for r in contrast.examples(langs, (2 if multi else 4) * scale, rng)]
    parts["people"] = [r[:2] for _ in range(n(2)) for r in contrast.people(people, langs, rng)]
    events, kinds = task.comparisons(langs, task.NAMES, n(40), rng)
    parts["two events"] = [r[:2] for r in events]
    public = open_data.sources(langs)
    share = lambda k: n(k) // len(public)
    for rows in public:
        got = task.cut_answers(rows, share(40000), rng) + task.near_misses(rows, share(32000), rng) + task.renamed(rows, share(24000), rng)
        parts["public questions"] = parts.get("public questions", []) + asked(got, rng)
        parts["public statements"] = parts.get("public statements", []) + [r[:2] for r in task.statement_pairs(rows, share(16000), rng)]
    for a, b in [(a, b) for a in langs for b in langs if a != b]:
        rows = task.across_languages(a, b)
        got = task.cut_answers(rows, n(4000), rng) + task.near_misses(rows, n(3200), rng) + task.renamed(rows, n(2400), rng)
        parts["public questions across languages"] = parts.get("public questions across languages", []) + asked(got, rng)
    parts["kinds of query"] = [r[:2] for r in task.intents(langs, items, public, kinds, rng)]
    made = base.generate_synthetic_memory_pairs(rng, n(15000)) + base.generate_entity_bank_qa_calibration(rng, n(12000))
    if multi:
        made += base.generate_multilingual_memory_pairs(rng, n(15000))
    parts["made memories"] = [r[:2] for r in made]
    parts["MultiNLI"] = []
    for lang in langs + open_data.others() * multi:
        rows = open_data.entailment(lang)
        rows = rng.sample(rows, min(len(rows), n(12000 if lang == "en" else 3000)))
        parts["MultiNLI"] += [tuple(rng.sample([r["premise"][:360], r["hypothesis"]], 2)) for r in rows]
    related = [r for r in slots.pairs(slots.subjects(Path(slots.__file__).with_name("slots.txt")))]
    related = [r[:2] for r in rng.sample(related, min(len(related), n(24000)))]
    parts["two memories"] = related
    known = {(name, text): label for name, text, label in phrases(langs, items, n(15000), rng)}
    parts["phrases"] = list(known)
    print({k: len(v) for k, v in parts.items()}, flush=True)
    rows = {r for part in parts.values() for r in part if r[0].strip() and r[1].strip() and len(r[0]) + len(r[1]) < 420}
    rows = sorted((*r, known.get(r, -1)) for r in rows)
    rng.shuffle(rows)
    return rows


def drop(gram, weights, size: int, keep: int):
    """Which `keep` groups of `size` inputs of a linear layer to keep, and the layer's new weights.

    `gram` holds the products of its inputs with each other, summed over examples, and `weights` is `[inputs, outputs]`;
    the last input is the constant 1 of the bias. One group goes at a time: the one that the others can best make up for,
    and their weights change to do so (as in Optimal Brain Surgeon)."""
    n = len(gram) - 1
    gram = gram + torch.eye(n + 1, dtype=gram.dtype) * 1e-4 * gram.diagonal()[:n].mean()
    inverse, weights = torch.linalg.inv(gram), weights.double().clone()
    left, whole, lost = list(range(n // size)), (weights * (gram @ weights)).sum().item(), 0.0
    while len(left) > keep:
        at = torch.tensor(left)[:, None] * size + torch.arange(size)
        if size == 1:
            cost = weights[at[:, 0]].square().sum(1) / inverse.diagonal()[at[:, 0]]
        else:
            w = weights[at]
            cost = (w * torch.linalg.solve(inverse[at[:, :, None], at[:, None, :]], w)).sum((1, 2))
        k = int(cost.argmin())
        lost += cost[k].item()
        g = at[k]
        gain = torch.linalg.solve(inverse[g][:, g], inverse[g])  # [size, inputs]
        weights -= gain.T @ weights[g]
        inverse -= inverse[:, g] @ gain
        weights[g], inverse[g], inverse[:, g] = 0, 0, 0
        left.pop(k)
    at = (torch.tensor(left)[:, None] * size + torch.arange(size)).flatten()
    return at, weights[at], weights[n], lost / whole


def feeds(block):
    """The two outputs of a layer that can do with fewer inputs, each as (name, module, what makes its inputs, and which rows of
    that make input `i`, given the inputs to keep and how many there were)."""
    if hasattr(block, "attn"):  # ModernBERT: one projection makes all queries, keys and values, another one the values and their gates
        many = lambda count: lambda at, n: torch.cat([at + n * k for k in range(count)])
        return ("heads", block.attn.Wo, [block.attn.Wqkv], many(3)), ("neurons", block.mlp.Wo, [block.mlp.Wi], many(2))
    own, same = block.attention.self, lambda at, n: at
    return ("heads", block.attention.output.dense, [own.query, own.key, own.value], same), ("neurons", block.output.dense, [block.intermediate.dense], same)


@torch.no_grad()
def thin(model, tok, rows, width: int | None, heads: int | None):
    """Keeps `width` neurons of each feed-forward block and `heads` attention heads of each layer, chosen by `drop` over `rows`."""
    blocks = getattr(model.base_model, "layers", None) or model.base_model.encoder.layer
    size = model.config.hidden_size // model.config.num_attention_heads
    parts = {}
    for i, block in enumerate(blocks):
        for name, module, before, which in feeds(block):
            group, count = (size, heads) if name == "heads" else (1, width)
            if count:
                parts[module] = (f"layer {i} {name}", before, which, group, count)
    sums = dict.fromkeys(parts, 0.0)

    def add(module, inputs):
        x = inputs[0][mask] if inputs[0].shape[:2] == mask.shape else inputs[0].flatten(0, 1)
        x = torch.cat([x.double(), torch.full((len(x), 1), 0.0 if module.bias is None else 1.0, dtype=torch.double)], 1)
        sums[module] = sums[module] + x.T @ x

    hooks = [m.register_forward_pre_hook(add) for m in parts]
    encoded = task.encode(tok, rows)
    for idx in task.batches(encoded, 64, random.Random(0), shuffle=False):
        batch = task.pad(encoded, idx, tok.pad_token_id)
        mask = batch["attention_mask"].bool()
        model(**batch)
    for h in hooks:
        h.remove()
    for module, (name, before, which, group, count) in parts.items():
        n = module.in_features
        bias = torch.zeros(module.out_features) if module.bias is None else module.bias
        at, w, bias, lost = drop(sums[module], torch.cat([module.weight.T, bias[None]]), group, count)
        print(f"  {name}: {n // group} -> {count}, {lost:.1%} of the output lost", flush=True)
        module.weight, module.in_features = torch.nn.Parameter(w.T.float().contiguous()), len(at)
        if module.bias is not None:
            module.bias = torch.nn.Parameter(bias.float().contiguous())
        for linear in before:
            kept = which(at, n)
            linear.weight, linear.out_features = torch.nn.Parameter(linear.weight[kept].clone()), len(kept)
            if linear.bias is not None:
                linear.bias = torch.nn.Parameter(linear.bias[kept].clone())
    for block in blocks:
        if heads and hasattr(block, "attention"):
            block.attention.self.num_attention_heads, block.attention.self.all_head_size = heads, heads * size
    if width:
        model.config.intermediate_size = width
    if heads:
        model.config.num_attention_heads, model.config.attention_head_size = heads, size


def run(model, batch, states: bool):
    with torch.autocast("cpu", torch.bfloat16):
        out = model(**batch, output_hidden_states=states)
    return out.logits.float(), [h.float() for h in out.hidden_states or ()]


def apart(p, q):
    """How far the student is from the teacher, and how often Recall would treat a memory in another way."""
    takes = lambda s: (s[:, 1] >= 0.25) & (s[:, 1] >= s[:, 3])
    return {
        "off by": round((p - q).abs().max(1).values.mean().item(), 4),
        "accepts, teacher not": int((takes(p) & ~takes(q)).sum()),
        "accepts not, teacher does": int((~takes(p) & takes(q)).sum()),
        "of": len(p),
    }


def save(model, teacher: Path, out: Path, report):
    out.mkdir(parents=True, exist_ok=True)
    state = model.state_dict()
    types = {k: v.dtype for k, v in load_file(str(teacher / "model.safetensors")).items()}
    save_file({k: v.contiguous().to(types[k]) for k, v in state.items() if k in types}, str(out / "model.safetensors"))
    config = json.loads((teacher / "config.json").read_text()) | {
        k: getattr(model.config, k)
        for k in ("intermediate_size", "num_attention_heads", "attention_head_size")
        if hasattr(model.config, k)
    }
    config.pop("_name_or_path", None)  # a folder of the machine that trained the teacher
    (out / "config.json").write_text(json.dumps(config, indent=2, sort_keys=True) + "\n")
    for name in ("tokenizer.json", "tokenizer_config.json"):
        if (teacher / name).exists():
            (out / name).write_bytes((teacher / name).read_bytes())
    (out / "metrics.json").write_text(json.dumps(report, indent=2) + "\n")


def keep(path: Path, state):
    """Writes the state of the run beside the old one first, so that there is always a whole one."""
    part = path.with_suffix(".part")
    torch.save(state, part)
    part.replace(path)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--teacher", required=True, nargs="+", help="the mean of their answers counts; the student starts as a copy of the first")
    ap.add_argument("--out", required=True)
    ap.add_argument("--start", help="a thinner copy to train further, in place of a new one")
    ap.add_argument("--width", type=int, default=512, help="neurons to keep in each feed-forward block")
    ap.add_argument("--heads", type=int, default=8, help="attention heads to keep in each layer")
    ap.add_argument("--lang", default="en,es,pt")
    ap.add_argument("--epochs", type=int, default=2)
    ap.add_argument("--scale", type=float, default=1.0, help="how many pairs, 1 is about 400,000")
    ap.add_argument("--people", action="store_true", help="also ask about the people and teams of `people.py`")
    ap.add_argument("--lr", type=float, default=1e-4)
    ap.add_argument("--batch-size", type=int, default=64)
    ap.add_argument("--states", type=float, default=1.0, help="weight of the teacher's inner states")
    ap.add_argument("--seed", type=int, default=7)
    ap.add_argument("--checkpoint", type=Path, help="where to keep the state of the run; it goes on from there if the file exists")
    args = ap.parse_args()
    rng = random.Random(args.seed)
    torch.manual_seed(args.seed)
    torch.set_flush_denormal(True)
    langs = args.lang.split(",")
    first = Path(args.teacher[0])
    tok = AutoTokenizer.from_pretrained(first)
    # "eager" attention: its backward pass takes half the time of the default one on a CPU.
    teacher, *others = [load(d, attn_implementation="eager").requires_grad_(False) for d in args.teacher]
    student = load(args.start, attn_implementation="eager") if args.start else copy.deepcopy(teacher)
    for module in student.modules():
        if isinstance(module, torch.nn.Dropout):
            module.p = 0.0

    dev = [i for i in task.read_items(task.HERE / "dev.txt") if i[0] in langs]
    checks = {l: task.handwritten([i for i in dev if i[0] == l], task.DEV_NAMES, 1, random.Random(1)) for l in langs}
    checks["squad-dev"] = task.cut_answers(parquet("rajpurkar/squad_v2", None, "validation"), 600, random.Random(2))
    if langs != ["en"]:
        for l in ("es", "de"):
            checks[f"xquad-{l}"] = task.cut_answers(parquet("google/xquad", f"xquad.{l}", "validation"), 600, random.Random(2))
    checks["phrases"] = phrases(langs, dev, 900, random.Random(4), "phrases-dev.txt")
    pool = base.generate_disjoint_supersedes_eval(random.Random(1041)) + (
        base.generate_disjoint_multilingual_eval(random.Random(2041)) if langs != ["en"] else []
    )
    held = [(*r, 0) for r in banks(dev, 6000, random.Random(3))]

    def answers(model):
        return task.predict(model, task.encode(tok, held), tok.pad_token_id).softmax(-1)

    def evaluate(model):
        out = {k: task.report(k, model, tok, v) for k, v in checks.items()}
        out["intent"] = task.kinds(model, tok, list(task.intent_dev(langs)))
        out["two memories"] = task.relations("two memories", model, tok, pool)
        out["against the teacher"] = apart(answers(model), taught)
        print("  against the teacher", out["against the teacher"], flush=True)
        return out

    taught = sum(answers(t) for t in (teacher, *others)) / len(args.teacher)
    print("teacher:")
    report = {"args": {k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items()}, "teacher": evaluate(teacher)}
    people = ()
    if args.people:
        import contrast

        people = contrast.cases(teacher, tok)
    rows = gather(langs, args.scale, rng, people)
    encoded = task.encode(tok, rows)
    print(f"{len(rows)} pairs, {sum(len(e['input_ids']) for e in encoded) / len(rows):.0f} tokens each", flush=True)

    if not args.start:
        thin(student, tok, rows[:4000], args.width, args.heads)
        print("before training:")
        evaluate(student)

    student.requires_grad_(True)
    words(student).requires_grad_(False)
    params = [p for p in student.parameters() if p.requires_grad]
    opt = torch.optim.AdamW(params, lr=args.lr, weight_decay=0.01)
    steps = args.epochs * ((len(rows) + args.batch_size - 1) // args.batch_size)
    sched = get_cosine_schedule_with_warmup(opt, steps // 20, steps)
    t0, seen, sums = time.time(), 0, [0.0, 0.0]
    settings = {k: v for k, v in report["args"].items() if k not in ("out", "checkpoint", "teacher")}
    if args.checkpoint and args.checkpoint.exists():
        saved = torch.load(args.checkpoint, weights_only=False)
        if (saved["settings"], saved["pairs"]) != (settings, len(rows)):
            raise SystemExit(f"{args.checkpoint} is from another run: {saved['settings']}, {saved['pairs']} pairs")
        for part, name in ((student, "student"), (opt, "optimizer"), (sched, "schedule")):
            part.load_state_dict(saved[name])
        seen = saved["seen"]
        rng.setstate(saved["order"])
        print(f"going on after step {seen}", flush=True)
    each = steps // args.epochs

    def state_at(order):
        parts = {"student": student.state_dict(), "optimizer": opt.state_dict(), "schedule": sched.state_dict()}
        return parts | {"seen": seen, "order": order, "settings": settings, "pairs": len(rows)}

    for epoch in range(seen // each, args.epochs):
        student.train()
        order = rng.getstate()
        for idx in task.batches(encoded, args.batch_size, rng)[seen - epoch * each :]:
            batch = task.pad(encoded, idx, tok.pad_token_id)
            with torch.no_grad():
                goal, goals = run(teacher, batch, args.states > 0)
                goal = sum((g.log_softmax(-1) for g in (goal, *(run(t, batch, False)[0] for t in others)))) / len(args.teacher)
            label = torch.tensor([rows[i][2] for i in idx])
            agreed = (label < 0) | (goal.argmax(-1) == label)
            sure = torch.full_like(goal, 0.0075).scatter_(1, label.clamp(min=0)[:, None], 0.97).log()
            goal = torch.where(label[:, None] < 0, goal, sure)
            logits, states = run(student, batch, args.states > 0)
            loss = answer = F.kl_div(logits.log_softmax(-1), goal.log_softmax(-1), reduction="batchmean", log_target=True)
            answer = answer.item()
            # The same at a higher temperature: how the unlikely classes compare.
            loss = loss + 4 * F.kl_div((logits / 2).log_softmax(-1), (goal / 2).log_softmax(-1), reduction="batchmean", log_target=True)
            if args.states:
                mask = (batch["attention_mask"] * agreed[:, None])[..., None].float()
                far = [((s - g) ** 2 * mask).sum() / (g**2 * mask).sum() for s, g in zip(states[1:], goals[1:])]
                far = sum(far) / len(far)
                loss = loss + args.states * far
                sums[1] += far.item()
            loss.backward()
            torch.nn.utils.clip_grad_norm_(params, 1.0)
            opt.step()
            opt.zero_grad()
            sched.step()
            seen += 1
            sums[0] += answer
            if seen % 250 == 0:
                print(f"  step {seen}/{steps} answers {sums[0] / 250:.4f} states {sums[1] / 250:.4f} {time.time() - t0:.0f}s", flush=True)
                sums = [0.0, 0.0]
            if args.checkpoint and seen % 1000 == 0 and seen % each:
                keep(args.checkpoint, state_at(order))
        print(f"after epoch {epoch + 1} ({time.time() - t0:.0f}s):")
        report["student"] = evaluate(student)
        save(student, first, Path(args.out), report)
        if args.checkpoint:
            keep(args.checkpoint, state_at(rng.getstate()))


if __name__ == "__main__":
    main()
