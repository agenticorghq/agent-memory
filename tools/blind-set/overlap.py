#!/usr/bin/env python3
"""List the texts of a new blind set that are closest to older sets and to training examples.

    overlap.py histories.json banks.json... [--also DIR]... [--top N] [--cache FILE]
    overlap.py histories.json banks.json... --also DIR... --drop LIMIT OUT [--cache FILE]

It needs torch and transformers, and the embedder in ~/.cache/agent-memory/models/granite-r2.

Names are masked. Read the pairs: replace an item that asks for or states the same thing, and leave questions that the
format itself makes alike ("Where does X live?"). Files on other branches are not read: name a folder of them with --also,
which reads its .rs, .py, .txt, .json and .jsonl files. N texts are listed by meaning and N by words (45). --cache keeps the
vectors for the next run; that file holds the texts of the set, so don't share it.

With --drop nobody has to read the set. It compares only the --also folders and writes the places (file:line) of their texts that come close to one of the set to OUT.
Close is 0.4 or more by words, 0.75 or more by meaning, or LIMIT or more by meaning with at least one telling word in common: some short, plain sentences are near to
almost any other by meaning alone. At 0.6 this finds about four in five short texts that say the same in the same language, and fewer in another one, above all
between English and the other two. Against set 6 it listed 4 % of the lines of ways.txt, but 56 % of those of memories.txt, with 12 % of its texts: these are short, plain sentences about
people, and many share a line. Only counts are printed, and OUT holds no texts at all.
Don't delete the lines from a file whose lines refer to each other by position (`@3` in ways.txt): leave out their pairs after the positions are resolved, or the whole block.
"""

import json
import math
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

import torch
from transformers import AutoModel, AutoTokenizer

ROOT = Path(__file__).parents[2]
MODEL = Path("~/.cache/agent-memory/models/granite-r2").expanduser()
CODE = ["docs/plans/persona/**/*.rs", "crates/agent-memory-testkit/src/persona/**/*.rs", "tools/**/*.py"]
LINES = ["tools/train-*/**/*.txt", "tools/train-*/**/*.jsonl", "crates/agent-memory-testkit/tests/data/**/*.txt"]
EXAMPLES = {".rs", ".py", ".txt", ".json", ".jsonl"}
NAME = re.compile(r"\b[^\W\d_a-z][\w’-]+(?: [^\W\d_a-z][\w’-]+)+")
COMMON = set("alex reed what which does with that from have were where when".split())


WORDS_LIMIT = 0.4
SURE, SOME_WORDS = 0.75, 0.05  # with --drop: this close by meaning is enough alone, below it the texts must share some rare words


def bare(text):
    """Without the marks of the training files: `+ `, `- `, `? ` before a text and ` @3` after it."""
    return re.sub(r"^[-+=>?!#\s]+|\s+@\d+$", "", text.strip())


def pieces(line, suffix):
    """The texts in a line of a file of examples."""
    if suffix == ".txt":
        return map(bare, re.split(r" \| |; |\t| => ?>? ?", line))
    return map(bare, (json.loads(m) for m in re.findall(r'"(?:[^"\\\x00-\x1f]|\\["\\/bfnrt]|\\u[0-9a-fA-F]{4})*"', line)))


def examples(paths):
    """(text, file, line) of every text of at least four words."""
    for path in paths:
        for number, line in enumerate(path.read_text(encoding="utf-8").split("\n"), 1):
            for text in pieces(line, path.suffix):
                if len(text.split()) >= 4:
                    yield text, path, number


def in_folders(folders):
    return sorted(p for folder in folders for p in Path(folder).rglob("*") if p.suffix in EXAMPLES and p.is_file())


def older(new, folders):
    """{text: file} of everything written before, except the new texts themselves."""
    texts = {}
    for path in sorted({p for pattern in CODE for p in ROOT.glob(pattern)}):
        for text in map(bare, re.findall(r'"((?:[^"\\\n]|\\.)*)"', path.read_text(encoding="utf-8"))):
            if len(text.split()) >= 4:
                texts.setdefault(text, str(path.relative_to(ROOT)))
    lines = sorted({p for pattern in LINES for p in ROOT.glob(pattern)})
    sets = sorted(ROOT.glob("docs/plans/persona/*/*s.json"))
    for text, path, _ in examples([*lines, *sets, *in_folders(folders)]):
        texts.setdefault(text, str(path))
    return {text: path for text, path in texts.items() if text not in new}


def strings(value, path):
    if isinstance(value, str):
        if len(value.split()) >= 4:
            yield value, path
    elif isinstance(value, (dict, list)):
        for key, item in value.items() if isinstance(value, dict) else enumerate(value):
            if not str(key).startswith("capacity"):
                yield from strings(item, f"{path}.{key}")


def embed(texts, tokenizer, model, cache):
    """One vector per text. `cache` maps texts to vectors and gets the new ones."""
    if missing := [t for t in dict.fromkeys(texts) if t not in cache]:
        cache.update(zip(missing, encode(missing, tokenizer, model).half()))
    return torch.stack([cache[t] for t in texts]).float()


def encode(texts, tokenizer, model):
    order = sorted(range(len(texts)), key=lambda i: len(texts[i]))
    vectors = [None] * len(texts)
    with torch.no_grad():
        for start in range(0, len(order), 128):
            batch = order[start : start + 128]
            inputs = tokenizer([texts[i] for i in batch], padding=True, truncation=True, max_length=96, return_tensors="pt")
            cls = model(**inputs).last_hidden_state[:, 0]
            for i, vector in zip(batch, torch.nn.functional.normalize(cls, dim=-1)):
                vectors[i] = vector
    return torch.stack(vectors)


def main():
    args, folders, top, limit, kept, out = sys.argv[1:], [], 45, None, None, None
    if "--drop" in args:
        i = args.index("--drop")
        limit, out = float(args[i + 1]), Path(args[i + 2])
        del args[i : i + 3]
    if "--cache" in args:
        i = args.index("--cache")
        kept = Path(args[i + 1])
        del args[i : i + 2]
    if "--top" in args:
        i = args.index("--top")
        top = int(args[i + 1])
        del args[i : i + 2]
    while "--also" in args:
        i = args.index("--also")
        folders.append(args[i + 1])
        del args[i : i + 2]
    histories = [h for path in args for h in json.loads(Path(path).read_text(encoding="utf-8"))]
    new = dict(pair for h in histories for pair in strings(h, h.get("name") or h["agent"]))
    about = {a for h in histories for m in h.get("memories", []) for a in m["about"] if NAME.fullmatch(a)}
    names = sorted({n for h in histories for n in (h.get("name"), h.get("bridge"), h.get("continuity", {}).get("person_name")) if n} | about, key=len, reverse=True)
    if limit is None:
        old = older(new, folders)
        for name in names:
            if used := [path for text, path in old.items() if name in text]:
                print(f"NAME USED BEFORE: {name} in {used[0]}")
    else:
        places = defaultdict(set)
        for text, path, number in examples(in_folders(folders)):
            places[text].add(f"{path}:{number}")
        old = {text: "" for text in places}
    if not old:
        sys.exit(f"no texts of four words or more to compare with in {folders}")

    def mask(text):
        for name in names:
            text = text.replace(name, "Alex Reed")
        return NAME.sub("Alex Reed", re.sub(r"\{[NMXV]\}", "Alex Reed", text))

    tokenizer, model = AutoTokenizer.from_pretrained(MODEL), AutoModel.from_pretrained(MODEL).float().eval()
    texts = list(old)
    cache = torch.load(kept) if kept and kept.exists() else {}
    vectors = [embed([mask(t) for t in some], tokenizer, model, cache) for some in (new, texts)]
    if kept:
        torch.save(cache, kept)
    # Any two texts point in much the same direction (cosine 0.74). Without what all of the set share, unrelated ones are near 0.
    centre = vectors[0].mean(0)
    vectors = [torch.nn.functional.normalize(v - centre, dim=-1) for v in vectors]
    near = vectors[0] @ vectors[1].T

    words = lambda text: {w for w in re.findall(r"\w+", mask(text).lower()) if len(w) > 3} - COMMON
    bags = [words(t) for t in texts]
    seen = Counter(w for bag in bags for w in bag)
    weight = lambda bag: sum(math.log((2 + len(texts)) / (1 + seen[w])) for w in bag)
    whole, holding = [weight(bag) for bag in bags], defaultdict(list)
    for k, bag in enumerate(bags):
        for w in bag:
            holding[w].append(k)

    def by_words(text):
        """{position: share of rare words} for the older texts that have words in common with `text`."""
        bag, common = words(text), Counter()
        for w in bag:
            for k in holding[w]:
                common[k] += weight([w])
        total = weight(bag)
        return {k: shared / (total + whole[k] - shared or 1) for k, shared in common.items()}

    if limit is not None:
        close = {j for j, cosine in enumerate(near.max(0).values.tolist()) if cosine >= max(limit, SURE)}
        for text, cosines in zip(new, map(torch.Tensor.tolist, near)):
            close |= {k for k, shared in by_words(text).items() if shared >= WORDS_LIMIT or shared >= SOME_WORDS and cosines[k] >= limit}
        found = sorted({place for j in close for place in places[texts[j]]})
        out.write_text("".join(f"{place}\n" for place in found), encoding="utf-8")
        return print(f"{len(close)} of {len(texts)} texts are close to one of the {len(new)} of the set: {len(found)} places in {out}")

    rows = []
    for i, (text, path) in enumerate(new.items()):
        cosine, j = near[i].max(0)
        k, shared = max(by_words(text).items(), key=lambda row: row[1], default=(0, 0.0))
        rows.append((path, text, float(cosine), texts[j], shared, texts[k]))
    for title, score, match in [("by meaning", 2, 3), ("by words", 4, 5)]:
        print(f"== closest {title}")
        for row in sorted(rows, key=lambda r: -r[score])[:top]:
            print(f"{row[score]:.2f} {row[0]}: {row[1]}\n     {old[row[match]]}: {row[match]}")


if __name__ == "__main__":
    main()
