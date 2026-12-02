"""Split the scale corpus into the 100k store (every 10th row, order kept) and the rest, so the
100k embeddings are ready first. Run: .venv/bin/python -I py/split_wiki.py <data/wiki>"""
import pathlib
import sys

d = pathlib.Path(sys.argv[1])
with open(d / "corpus.jsonl", encoding="utf-8") as f, \
        open(d / "corpus_100k.jsonl", "w", encoding="utf-8") as a, \
        open(d / "corpus_rest.jsonl", "w", encoding="utf-8") as b:
    for i, line in enumerate(f):
        (a if i % 10 == 0 else b).write(line)
