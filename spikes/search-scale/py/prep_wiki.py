"""Scale set: ~1M short, memory-like sentences from Simple English Wikipedia (20231101.simple).

Sentences are split with a simple rule (end punctuation followed by space and an upper-case letter,
digit or quote), kept if 45-300 bytes, at least 4 words, ending in . ! or ?, exact duplicates
(case-folded) removed. A seeded uniform sample of N + Q sentences is kept in dump order (page ids
grow roughly with creation time, so rowid order is a plausible "time" order); Q of them are held out
as queries. The 100k store is every 10th corpus row (order preserved).

Writes <out>/corpus.jsonl ({"rid", "text"}), queries.jsonl ({"qid", "text"}).

Run: .venv/bin/python -I py/prep_wiki.py <train.parquet> <out_dir> [N] [Q]
"""
import json
import pathlib
import random
import re
import sys

import pyarrow.parquet as pq

SEED = 20261202
SPLIT = re.compile(r'(?<=[.!?])\s+(?=["\'(A-Z0-9])')


def main():
    src, out = sys.argv[1:3]
    n = int(sys.argv[3]) if len(sys.argv) > 3 else 1_000_000
    nq = int(sys.argv[4]) if len(sys.argv) > 4 else 1_000
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    t = pq.read_table(src, columns=["text"])
    seen = set()
    sents = []
    for doc in t.column("text").to_pylist():
        for para in doc.split("\n"):
            para = para.strip()
            if not para:
                continue
            for s in SPLIT.split(para):
                s = s.strip()
                b = len(s.encode())
                if b < 45 or b > 300 or s[-1] not in ".!?" or len(s.split()) < 4:
                    continue
                k = s.casefold()
                if k in seen:
                    continue
                seen.add(k)
                sents.append(s)
    print("sentences after filter + dedupe", len(sents))
    rng = random.Random(SEED)
    keep = sorted(rng.sample(range(len(sents)), min(len(sents), n + nq)))
    held = set(rng.sample(range(len(keep)), nq))
    lens = []
    rid = 0
    with open(out / "corpus.jsonl", "w", encoding="utf-8") as fc, \
            open(out / "queries.jsonl", "w", encoding="utf-8") as fq:
        for j, i in enumerate(keep):
            s = sents[i]
            if j in held:
                fq.write(json.dumps({"qid": f"w{j}", "text": s}, ensure_ascii=False) + "\n")
            else:
                rid += 1
                lens.append(len(s.encode()))
                fc.write(json.dumps({"rid": rid, "text": s}, ensure_ascii=False) + "\n")
    lens.sort()
    print("corpus", rid, "bytes p10/median/p90", lens[len(lens) // 10], lens[len(lens) // 2],
          lens[int(len(lens) * .9)])


if __name__ == "__main__":
    main()
