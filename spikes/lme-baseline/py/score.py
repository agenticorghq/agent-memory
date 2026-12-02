"""QA accuracy per condition from judge labels, with 95 % Wilson intervals; judge agreement.

Reads judge_batches/manifest.json and judged/<name>.jsonl ({question_id, label: yes|no}). Reports
per condition: overall accuracy, per question type, task-averaged accuracy (the mean of the six
type accuracies, as print_qa_metrics.py), and abstention accuracy (the 30 '_abs' questions, which
also count in their types, as officially). With --judged2, also Cohen's kappa and raw agreement
between the two judge runs on the items both labelled.

Run: .venv/bin/python -I py/score.py [--judged judged] [--judged2 judged_run2] [--judge-batches judge_batches]
     [--out out/qa_scores.json]
"""
import argparse
import json
import os
import pathlib
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import common as C  # noqa: E402


def load_labels(judged_dir, files):
    """{(condition, question_id): 1/0}; files that are missing or invalid are skipped."""
    out, bad = {}, []
    for f in files:
        p = pathlib.Path(judged_dir) / f"{f['name']}.jsonl"
        if not p.exists():
            continue
        try:
            rows = C.read_jsonl(p)
            labels = {r["question_id"]: r["label"] for r in rows}
            assert len(labels) == len(rows) and set(labels) == set(f["question_ids"])
            assert all(v in ("yes", "no") for v in labels.values())
        except (ValueError, KeyError, AssertionError, TypeError):
            bad.append(f["name"])
            continue
        for q, v in labels.items():
            out[(f["condition"], q)] = 1 if v == "yes" else 0
    return out, bad


def acc(vals):
    k, n = sum(vals), len(vals)
    lo, hi = C.wilson(k, n)
    return {"correct": k, "n": n, "accuracy": (k / n) if n else None, "ci95": [lo, hi]}


def score(labels, qtype, conditions):
    res = {}
    for cond, want in conditions.items():
        items = {q: v for (c, q), v in labels.items() if c == cond}
        r = {"complete": len(items) == want, "labelled": len(items), "expected": want, "overall": acc(list(items.values())), "by_type": {}}
        for t in C.QTYPES:
            v = [x for q, x in items.items() if qtype[q] == t]
            if v:
                r["by_type"][t] = acc(v)
        accs = [r["by_type"][t]["accuracy"] for t in C.QTYPES if t in r["by_type"]]
        r["task_averaged"] = sum(accs) / len(accs) if accs else None
        r["abstention"] = acc([x for q, x in items.items() if C.is_abs(q)])
        r["non_abstention"] = acc([x for q, x in items.items() if not C.is_abs(q)])
        res[cond] = r
    return res


def pct(a):
    if a["n"] == 0:
        return "-"
    return f"{100 * a['accuracy']:.1f} [{100 * a['ci95'][0]:.1f}, {100 * a['ci95'][1]:.1f}] (n={a['n']})"


def markdown(res, kappa):
    lines = ["| Condition | Overall | Task-averaged | Abstention | " + " | ".join(C.QTYPES) + " |",
             "| --- | --- | --- | --- | " + " | ".join("---" for _ in C.QTYPES) + " |"]
    for cond, r in res.items():
        ta = f"{100 * r['task_averaged']:.1f}" if r["task_averaged"] is not None else "-"
        lines.append(f"| {cond}{'' if r['complete'] else ' (partial)'} | {pct(r['overall'])} | {ta} | {pct(r['abstention'])} | "
                     + " | ".join(pct(r["by_type"][t]) if t in r["by_type"] else "-" for t in C.QTYPES) + " |")
    if kappa:
        lines += ["", "| Condition | Items in both runs | Raw agreement | Cohen's kappa |", "| --- | --- | --- | --- |"]
        for cond, k in kappa.items():
            lines.append(f"| {cond} | {k['n']} | {k['agreement']:.3f} | {k['kappa']:.3f} |")
    return "\n".join(lines) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--judged", default=str(C.ROOT / "judged"))
    ap.add_argument("--judged2")
    ap.add_argument("--judge-batches", default=str(C.ROOT / "judge_batches"))
    ap.add_argument("--out", default=str(C.OUT / "qa_scores.json"))
    a = ap.parse_args()
    jm = json.loads((pathlib.Path(a.judge_batches) / "manifest.json").read_text())
    S = C.load_json(C.RAW / C.FILES["s"][0])
    qtype = {q["question_id"]: q["question_type"] for q in S}
    conditions = {c: v["questions"] for c, v in jm["conditions"].items()}
    labels, bad = load_labels(a.judged, jm["files"])
    res = score(labels, qtype, conditions)
    out = {"judged": a.judged, "results": res, "invalid_files": bad}
    kappa = {}
    if a.judged2:
        labels2, bad2 = load_labels(a.judged2, jm["files"])
        out["invalid_files_run2"] = bad2
        for cond in list(conditions) + ["all"]:
            keys = [k for k in labels if k in labels2 and (cond == "all" or k[0] == cond)]
            if keys:
                x, y = [labels[k] for k in keys], [labels2[k] for k in keys]
                kappa[cond] = {"n": len(keys), "agreement": sum(i == j for i, j in zip(x, y)) / len(keys), "kappa": C.cohen_kappa(x, y)}
        out["agreement"] = kappa
        out["results_run2"] = score(labels2, qtype, conditions)
    C.atomic_write(a.out, json.dumps(out, indent=1) + "\n")
    md = markdown(res, kappa)
    C.atomic_write(pathlib.Path(a.out).with_suffix(".md"), md)
    print(md)
    if bad:
        print("invalid judged files (ignored):", ", ".join(bad))


if __name__ == "__main__":
    main()
