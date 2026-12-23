#!/usr/bin/env python3
"""List the texts of a new blind set that are closest to older sets and to training examples.

    overlap.py histories.json banks.json... [--also DIR]... [--top N]     (needs torch and transformers, and the embedder in ~/.cache/agent-memory/models/granite-r2)

Names are masked. Read the pairs: replace an item that asks for or states the same thing, and leave questions that the
format itself makes alike ("Where does X live?"). Files on other branches are not read: name a folder of them with --also,
which reads its .rs, .py, .txt, .json and .jsonl files. N texts are listed by meaning and N by words (45).
"""

import json
import math
import re
import sys
from collections import Counter
from pathlib import Path

import torch
from transformers import AutoModel, AutoTokenizer

ROOT = Path(__file__).parents[2]
MODEL = Path("~/.cache/agent-memory/models/granite-r2").expanduser()
CODE = ["docs/plans/persona/**/*.rs", "crates/agent-memory-testkit/src/persona/**/*.rs", "tools/**/*.py"]
LINES = ["tools/train-*/**/*.txt", "crates/agent-memory-testkit/tests/data/**/*.txt"]
EXAMPLES = {".rs", ".py", ".txt", ".json", ".jsonl"}
NAME = re.compile(r"\b[^\W\d_a-z][\w’-]+(?: [^\W\d_a-z][\w’-]+)+")
COMMON = set("alex reed what which does with that from have were where when".split())


def older(new, folders):
    """{text: file} of everything written before, except the new texts themselves."""
    texts = {}
    for patterns, split in [(CODE, lambda s: re.findall(r'"((?:[^"\\\n]|\\.)*)"', s)), (LINES, lambda s: re.split(r" \| |; |\n", s))]:
        for path in sorted({p for pattern in patterns for p in ROOT.glob(pattern)}):
            for text in map(str.strip, split(path.read_text(encoding="utf-8"))):
                if len(text.split()) >= 4 and text not in new:
                    texts.setdefault(text, str(path.relative_to(ROOT)))
    quoted = lambda s: [json.loads(m) for m in re.findall(r'"(?:[^"\\\x00-\x1f]|\\["\\/bfnrt]|\\u[0-9a-fA-F]{4})*"', s)]
    sets = ROOT.glob("docs/plans/persona/*/*s.json")
    for path in sorted([*sets, *(p for folder in folders for p in Path(folder).rglob("*") if p.suffix in EXAMPLES)]):
        source = path.read_text(encoding="utf-8")
        for text in map(str.strip, re.split(r" \| |; |\t|\n", source) if path.suffix == ".txt" else quoted(source)):
            if len(text.split()) >= 4 and text not in new:
                texts.setdefault(text, str(path))
    return texts


def strings(value, path):
    if isinstance(value, str):
        if len(value.split()) >= 4:
            yield value, path
    elif isinstance(value, (dict, list)):
        for key, item in value.items() if isinstance(value, dict) else enumerate(value):
            if not str(key).startswith("capacity"):
                yield from strings(item, f"{path}.{key}")


def embed(texts, tokenizer, model):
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
    args, folders, top = sys.argv[1:], [], 45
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
    old = older(new, folders)
    names = sorted({n for h in histories for n in (h.get("name"), h.get("bridge"), h.get("continuity", {}).get("person_name")) if n}, key=len, reverse=True)
    for name in names:
        if used := [path for text, path in old.items() if name in text]:
            print(f"NAME USED BEFORE: {name} in {used[0]}")

    def mask(text):
        for name in names:
            text = text.replace(name, "Alex Reed")
        return NAME.sub("Alex Reed", re.sub(r"\{[NMXV]\}", "Alex Reed", text))

    tokenizer, model = AutoTokenizer.from_pretrained(MODEL), AutoModel.from_pretrained(MODEL).float().eval()
    texts = list(old)
    near = embed([mask(t) for t in new], tokenizer, model) @ embed([mask(t) for t in texts], tokenizer, model).T

    words = lambda text: {w for w in re.findall(r"\w+", mask(text).lower()) if len(w) > 3} - COMMON
    bags = [words(t) for t in texts]
    seen = Counter(w for bag in bags for w in bag)
    weight = lambda bag: sum(math.log(len(texts) / (1 + seen[w])) for w in bag)
    rows = []
    for i, (text, path) in enumerate(new.items()):
        cosine, j = near[i].max(0)
        bag = words(text)
        shared, k = max((weight(bag & other) / (weight(bag | other) or 1), k) for k, other in enumerate(bags))
        rows.append((path, text, float(cosine), texts[j], shared, texts[k]))
    for title, score, match in [("by meaning", 2, 3), ("by words", 4, 5)]:
        print(f"== closest {title}")
        for row in sorted(rows, key=lambda r: -r[score])[:top]:
            print(f"{row[score]:.2f} {row[0]}: {row[1]}\n     {old[row[match]]}: {row[match]}")


if __name__ == "__main__":
    main()
