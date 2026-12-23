#!/usr/bin/env python3
"""Teach a verifier that a memory about the right thing can still lack the answer.

    contrast.py --base <verifier> --out <dir>

`answerability/memories.txt` holds statements with questions that they answer and questions that they only seem to
answer. Each of the latter comes with its answer: a sentence to add, the same statement with the answer in it, or an
optional part of the statement. So the same question meets a memory that answers it and almost the same memory that doesn't. Neither the subject
nor the wording of the question tells the two apart, only whether the answer is there.

SQuAD v2 gives more of the same from encyclopedia text. Everything else that the verifier does (kinds of query, two
memories with each other, comparisons of events) is kept: there the answers of the verifier that training starts from
are the ones to learn. The word vectors stay as they are. `answerability/dev.txt`, `banks-dev.txt`, `phrases-dev.txt`
and `intent-dev.txt` are only used to measure, and no persona or benchmark file is read.
"""

from __future__ import annotations

import argparse
import random
import re
import sys
import time
import zlib
from pathlib import Path

import torch
import torch.nn.functional as F
from transformers import AutoTokenizer, get_cosine_schedule_with_warmup

import answerability as task
import train as base
from distill import as_stored, keep, phrases, save
from public_data import SENTENCES, parquet
from thinned import load

sys.path.insert(0, str(Path(__file__).parent.parent / "train-slots"))
import fit as slots  # noqa: E402

ABSENT, SUPPORTS = task.ABSENT, task.SUPPORTS
# The answer to learn is the one of the verifier that training starts from.
OWN = -1
# Questions about a time to come. The date of a past event, which Recall shows with it, does not answer them.
NEXT = re.compile(r"^when (is|are|will|does|do|can|must|may|should|would)\b", re.I)


# An optional part of a statement. The first one answers the first open question, and so on.
PART = re.compile(r"<([^<>]*)>")
# An added sentence that begins with one of these can also follow a semicolon.
JOINS = set("It They The There This That On In At For From Since Before After Last Two Three".split())


def memories(path: Path):
    """Groups of statements about the same people: `statement | answered; … | open; …`. An open question is
    `question => sentence to add`, `question =>> statement with the answer in it`, or just the question if the statement
    has an optional `<part>` for it. Gives `(statement, answered, [(open, answer, whether it replaces the statement)])`."""
    for block in path.read_text().split("\n\n"):
        group = []
        for line in block.splitlines():
            if line and not line.startswith("#"):
                text, yes, no = line.split(" | ")
                if parts := PART.findall(text):
                    asked = [(q, part, False) for q, part in zip(no.split("; "), parts, strict=True)]
                else:
                    found = [re.split(r" =>(>?) ", q) for q in re.split(r"(?<=[^\w\s]); (?=[^a-z])", no)]
                    asked = [(q, answer, bool(whole)) for q, whole, answer in found]
                group.append((text, yes.split("; "), asked))
        if group:
            yield group


def told(text: str, no, rng: random.Random):
    """A statement with some of its answers, and which ones these are."""
    if PART.search(text):
        has = rng.sample(range(len(no)), rng.randint(0, len(no)))
        for k, (_, part, _) in enumerate(no):
            text = text.replace(f"<{part}>", part if k in has else "", 1)
        return text, has
    has = rng.sample(range(len(no)), min(rng.choice([0, 1, 1, 2, 2, 3]), len(no)))
    whole = [k for k in has if no[k][2]][:1]
    has = whole + [k for k in has if not no[k][2]]
    text = no[whole[0]][1] if whole else text
    for k in has[len(whole) :]:
        more = no[k][1]
        if text[-1] == "." and more.split()[0] in JOINS and rng.random() < 0.35:
            text = f"{text[:-1]}; {more[0].lower()}{more[1:]}"
        else:
            text = f"{text}{'' if text[-1] in '.!?' else '.'} {more}"
    return text, has


def contrasted(groups, copies: int, rng: random.Random):
    """Questions with memories that have the answers to some of them, and with other memories about the same people.

    Each open question should come about as often with a memory that answers it as with its near miss. Otherwise the
    verifier learns the answer from the kind of question."""
    out = []
    # Answers inside the sentence are harder to learn than added ones, so those statements are used twice as often.
    inside = lambda group: any(PART.search(text) or any(whole for *_, whole in no) for text, _, no in group)
    groups = [g for g in groups for _ in range(2 if inside(g) else 1)]
    for group in groups * copies:
        n, m = (name if rng.random() < 0.5 else name.split()[0] for name in rng.sample(task.NAMES, 2))
        fill = lambda s: s.replace("{N}", n).replace("{M}", m)
        texts, known = [], []
        for text, _, no in group:
            text, has = told(text, no, rng)
            known.append(has)
            texts.append(fill(text))
        if rng.random() < 0.4:  # Questions often use only the first name.
            n, m = n.split()[0], m.split()[0]
        for i, (_, yes, no) in enumerate(group):
            others = texts[:i] + texts[i + 1 :]
            text = texts[i]
            if others and rng.random() < 0.2:
                text = " ".join(rng.sample([text, rng.choice(others)], 2))
            still_open = [q for k, (q, _, _) in enumerate(no) if k not in known[i]]
            asked = [(q, SUPPORTS) for q in rng.sample(yes, min(2, len(yes))) + [no[k][0] for k in known[i][:3]]]
            asked += [(q, ABSENT) for q in rng.sample(still_open, min(max(1, len(known[i])), 3, len(still_open)))]
            if rng.random() < 0.3:  # Two questions in one. A memory that answers either is worth returning.
                two = rng.sample(asked, 2)
                asked.append((task.joined("en", *(q for q, _ in two)), max(label for _, label in two)))
            for q, label in asked:
                q = fill(q)[: -1 if rng.random() < 0.12 else None]
                # Recall shows the date of an event. It answers when something happened, and no label here says so.
                past = task.WHEN.match(q) and not NEXT.match(q)
                shown = (lambda s: s) if past else (lambda s: as_stored(s, rng))
                out.append((q, shown(text), label))
                if past and text[0] != "[" and rng.random() < 0.2:
                    out.append((q, task.dated(text, rng), OWN))
                if others and rng.random() < 0.45:
                    other = rng.choice(others)
                    if other not in text:
                        out.append((q, shown(other), ABSENT))
    return out


def passages(rows, count: int, rng: random.Random):
    """SQuAD questions with one to three sentences: those with the answer, and the ones without it that come closest."""
    stop = set("and are did does for from had has have her his how its many much not that the their was were what when where which who why with".split())
    words = lambda s: set(re.findall(r"\w{3,}", s.lower())) - stop

    def around(sentences, k):
        a = b = k
        for _ in range(rng.choice([0, 0, 1, 1, 2])):
            x = rng.choice([x for x in (a - 1, b + 1) if 0 <= x < len(sentences)] or [k])
            if len(" ".join(sentences[min(a, x) : max(b, x) + 1])) > 330:
                break
            a, b = min(a, x), max(b, x)
        return " ".join(sentences[a : b + 1])

    out = []
    for r in rng.sample(rows, min(count, len(rows))):
        q, sentences = r["question"].strip(), [s for s in SENTENCES.split(r["context"]) if s]
        fit = [k for k, s in enumerate(sentences) if 25 <= len(s) <= 330]
        closest = lambda ks: max(ks, key=lambda k: len(words(q) & words(sentences[k])) + rng.random() / 2)
        if not r["answers"]["text"]:
            if fit:
                out.append((q, around(sentences, closest(fit)), ABSENT))
            continue
        answer = r["answers"]["text"][0]
        found = task.sentence_at(r["context"], r["answers"]["answer_start"][0])
        at = next((k for k in fit if found and sentences[k] == found[1]), None)
        if at is None:
            continue
        out.append((q, around(sentences, at), SUPPORTS))
        without = [k for k in fit if answer.lower() not in sentences[k].lower()]
        if without and rng.random() < 0.5:
            text = around(sentences, closest(without))
            if answer.lower() not in text.lower():
                out.append((q, text, ABSENT))
    return out


def sentences(rows, count: int, rng: random.Random):
    """Single sentences of SQuAD with the questions that they answer and those that another sentence of the paragraph answers."""
    paragraphs, out = {}, []
    for r in rows:
        if r["answers"]["text"]:
            paragraphs.setdefault(r["context"], []).append((r["question"].strip(), r["answers"]["text"][0], r["answers"]["answer_start"][0]))
    for context, asked in rng.sample(sorted(paragraphs.items()), len(paragraphs)):
        inside = {}
        for q, answer, start in asked:
            found = task.sentence_at(context, start)
            if found and 25 <= len(found[1]) <= 250:
                inside.setdefault(found[1], []).append((q, answer))
        if len(inside) < 2:
            continue
        for text, own in inside.items():
            others = [q for t, qs in inside.items() if t != text for q, answer in qs if answer.lower() not in text.lower()]
            n = min(len(own), len(others), 2)
            out += [(q, text, SUPPORTS) for q, _ in rng.sample(own, n)] + [(q, text, ABSENT) for q in rng.sample(others, n)]
        if len(out) >= count:
            break
    return out


def kept(items, squad, scale: float, rng: random.Random):
    """What the verifier does besides telling whether a memory answers a question."""
    n = lambda k: int(k * scale)
    events, kinds = task.comparisons(["en"], task.NAMES, n(60), rng)
    asked = task.intents(["en"], items, [squad], kinds, rng)
    out = rng.sample(asked, min(len(asked), n(48000)))
    out += task.statement_pairs(squad, n(16000), rng)
    out += base.generate_synthetic_memory_pairs(rng, n(15000)) + base.generate_entity_bank_qa_calibration(rng, n(12000))
    for r in rng.sample(parquet("nyu-mll/multi_nli", None, "train"), n(12000)):
        out.append(rng.sample([r["premise"][:360], r["hypothesis"]], 2))
    related = slots.pairs(slots.subjects(Path(slots.__file__).with_name("slots.txt")))
    out += rng.sample(related, min(len(related), n(24000)))
    rows = [(r[0], r[1], OWN) for r in out] + events + phrases(["en"], items, n(15000), rng)
    return [r for r in rows if r[0].strip() and r[1].strip()]


def banks(path: Path):
    """`= name`, `+ statement`, then `? question | numbers of the statements that answer it` or `! question` without one."""
    for block in path.read_text().split("\n= ")[1:]:
        lines = block.splitlines()[1:]
        texts = [l[2:] for l in lines if l.startswith("+ ")]
        asked = []
        for l in lines:
            if l.startswith("? "):
                q, right = l[2:].split(" | ")
                asked.append((q, {int(k) - 1 for k in right.split(",")}))
            elif l.startswith("! "):
                asked.append((l[2:], set()))
        yield texts, asked


def ask_banks(model, tok, path: Path):
    """Every question with every statement about its person, as Recall asks them."""
    sets = list(banks(path))
    rows = [(q, text, 0) for texts, asked in sets for q, _ in asked for text in texts]
    p = task.predict(model, task.encode(tok, rows), tok.pad_token_id).softmax(-1)
    takes = iter(((p[:, 1] >= 0.25) & (p[:, 1] >= p[:, 3])).tolist())
    out = dict.fromkeys(("answered", "absent", "declined", "answerable"), 0)
    for texts, asked in sets:
        for _, right in asked:
            got = {k for k in range(len(texts)) if next(takes)}
            out["answerable" if right else "absent"] += 1
            out["declined"] += bool(right and not got & right)
            out["answered"] += bool(got and not right)
    print("  banks     ", out, flush=True)
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--copies", type=int, default=6, help="times each statement is used, with other names and answers")
    ap.add_argument("--squad", type=int, default=15000, help="questions from SQuAD v2")
    ap.add_argument("--kept", type=float, default=0.15, help="share of the pairs that `distill.py` uses for the other tasks")
    ap.add_argument("--epochs", type=int, default=1)
    ap.add_argument("--lr", type=float, default=8e-5)
    ap.add_argument("--batch-size", type=int, default=48)
    ap.add_argument("--seed", type=int, default=11)
    ap.add_argument("--checkpoint", type=Path, help="where to keep the state of the run; it goes on from there if the file exists")
    args = ap.parse_args()
    rng = random.Random(args.seed)
    torch.manual_seed(args.seed)
    torch.set_flush_denormal(True)
    tok = AutoTokenizer.from_pretrained(args.base)
    model = load(args.base, attn_implementation="eager")
    for module in model.modules():
        if isinstance(module, torch.nn.Dropout):
            module.p = 0.0

    dev = [i for i in task.read_items(task.HERE / "dev.txt") if i[0] == "en"]
    checks = {"dev": task.handwritten(dev, task.DEV_NAMES, 1, random.Random(1)), "phrases": phrases(["en"], dev, 900, random.Random(4), "phrases-dev.txt")}
    pool = base.generate_disjoint_supersedes_eval(random.Random(1041))

    def evaluate():
        out = {k: task.report(k, model, tok, rows) for k, rows in checks.items()}
        out["banks"] = ask_banks(model, tok, task.HERE / "banks-dev.txt")
        out["two memories"] = task.relations("two memories", model, tok, pool)
        out["intent"] = task.kinds(model, tok, list(task.intent_dev(["en"])))
        return out

    print("before:")
    report = {"args": {k: str(v) if isinstance(v, Path) else v for k, v in vars(args).items()}, "before": evaluate()}
    items, squad = list(task.read_items(task.HERE / "en.txt")), parquet("rajpurkar/squad_v2", None, "train")
    parts = {
        "memories": contrasted(list(memories(task.HERE / "memories.txt")), args.copies, rng),
        "SQuAD": passages(squad, args.squad, rng) + sentences(squad, args.squad, rng),
        "statements": task.handwritten(items, task.NAMES, 2, rng),
        "of a kind": task.siblings(["en"], task.NAMES, {"en": [q for i in items for q in i[3]]}, 4, rng),
        "kept": kept(items, squad, args.kept, rng),
    }
    for k, part in parts.items():
        print(f"  {k}: {len(part)} pairs, " + ", ".join(f"{sum(r[2] == c for r in part)} {name}" for c, name in ((1, "answered"), (0, "open"), (OWN, "as before"))))
    rows = [r for part in parts.values() for r in part]
    encoded = task.encode(tok, rows, 192)
    label = torch.tensor([r[2] for r in rows])
    own = (label == OWN).nonzero()[:, 0].tolist()
    goal = torch.full((len(rows), len(base.LABELS)), 0.0075).scatter_(1, label.clamp(min=0)[:, None], 0.97)
    goal[own] = task.predict(model, [encoded[i] for i in own], tok.pad_token_id).softmax(-1)

    model.base_model.embeddings.word_embeddings.weight.requires_grad_(False)
    params = [p for p in model.parameters() if p.requires_grad]
    opt = torch.optim.AdamW(params, lr=args.lr, weight_decay=0.01)
    steps = args.epochs * ((len(rows) + args.batch_size - 1) // args.batch_size)
    sched = get_cosine_schedule_with_warmup(opt, steps // 20, steps)
    print(f"{len(rows)} pairs, {steps} steps", flush=True)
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

    for epoch in range(seen // each, args.epochs):
        model.train()
        order = rng.getstate()
        for idx in task.batches(encoded, args.batch_size, rng)[seen - epoch * each :]:
            logits = model(**task.pad(encoded, idx, tok.pad_token_id)).logits
            loss = F.kl_div(logits.log_softmax(-1), goal[idx], reduction="batchmean")
            loss.backward()
            torch.nn.utils.clip_grad_norm_(params, 1.0)
            opt.step()
            opt.zero_grad()
            sched.step()
            seen, total = seen + 1, total + loss.item()
            if seen % 250 == 0:
                print(f"  step {seen}/{steps} loss {total / 250:.4f} {time.time() - t0:.0f}s", flush=True)
                total = 0.0
                if args.checkpoint and seen % each:
                    keep(args.checkpoint, state(order))
        print(f"after epoch {epoch + 1} ({time.time() - t0:.0f}s):")
        report["after"] = evaluate()
        save(model, Path(args.base), Path(args.out), report)
        if args.checkpoint:
            keep(args.checkpoint, state(rng.getstate()))


if __name__ == "__main__":
    main()
