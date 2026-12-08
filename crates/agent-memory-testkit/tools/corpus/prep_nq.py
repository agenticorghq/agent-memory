"""Quality set: a ~100k-passage subset of BEIR NQ that keeps every passage judged relevant.

Inputs (downloaded, untrusted): BEIR/nq corpus and queries parquet, BEIR/nq-qrels test.tsv.
Subset = (1) every passage in the test qrels, (2) hard negatives: other passages of the same
Wikipedia articles (titles), at most HARD_PER_TITLE per title, nearest by passage id,
(3) uniform random passages to fill up to N. The order (= rowid = "time") is a seeded random
permutation, so relevant passages carry no recency signal.

Writes <out>/corpus.jsonl ({"rid", "id", "title", "text", "emb"}), queries.jsonl ({"qid", "text"}),
qrels.tsv (qid, rid, score).

Run: .venv/bin/python -I py/prep_nq.py <corpus.parquet> <queries.parquet> <test.tsv> <out_dir> [N]
"""
import collections
import json
import pathlib
import random
import re
import sys

import pyarrow.parquet as pq

SEED = 20261202
HARD_PER_TITLE = 10


def num(doc_id):
    return int(re.sub(r"\D", "", doc_id))


def main():
    corpus_p, queries_p, qrels_p, out = sys.argv[1:5]
    n_target = int(sys.argv[5]) if len(sys.argv) > 5 else 100_000
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    rng = random.Random(SEED)

    qrels = collections.defaultdict(dict)
    with open(qrels_p, encoding="utf-8") as f:
        next(f)
        for line in f:
            q, d, s = line.rstrip("\n").split("\t")
            qrels[q][d] = int(s)
    rel_docs = {d for ds in qrels.values() for d in ds}

    t = pq.read_table(corpus_p, columns=["_id", "title", "text"])
    ids = t.column("_id").to_pylist()
    titles = t.column("title").to_pylist()
    print("corpus", len(ids), "relevant", len(rel_docs))
    by_title = collections.defaultdict(list)
    for i, (d, ti) in enumerate(zip(ids, titles)):
        by_title[ti].append(i)
    idx_of = {d: i for i, d in enumerate(ids)}

    chosen = set(idx_of[d] for d in rel_docs)
    rel_titles = {titles[idx_of[d]] for d in rel_docs}
    hard = 0
    for ti in sorted(rel_titles):
        members = by_title[ti]
        rel_here = [i for i in members if ids[i] in rel_docs]
        others = [i for i in members if ids[i] not in rel_docs]
        others.sort(key=lambda i: min(abs(i - r) for r in rel_here))
        for i in others[:HARD_PER_TITLE]:
            if i not in chosen:
                chosen.add(i)
                hard += 1
    print("titles", len(rel_titles), "hard negatives", hard)
    while len(chosen) < n_target:
        chosen.add(rng.randrange(len(ids)))
    chosen = sorted(chosen)
    rng.shuffle(chosen)

    texts = t.column("text")
    rid_of = {}
    lens = []
    with open(out / "corpus.jsonl", "w", encoding="utf-8") as f:
        for rid, i in enumerate(chosen, start=1):
            text = texts[i].as_py()
            title = titles[i]
            rid_of[ids[i]] = rid
            lens.append(len(text.encode()))
            f.write(json.dumps({"rid": rid, "id": ids[i], "title": title, "text": text,
                                "emb": f"{title} {text}"}, ensure_ascii=False) + "\n")
    lens.sort()
    print("passages", len(chosen), "bytes median", lens[len(lens) // 2], "p90", lens[int(len(lens) * .9)])

    q = pq.read_table(queries_p, columns=["_id", "text"])
    n_q = 0
    with open(out / "queries.jsonl", "w", encoding="utf-8") as f:
        for qid, text in zip(q.column("_id").to_pylist(), q.column("text").to_pylist()):
            if qid in qrels:
                f.write(json.dumps({"qid": qid, "text": text}, ensure_ascii=False) + "\n")
                n_q += 1
    with open(out / "qrels.tsv", "w", encoding="utf-8") as f:
        for qid, ds in qrels.items():
            for d, s in ds.items():
                f.write(f"{qid}\t{rid_of[d]}\t{s}\n")
    print("queries", n_q)


if __name__ == "__main__":
    main()
