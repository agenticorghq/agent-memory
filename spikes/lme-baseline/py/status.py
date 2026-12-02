"""Which reader and judge batches are done, partial, missing or malformed (stdlib only).

  done       the batch's output file exists, parses, holds exactly the batch's ids once each,
             and every value is valid (a non-empty answer; a label "yes" or "no")
  partial    no valid output file yet, but k of n items have valid part files (agent_io.py put)
  missing    nothing written
  malformed  an output file exists but is invalid, or a part file is invalid (listed); the
             batch is re-run (its valid parts are kept, invalid ones are overwritten by `put`)
Also lists stray temp files (*.tmp) left by an interrupted write; they are never read as output.
To resume: re-run only the batches listed under "to run"; never start over.

Run: python3 -I py/status.py [--batches batches] [--answers answers] [--judge-batches judge_batches]
     [--judged judged [judged_run2 ...]] [--json]
Exit code 0 when every listed batch is done.
"""
import argparse
import json
import os
import pathlib
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import common as C  # noqa: E402


def check(out_dir, f, field):
    ok_value = (lambda v: v in ("yes", "no")) if field == "label" else (lambda v: isinstance(v, str) and v.strip() != "")
    final = pathlib.Path(out_dir) / f"{f['name']}.jsonl"
    want = f["question_ids"]
    problems = []
    if final.exists():
        try:
            rows = C.read_jsonl(final)
            ids = [r.get("question_id") for r in rows]
            if len(ids) != len(set(ids)):
                problems.append("duplicate ids")
            if set(ids) != set(want):
                problems.append(f"ids differ from batch ({len(set(ids) & set(want))}/{len(want)} match)")
            bad = [r.get("question_id") for r in rows if not ok_value(r.get(field))]
            if bad:
                problems.append(f"{len(bad)} invalid {field} values")
        except (ValueError, AttributeError) as e:
            problems.append(f"unparsable: {e.__class__.__name__}")
        if not problems:
            return "done", len(want), []
    pd = pathlib.Path(out_dir) / f"{f['name']}.parts"
    n_ok, bad_parts = 0, []
    if pd.exists():
        for q in want:
            p = pd / f"{q}.json"
            if not p.exists():
                continue
            try:
                d = json.loads(p.read_text(encoding="utf-8"))
                if d.get("question_id") == q and ok_value(d.get(field)):
                    n_ok += 1
                else:
                    bad_parts.append(q)
            except ValueError:
                bad_parts.append(q)
    if bad_parts:
        problems.append(f"invalid part files: {', '.join(bad_parts[:5])}{' ...' if len(bad_parts) > 5 else ''}")
    if problems:
        return "malformed", n_ok, problems
    return ("partial" if n_ok else "missing"), n_ok, []


def section(title, manifest_path, out_dirs, field):
    if not manifest_path.exists():
        return {"title": title, "absent": str(manifest_path)}
    man = json.loads(manifest_path.read_text())
    res = {"title": title, "runs": {}}
    for od in out_dirs:
        rows = []
        for f in man["files"]:
            state, k, problems = check(od, f, field)
            rows.append({"name": f["name"], "condition": f["condition"], "state": state, "saved": k, "total": len(f["question_ids"]), "problems": problems})
        tmp = sorted(str(p) for p in pathlib.Path(od).rglob("*.tmp")) if pathlib.Path(od).exists() else []
        res["runs"][str(od)] = {"batches": rows, "stray_tmp_files": tmp}
    return res


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--batches", default=str(C.ROOT / "batches"))
    ap.add_argument("--answers", default=str(C.ROOT / "answers"))
    ap.add_argument("--judge-batches", default=str(C.ROOT / "judge_batches"))
    ap.add_argument("--judged", nargs="+", default=[str(C.ROOT / "judged")])
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args()
    report = [section("reader", pathlib.Path(a.batches) / "manifest.json", [a.answers], "answer"),
              section("judge", pathlib.Path(a.judge_batches) / "manifest.json", a.judged, "label")]
    all_done = True
    if a.json:
        print(json.dumps(report, indent=1))
    for sec in report:
        if "absent" in sec:
            if not a.json:
                print(f"{sec['title']}: no manifest at {sec['absent']}")
            all_done = False
            continue
        for od, run in sec["runs"].items():
            by_state = {}
            for b in run["batches"]:
                by_state.setdefault(b["state"], []).append(b)
            todo = [b for b in run["batches"] if b["state"] != "done"]
            all_done &= not todo
            if a.json:
                continue
            print(f"{sec['title']} -> {od}: " + ", ".join(f"{s} {len(v)}" for s, v in sorted(by_state.items())))
            conds = sorted({b["condition"] for b in run["batches"]})
            for c in conds:
                bs = [b for b in run["batches"] if b["condition"] == c]
                print(f"  {c}: {sum(b['state'] == 'done' for b in bs)}/{len(bs)} batches done, "
                      f"{sum(b['saved'] for b in bs)}/{sum(b['total'] for b in bs)} items saved")
            for b in todo:
                extra = f" ({b['saved']}/{b['total']} saved)" if b["state"] == "partial" else ""
                extra += (" - " + "; ".join(b["problems"])) if b["problems"] else ""
                print(f"  to run: {b['name']} [{b['state']}]{extra}")
            if run["stray_tmp_files"]:
                print(f"  stray temp files (ignored, safe to delete): {len(run['stray_tmp_files'])}")
    sys.exit(0 if all_done else 1)


if __name__ == "__main__":
    main()
