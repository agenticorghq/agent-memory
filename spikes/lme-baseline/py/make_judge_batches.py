"""Turns reader answers into judge batches with the official evaluate_qa.py prompts.

For every condition whose reader batches are all answered (answers/<condition>_<nn>.jsonl present
and valid), builds judge_batches/<condition>_<nn>.jsonl, 50 items each, rows
{question_id, question_type, condition, prompt}, in dataset order. The prompt is
get_anscheck_prompt(question_type, question, gold answer, reader answer, abstention='_abs' in id)
from src/evaluation/evaluate_qa.py at the pinned commit (py/templates.py), per question type,
including the abstention template. Judge sub-agents write judged/<name>.jsonl with
{question_id, label: "yes"|"no"} (py/agent_io.py). Also writes judge_batches/manifest.json.

Run: .venv/bin/python -I py/make_judge_batches.py [--answers answers] [--batches batches] [--out judge_batches]
     [--conditions hybrid,oracle] [--allow-partial]
"""
import argparse
import datetime as dt
import hashlib
import json
import os
import pathlib
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import common as C  # noqa: E402
import templates as T  # noqa: E402

JUDGE_BATCH = 50


def load_answers(path, want_ids):
    """Returns {question_id: answer} if the file is complete and valid, else None."""
    try:
        rows = C.read_jsonl(path)
    except (OSError, ValueError):
        return None
    got = {}
    for r in rows:
        if not isinstance(r, dict) or not isinstance(r.get("answer"), str) or not r["answer"].strip() or r.get("question_id") in got:
            return None
        got[r["question_id"]] = r["answer"]
    return got if set(got) == set(want_ids) else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--answers", default=str(C.ROOT / "answers"))
    ap.add_argument("--batches", default=str(C.ROOT / "batches"))
    ap.add_argument("--out", default=str(C.ROOT / "judge_batches"))
    ap.add_argument("--conditions")
    ap.add_argument("--allow-partial", action="store_true", help="judge the answered batches of incomplete conditions too")
    a = ap.parse_args()
    man = json.loads((pathlib.Path(a.batches) / "manifest.json").read_text())
    S = {q["question_id"]: q for q in C.load_json(C.RAW / C.FILES["s"][0])}
    conds = a.conditions.split(",") if a.conditions else list(man["conditions"])
    out = pathlib.Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    jm = {"created": dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds"),
          "template": f"{C.LME_REPO}/blob/{C.LME_COMMIT}/src/evaluation/evaluate_qa.py get_anscheck_prompt",
          "label_rule_official": "'yes' in response.lower(), temperature 0, max_tokens 10, judge gpt-4o-2024-08-06",
          "judged_output": "judged/<name>.jsonl, rows {question_id, label: yes|no}",
          "batch_size": JUDGE_BATCH, "conditions": {}, "files": []}
    for cond in conds:
        files = [f for f in man["files"] if f["condition"] == cond]
        items, missing, src = [], [], {}
        for f in files:
            p = pathlib.Path(a.answers) / f"{f['name']}.jsonl"
            ans = load_answers(p, f["question_ids"])
            if ans is None:
                missing.append(f["name"])
                continue
            src[f["name"]] = hashlib.sha256(p.read_bytes()).hexdigest()
            for qid in f["question_ids"]:
                q = S[qid]
                items.append({"question_id": qid, "question_type": q["question_type"], "condition": cond,
                              "prompt": T.judge_prompt(q["question_type"], q["question"], q["answer"], ans[qid], C.is_abs(qid))})
        if missing and not a.allow_partial:
            print(f"{cond}: skipped, reader batches not complete: {', '.join(missing)}")
            continue
        if not items:
            print(f"{cond}: no answered batches")
            continue
        for old in out.glob(f"{cond}_[0-9][0-9].jsonl"):
            old.unlink()
        names = []
        for b in range(0, len(items), JUDGE_BATCH):
            part = items[b:b + JUDGE_BATCH]
            name = f"{cond}_{b // JUDGE_BATCH + 1:02d}"
            C.write_jsonl(out / f"{name}.jsonl", part)
            toks = [C.est_tokens(r["prompt"]) for r in part]
            jm["files"].append({"name": name, "file": f"judge_batches/{name}.jsonl", "condition": cond, "questions": len(part),
                                "question_ids": [r["question_id"] for r in part], "approx_tokens": sum(toks), "max_prompt_tokens": max(toks)})
            names.append(name)
        jm["conditions"][cond] = {"questions": len(items), "files": len(names), "partial": bool(missing), "unanswered_batches": missing,
                                  "approx_input_tokens": sum(f["approx_tokens"] for f in jm["files"] if f["condition"] == cond),
                                  "answers_sha256": src}
        print(f"{cond}: {len(items)} items in {len(names)} judge batches"
              + (f" (partial: {len(missing)} reader batches unanswered)" if missing else ""))
    prev = out / "manifest.json"
    if prev.exists():  # keep conditions built earlier and not rebuilt now
        old = json.loads(prev.read_text())
        for cond, v in old.get("conditions", {}).items():
            if cond not in jm["conditions"]:
                jm["conditions"][cond] = v
                jm["files"] += [f for f in old["files"] if f["condition"] == cond]
    jm["approx_input_tokens_total"] = sum(v["approx_input_tokens"] for v in jm["conditions"].values())
    C.atomic_write(out / "manifest.json", json.dumps(jm, indent=1) + "\n")


if __name__ == "__main__":
    main()
