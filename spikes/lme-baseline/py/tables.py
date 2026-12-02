"""Markdown tables from out/retrieval.json (and the paper's published baselines) -> out/retrieval.md.

Run: .venv/bin/python -I py/tables.py
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import common as C  # noqa: E402

# LongMemEval paper (arXiv 2410.10813v2), LongMemEval_M, original (uncleaned) data, K = V (no key
# expansion). Metrics@5 and @10: Recall, NDCG. Table 9 (appendix E.2) and Table 3 (Stella V5 only;
# its K = V rows differ from Table 9's Stella rows, both are listed).
PAPER = [
    ("BM25 (Table 9)", "session", (0.634, 0.516, 0.710, 0.540)),
    ("Contriever (Table 9)", "session", (0.723, 0.634, 0.823, 0.663)),
    ("Stella V5 1.5B (Table 9)", "session", (0.720, 0.594, 0.794, 0.615)),
    ("Stella V5 1.5B (Table 3)", "session", (0.706, 0.617, 0.783, 0.638)),
    ("BM25 (Table 9)", "round", (0.472, 0.352, 0.538, 0.372)),
    ("Contriever (Table 9)", "round", (0.589, 0.454, 0.747, 0.495)),
    ("Stella V5 1.5B (Table 9)", "round", (0.660, 0.498, 0.784, 0.528)),
    ("Stella V5 1.5B (Table 3)", "round", (0.582, 0.481, 0.692, 0.512)),
]

LABEL = {
    "lexical": "Lexical, as designed (FTS5 'complete' shape, list <= 50)",
    "vector": "Vector, as designed (centred codes k' = 1,600 + exact rerank, 50)",
    "hybrid": "**Hybrid, as designed** (RRF k = 60 of the two lists, top 50)",
    "hybrid_unw50": "Hybrid, frequent-term rule off (RRF of unwindowed lexical 50 + vector 50)",
    "lexical_full": "Lexical, full ranking (FTS5 BM25, all terms)",
    "vector_full": "Vector, full ranking (exact cosine)",
    "hybrid_full": "Hybrid, full ranking (RRF over both full rankings)",
    "bm25_official": "Official flat-bm25 (rank_bm25 BM25Okapi, whitespace tokens), same data",
}
ORDER = ["lexical", "vector", "hybrid", "hybrid_unw50", "lexical_full", "vector_full", "hybrid_full", "bm25_official"]
HEAD4 = ["recall_all@5", "ndcg_any@5", "recall_all@10", "ndcg_any@10"]


def f(x):
    return f"{x:.3f}"


def main():
    R = json.loads((C.OUT / "retrieval.json").read_text())
    res = R["results"]
    L = []
    n = next(iter(res.values()))["session"]["n"]
    L.append(f"Questions scored: {n} (500 minus 30 abstention minus {500 - 30 - n} without a user evidence turn, as officially).\n")
    # 1. headline, turn granularity (rounds), with turn->session aggregation
    L.append("### Turn granularity (user turns = the paper's round keys): turn level and turn->session aggregation\n")
    L.append("| Method | Turn R_all@5 | Turn NDCG@5 | Turn R_all@10 | Turn NDCG@10 | Session R_all@5 | Session NDCG@5 | Session R_all@10 | Session NDCG@10 |")
    L.append("| --- | " + " | ".join("---" for _ in range(8)) + " |")
    for m in ORDER:
        k = f"{m}@turn"
        if k in res:
            L.append(f"| {LABEL[m]} | " + " | ".join(f(res[k]["turn"]["avg"][x]) for x in HEAD4) + " | "
                     + " | ".join(f(res[k]["session"]["avg"][x]) for x in HEAD4) + " |")
    L.append("")
    L.append("### Session granularity (one document per session: its user turns joined)\n")
    L.append("| Method | R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@5 | R_any@10 |")
    L.append("| --- | --- | --- | --- | --- | --- | --- |")
    for m in ORDER:
        k = f"{m}@session"
        if k in res:
            a = res[k]["session"]["avg"]
            L.append(f"| {LABEL[m]} | " + " | ".join(f(a[x]) for x in HEAD4 + ["recall_any@5", "recall_any@10"]) + " |")
    L.append("")
    L.append("### Paper baselines (LongMemEval_M, 500 sessions per history, original data, K = V)\n")
    L.append("| Retriever | Value | Recall@5 | NDCG@5 | Recall@10 | NDCG@10 |")
    L.append("| --- | --- | --- | --- | --- | --- |")
    for name, val, v in PAPER:
        L.append(f"| {name} | {val} | " + " | ".join(f(x) for x in v) + " |")
    L.append("")
    # full grids
    for level in ("turn", "session"):
        for metric in ("recall_any", "recall_all", "ndcg_any"):
            L.append(f"### {metric}@k, {level} level\n")
            L.append("| Method / granularity | " + " | ".join(f"@{k}" for k in C.KS) + " |")
            L.append("| --- | " + " | ".join("---" for _ in C.KS) + " |")
            for gran in ("turn", "session"):
                if level == "turn" and gran == "session":
                    continue
                for m in ORDER:
                    k = f"{m}@{gran}"
                    if k in res and level in res[k]:
                        a = res[k][level]["avg"]
                        L.append(f"| {m} / {gran} | " + " | ".join(f(a[f'{metric}@{x}']) for x in C.KS) + " |")
            L.append("")
    # per type
    L.append("### Per question type: session-level recall_all@5 / @10 (turn granularity, turn->session)\n")
    types = [t for t in C.QTYPES if t in res["hybrid@turn" if "hybrid@turn" in res else "lexical@turn"]["session"]["by_type"]]
    L.append("| Method | " + " | ".join(f"{t} (n={res['lexical@turn']['session']['by_type'][t]['n']})" for t in types) + " |")
    L.append("| --- | " + " | ".join("---" for _ in types) + " |")
    for m in ORDER:
        k = f"{m}@turn"
        if k in res:
            bt = res[k]["session"]["by_type"]
            L.append(f"| {m} | " + " | ".join(f"{bt[t]['recall_all@5']:.3f} / {bt[t]['recall_all@10']:.3f}" for t in types) + " |")
    L.append("")
    d = R["diagnostics"]
    L.append("### Diagnostics\n")
    L.append("```")
    L.append(json.dumps(d, indent=1))
    L.append("```")
    C.atomic_write(C.OUT / "retrieval.md", "\n".join(L) + "\n")
    print("\n".join(L[:40]))


if __name__ == "__main__":
    main()
