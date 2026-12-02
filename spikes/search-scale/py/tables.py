"""Prints the result tables of RESULTS.md from out/*.json. Run: python3 -I py/tables.py [out_dir]"""
import json
import pathlib
import sys

OUT = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "out")


def load(name):
    p = OUT / name
    return json.loads(p.read_text()) if p.exists() else None


def f(x, d=3):
    return "-" if x is None else f"{x:.{d}f}"


def recall_table():
    print("### Recall@50 against exact cosine (mean over queries; p5 in brackets)\n")
    sets = [(t, k) for t in ("wiki_100k", "wiki_1m", "nq") for k in ("recall", "recall_q2")]
    cols = [(t, k, load(f"vec_{t}.json")) for t, k in sets]
    cols = [(t, k, d) for t, k, d in cols if d and k in d]
    names = sorted({v for _, k, d in cols for v in d[k]}, key=lambda s: (s.split("/")[0], int(s.split("/k")[1])))
    print("| Variant / k' | " + " | ".join(f"{t} {'held-out' if k == 'recall' else 'NQ questions'}" for t, k, _ in cols) + " |")
    print("| --- |" + " --- |" * len(cols))
    for n in names:
        row = []
        for _, k, d in cols:
            r = d[k].get(n)
            row.append("-" if r is None else f"{r['recall50']:.3f} ({r['recall50_p5']:.2f})")
        print(f"| {n} | " + " | ".join(row) + " |")
    print()


def latency_table():
    print("### Vector latency, single thread (p50 / p95 ms)\n")
    for t in ("wiki_100k", "wiki_1m"):
        d = load(f"vec_{t}.json")
        if not d or "latency" not in d:
            continue
        print(f"{t}: resident index load {f(d.get('resident_index_load_ms'), 0)} ms, SQLite file {f(d.get('sqlite_file_mb'), 0)} MB\n")
        print("| Shape | total | parts | load |")
        print("| --- | --- | --- | --- |")
        for name, v in d["latency"].items():
            parts = [f"{k} {s['p50_ms']:.2f} / {s['p95_ms']:.2f}" for k, s in v.items() if isinstance(s, dict)]
            tot = parts[0]
            print(f"| {name} | {tot} | {'; '.join(parts[1:])} | {v['load1']:.2f} |")
        if "hnsw" in d:
            h = d["hnsw"]
            print(f"\nHNSW (hnsw_rs, M={h['m']}, ef_construction={h['ef_construction']}): build {h['build_s']:.1f} s on {h['threads']} threads, RSS +{h['rss_growth_mib']:.0f} MiB")
            for k, v in h.items():
                if k.startswith("ef"):
                    if isinstance(v, dict):
                        print(f"- {k}: recall@50 {v['recall50']:.3f}, {v['latency']['p50_ms']:.2f} / {v['latency']['p95_ms']:.2f} ms (load {v['load1']:.2f})")
        print()


def lex_tables():
    for t in ("wiki_100k", "wiki_1m"):
        d = load(f"lex_{t}.json")
        if not d or "latency" not in d:
            continue
        ts = d["term_stats"]
        print(f"### Lexical latency {t}: {ts['rows']} rows, frequent > {ts['threshold_docs']} docs ({ts['frequent_terms']} terms)\n")
        print("| Query set | n | median matches | unwindowed | windowed (design) | windowed, core rank | budget 1 % | complete c200 | overlap@10 windowed / complete | load |")
        print("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |")
        for name, v in d["latency"].items():
            if "unwindowed" not in v:
                continue
            s = lambda k: f"{v[k]['p50_ms']:.2f} / {v[k]['p95_ms']:.2f}" if k in v else "-"
            print(f"| {name} | {v['n']} | {v['matches_median']} | {s('unwindowed')} | {s('windowed')} | {s('windowed_core_rank')} | {s('budget_1pct')} | {s('complete_c200')} | {v['overlap10']:.2f} / {v.get('overlap10_complete', 0):.2f} | {v['load1']:.2f} |")
        wp = d["latency"].get("window_parts_frequent_only_derived")
        if wp:
            print(f"\nWindow alone (frequent_only_derived): rowids only {wp['rowids_only']['p50_ms']:.2f} / {wp['rowids_only']['p95_ms']:.2f} ms; rowids + bm25() {wp['rowids_bm25']['p50_ms']:.2f} / {wp['rowids_bm25']['p95_ms']:.2f} ms")
        print()
    d = load("lex_nq.json")
    if d and "quality" in d:
        q = d["quality"]
        print(f"### Quality set (NQ subset): classes {d.get('quality_classes')}, {d['term_stats']}\n")
        groups = ["all", "mixed", "frequent_only", "low_overlap", "high_overlap"]
        variants = sorted({k.split("/", 1)[1] for k in q})
        print("| Variant | " + " | ".join(f"{g} NDCG@10 / R@10" for g in groups) + " |")
        print("| --- |" + " --- |" * len(groups))
        for v in variants:
            row = []
            for g in groups:
                r = q.get(f"{g}/{v}")
                row.append("-" if r is None else f"{r['ndcg10']:.4f} / {r['recall10']:.4f} (n={r['n']})")
            print(f"| {v} | " + " | ".join(row) + " |")
        print()


recall_table()
latency_table()
lex_tables()
