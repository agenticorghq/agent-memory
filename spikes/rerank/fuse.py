"""Rankings from cross-encoder scores (`rerank.py` output) and the engine's ranking:

    python -I fuse.py <engine rankings.jsonl> <scores.jsonl> <out dir> <name>

Writes <out dir>/rankings_<name>_<variant>_turn.jsonl for:
  ce       the top N in cross-encoder order, then the engine's tail
  rrfW     RRF (k = 20) of the engine rank and the cross-encoder rank, cross-encoder weight W
"""
import json
import pathlib
import sys


def main():
    eng_p, sc_p, out, name = sys.argv[1:5]
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    eng = {}
    for l in open(eng_p):
        r = json.loads(l)
        eng[r["question_id"]] = r["ranked"]
    sc = {}
    for l in open(sc_p):
        r = json.loads(l)
        sc[r["question_id"]] = dict(zip(r["ranked"], r["scores"]))
    variants = {"ce": None, "rrf1": 1.0, "rrf2": 2.0, "rrf05": 0.5}
    files = {v: open(out / f"rankings_{name}_{v}_turn.jsonl", "w") for v in variants}
    for qid, ranked in eng.items():
        s = sc.get(qid, {})
        top = [c for c in ranked if c in s]
        tail = [c for c in ranked if c not in s]
        ce_order = sorted(top, key=lambda c: -s[c])
        for v, w in variants.items():
            if w is None:
                new = ce_order
            else:
                er = {c: i + 1 for i, c in enumerate(top)}
                cr = {c: i + 1 for i, c in enumerate(ce_order)}
                new = sorted(top, key=lambda c: -(1 / (20 + er[c]) + w / (20 + cr[c])))
            files[v].write(json.dumps({"question_id": qid, "ranked": new + tail}) + "\n")
    for f in files.values():
        f.close()


if __name__ == "__main__":
    main()
