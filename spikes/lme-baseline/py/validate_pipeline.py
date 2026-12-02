"""Dry run of the whole QA pipeline with no LLM. Must pass before any Haiku run.

Checks
  1. Templates: py/templates.py's reader template and the five judge templates are string
     literals of the pinned official files (parsed with `ast`, never executed), if the official
     repository is checked out under data/ext/LongMemEval.
  2. Batches: every file in batches/manifest.json exists and parses; rows are exactly
     {question_id, question_type, prompt}; 25 per file (the last one the remainder); ids unique and
     covering the condition's full set (hybrid, oracle: the 500 questions; fullctx_sample: the seeded
     sample, recomputed); token counts equal the manifest's; hybrid history <= 6,000 tokens; every
     prompt within the reader's context (1M tokens for Claude Haiku 5.5).
  3. Prompts: each is exactly the official template around a history made of verbatim dataset
     turns: the question date and the question are in place, every history block parses, its date
     and turns equal a session of that question's history (S file; oracle file for `oracle`), in
     chronological order; hybrid blocks are rounds of the top-10 ranked turns (the last one possibly
     cut with the "[truncated]" mark); oracle blocks are exactly the evidence sessions; fullctx blocks
     exactly the whole history. No `has_answer` or other label field, and no gold answer outside
     the history (gold answer text that a user or assistant turn itself contains is evidence, and
     is only counted).
  4. Synthetic run, in data/dryrun/ (wiped first): reader answers = the gold answer for every other
     question and "I don't know." for the rest, saved through agent_io (an interrupted batch, a
     malformed file and a stray temp file are planted, and status.py must report them, then the
     batches are completed and status.py must report all done); make_judge_batches.py must build
     the official judge prompt for every item; synthetic judge labels (yes when a non-abstention
     question got its gold answer or an abstention question got "I don't know.") go through
     agent_io; score.py must reproduce the expected accuracies exactly, and Cohen's kappa against a
     second label set with every 7th label flipped must equal the value computed here.

Run: .venv/bin/python -I py/validate_pipeline.py      (exit code 0 = pass; summary in out/dry_run.json)
"""
import argparse
import ast
import json
import os
import pathlib
import shutil
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import agent_io  # noqa: E402
import common as C  # noqa: E402
import make_batches as MB  # noqa: E402
import templates as T  # noqa: E402

CONTEXT_LIMIT = 1_000_000 - 10_000   # Claude Haiku 5.5 context minus room for instructions and output
IDK = "I don't know."
PY = [sys.executable, "-I"]
HERE = pathlib.Path(__file__).resolve().parent


class Report:
    def __init__(self):
        self.fail, self.info = [], {}

    def check(self, ok, msg):
        if not ok:
            self.fail.append(msg)
        return ok


def check_templates(R):
    ext = C.DATA / "ext" / "LongMemEval" / "src"
    if not ext.exists():
        R.info["templates"] = "official repository not checked out; template check skipped"
        return

    def literals(path):
        tree = ast.parse(path.read_text(encoding="utf-8"))
        return {n.value for n in ast.walk(tree) if isinstance(n, ast.Constant) and isinstance(n.value, str)}
    gen = literals(ext / "generation" / "run_generation.py")
    ev = literals(ext / "evaluation" / "evaluate_qa.py")
    R.check(T.READER_TEMPLATE in gen, "reader template is not a literal of run_generation.py")
    n = 0
    for task in C.QTYPES:
        R.check(T.judge_prompt(task, "{}", "{}", "{}") in ev, f"judge template for {task} differs from evaluate_qa.py")
        n += 1
    R.check(T.judge_prompt("multi-session", "{}", "{}", "{}", abstention=True) in ev, "abstention judge template differs")
    blk = T.session_block(7, "D", [{"role": "user", "content": "x"}])
    R.check(blk == '\n### Session 7:\nSession Date: D\nSession Content:\n\n[{"role": "user", "content": "x"}]\n', "session block format")
    R.info["templates"] = f"reader template and the judge prompts of the {n} question types + abstention match the official source at {C.LME_COMMIT[:12]}"


def parse_history(h):
    lines = h.split("\n")
    if (len(lines) - 1) % 6 or lines[-1] != "":
        return None
    out = []
    for b in range(0, len(lines) - 1, 6):
        g = lines[b:b + 6]
        if g[0] != "" or not g[1].startswith("### Session ") or not g[1].endswith(":") or not g[2].startswith("Session Date: ") \
                or g[3] != "Session Content:" or g[4] != "":
            return None
        try:
            entry = json.loads(g[5])
        except ValueError:
            return None
        out.append((int(g[1][12:-1]), g[2][14:], entry))
    return out


def turns_ok(entry):
    return isinstance(entry, list) and entry and all(isinstance(t, dict) and set(t) == {"role", "content"} and t["role"] in ("user", "assistant")
                                                     and isinstance(t["content"], str) for t in entry)


def check_batches(R, bdir):
    man = json.loads((bdir / "manifest.json").read_text())
    S = C.load_json(C.RAW / C.FILES["s"][0])
    Sq = {q["question_id"]: q for q in S}
    O = {q["question_id"]: q for q in C.load_json(C.RAW / C.FILES["oracle"][0])}
    ranking = {r["question_id"]: r["ranked"] for r in C.read_jsonl(C.ROOT / man["conditions"]["hybrid"]["selection"]["ranking"])}
    expected = {"hybrid": set(Sq), "oracle": set(Sq), "fullctx_sample": MB.fullctx_ids(S)}
    R.check(set(man["conditions"]) == set(expected), "conditions differ from hybrid/oracle/fullctx_sample")
    R.check(sorted(expected["fullctx_sample"]) == man["conditions"]["fullctx_sample"]["sample"]["question_ids"], "fullctx sample differs from the seed")
    stats = {"prompts": 0, "gold_in_history": 0, "frame_leaks": 0, "files": 0, "hybrid_cut_rounds": 0}
    for cond, want in expected.items():
        files = [f for f in man["files"] if f["condition"] == cond]
        seen = []
        for i, f in enumerate(files):
            p = bdir / f"{f['name']}.jsonl"
            if not R.check(p.exists(), f"{f['name']}: file missing"):
                continue
            try:
                rows = C.read_jsonl(p)
            except ValueError:
                R.check(False, f"{f['name']}: does not parse")
                continue
            stats["files"] += 1
            last = i == len(files) - 1
            R.check(len(rows) == (len(want) - MB.BATCH * (len(files) - 1) if last else MB.BATCH), f"{f['name']}: {len(rows)} rows")
            R.check(all(set(r) == {"question_id", "question_type", "prompt"} for r in rows), f"{f['name']}: unexpected fields")
            ids = [r["question_id"] for r in rows]
            R.check(ids == f["question_ids"], f"{f['name']}: ids differ from the manifest")
            seen += ids
            toks = [C.est_tokens(r["prompt"]) for r in rows]
            R.check(sum(toks) == f["approx_tokens"], f"{f['name']}: token count differs from the manifest")
            for r, tk in zip(rows, toks):
                stats["prompts"] += 1
                check_prompt(R, cond, r, tk, Sq[r["question_id"]], O[r["question_id"]], ranking.get(r["question_id"]), stats)
        R.check(len(seen) == len(set(seen)), f"{cond}: duplicate question ids")
        R.check(set(seen) == want, f"{cond}: ids do not cover the condition's question set ({len(set(seen) & want)}/{len(want)})")
    R.info["batches"] = stats
    # negative controls: the prompt checks must catch planted leaks and edits
    rows = C.read_jsonl(bdir / f"{[f for f in man['files'] if f['condition'] == 'oracle'][0]['name']}.jsonl")
    r = next(x for x in rows if len(str(Sq[x["question_id"]]["answer"])) >= 4 and not C.is_abs(x["question_id"]))
    q = Sq[r["question_id"]]
    mutants = {
        "has_answer flag": r["prompt"].replace('"role": "user", ', '"role": "user", "has_answer": true, ', 1),
        "gold answer in the frame": r["prompt"].replace("\nCurrent Date: ", f"\nAnswer hint: {q['answer']}\nCurrent Date: ", 1),
        "edited turn": r["prompt"].replace('"content": "', '"content": "X', 1),
        "wrong question date": r["prompt"].replace(f"Current Date: {q['question_date']}", "Current Date: 2099/01/01 (Thu) 00:00"),
    }
    caught = {}
    for name, mp in mutants.items():
        N = Report()
        check_prompt(N, "oracle", {**r, "prompt": mp}, C.est_tokens(mp), q, O[r["question_id"]], None, dict(stats))
        caught[name] = bool(N.fail)
        R.check(N.fail, f"negative control not caught: {name}")
    R.info["negative_controls_caught"] = caught


def check_prompt(R, cond, r, tk, q, oq, ranked, stats):
    qid, p = r["question_id"], r["prompt"]
    tag = f"{cond}/{qid}"
    R.check(r["question_type"] == q["question_type"], f"{tag}: question_type")
    R.check(tk <= CONTEXT_LIMIT, f"{tag}: prompt over the reader context ({tk} tokens)")
    suffix = f"\n\nCurrent Date: {q['question_date']}\nQuestion: {q['question']}\nAnswer (step by step):"
    if not (R.check(p.startswith(T.READER_PREFIX), f"{tag}: template prefix") and R.check(p.endswith(suffix), f"{tag}: date/question suffix")):
        return
    hist = p[len(T.READER_PREFIX):-len(suffix)]
    R.check(T.reader_prompt(hist, q["question_date"], q["question"]) == p, f"{tag}: not the template around the history")
    blocks = parse_history(hist)
    if not R.check(blocks is not None and len(blocks) > 0, f"{tag}: history does not parse"):
        return
    R.check([b[0] for b in blocks] == list(range(1, len(blocks) + 1)), f"{tag}: session numbering")
    R.check(all(turns_ok(b[2]) for b in blocks), f"{tag}: turn fields")
    for bad in ("has_answer", "answer_session_ids", "question_type", "haystack_session_ids"):
        R.check(bad not in p, f"{tag}: label field {bad!r} in prompt")
    src = oq if cond == "oracle" else q
    sessions = [(d, [{k: v for k, v in t.items() if k != "has_answer"} for t in s], pos)
                for pos, (d, s) in enumerate(zip(src["haystack_dates"], src["haystack_sessions"]))]
    chron = sorted(sessions, key=lambda x: (C.parse_date(x[0]), x[2]))
    if cond in ("oracle", "fullctx_sample"):
        R.check([(b[1], b[2]) for b in blocks] == [(d, e) for d, e, _ in chron], f"{tag}: history is not exactly the {'evidence' if cond == 'oracle' else 'whole'} sessions in order")
    else:
        R.check(len(blocks) <= MB.TOPK_ROUNDS, f"{tag}: more than {MB.TOPK_ROUNDS} rounds")
        R.check(len(hist) <= MB.HISTORY_CAP_TOKENS * C.CHARS_PER_TOKEN, f"{tag}: history over the cap")
        top = set(ranked[:MB.TOPK_ROUNDS])
        keys, cuts = [], 0
        for bi, (_, d, e) in enumerate(blocks):
            hit = None
            for dd, s, pos in sessions:
                if dd != d:
                    continue
                sid = src["haystack_session_ids"][pos]
                for ti, cid in C.official_turn_ids(sid, src["haystack_sessions"][pos]):
                    rnd = s[ti - 1:ti + 1]
                    if cid in top and (rnd == e or cut_match(rnd, e)):
                        hit = (C.parse_date(d), pos, ti)
                        cuts += rnd != e
                        break
                if hit:
                    break
            if R.check(hit is not None, f"{tag}: block {bi + 1} is not a top-{MB.TOPK_ROUNDS} round"):
                keys.append(hit)
        R.check(keys == sorted(keys), f"{tag}: rounds not in chronological order")
        R.check(cuts <= 1, f"{tag}: more than one cut round")
        stats["hybrid_cut_rounds"] += cuts
    ans = str(q["answer"])
    frame = T.READER_PREFIX + f"\n\nCurrent Date: {q['question_date']}\nQuestion: \nAnswer (step by step):"
    if len(ans) >= 4 and ans in frame:
        stats["frame_leaks"] += 1
        R.check(False, f"{tag}: gold answer in the prompt frame")
    if ans in hist:
        stats["gold_in_history"] += 1


def cut_match(rnd, e):
    if len(rnd) != len(e):
        return False
    for a, b in zip(rnd, e):
        if a == b:
            continue
        if a["role"] != b["role"] or not b["content"].endswith(MB.TRUNC_MARK) or not a["content"].startswith(b["content"][:-len(MB.TRUNC_MARK)]):
            return False
    return True


def run(cmd):
    r = subprocess.run(cmd, capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr


def dry_run(R, bdir):
    D = C.DATA / "dryrun"
    if D.exists():
        shutil.rmtree(D)
    A, J, J2, JB = D / "answers", D / "judged", D / "judged_run2", D / "judge_batches"
    man = json.loads((bdir / "manifest.json").read_text())
    S = {q["question_id"]: q for q in C.load_json(C.RAW / C.FILES["s"][0])}
    synth = {}
    for cond in man["conditions"]:
        i = 0
        for f in [f for f in man["files"] if f["condition"] == cond]:
            for qid in f["question_ids"]:
                synth[(cond, qid)] = str(S[qid]["answer"]) if i % 2 == 0 else IDK
                i += 1
    files = man["files"]
    bpath = {f["name"]: bdir / f"{f['name']}.jsonl" for f in files}
    # interrupted batch (10 of 25 saved), malformed final file, stray temp file
    f_int = next(f for f in files if f["condition"] == "hybrid")
    f_bad = next(f for f in files if f["condition"] == "oracle")
    for qid in f_int["question_ids"][:10]:
        agent_io.put_value(bpath[f_int["name"]], qid, synth[("hybrid", qid)], A)
    A.mkdir(parents=True, exist_ok=True)
    (A / f"{f_bad['name']}.jsonl").write_text('{"question_id": "x", "answer": ""}\n{broken\n')
    (A / f"{f_int['name']}.jsonl.abc123.tmp").write_text("half")
    rc, out = run(PY + [str(HERE / "status.py"), "--batches", str(bdir), "--answers", str(A), "--judge-batches", str(JB), "--judged", str(J), "--json"])
    rep = json.loads(out[:out.rindex("]") + 1])
    rows = {b["name"]: b for b in rep[0]["runs"][str(A)]["batches"]}
    R.check(rc == 1, "status.py: exit code should be 1 while batches are open")
    R.check(rows[f_int["name"]]["state"] == "partial" and rows[f_int["name"]]["saved"] == 10, "status.py: interrupted batch not reported as partial 10/25")
    R.check(rows[f_bad["name"]]["state"] == "malformed", "status.py: malformed batch not reported")
    R.check(all(b["state"] == "missing" for n, b in rows.items() if n not in (f_int["name"], f_bad["name"])), "status.py: untouched batches not missing")
    R.check(len(rep[0]["runs"][str(A)]["stray_tmp_files"]) == 1, "status.py: stray temp file not listed")
    # a resumed run answers only what is missing; one batch through the real CLI
    cli = next(f for f in files if f["condition"] == "fullctx_sample")
    for f in files:
        for qid in f["question_ids"]:
            if f is cli:
                rc, out = run(PY + [str(HERE / "agent_io.py"), "put", str(bpath[f["name"]]), qid, "--out", str(A), "--value", synth[(f["condition"], qid)]])
                R.check(rc == 0, f"agent_io put CLI failed: {out[-200:]}")
            elif not (f is f_int and qid in f_int["question_ids"][:10]):
                err, _, _ = agent_io.put_value(bpath[f["name"]], qid, synth[(f["condition"], qid)], A)
                R.check(err is None, f"put rejected: {err}")
    rc, out = run(PY + [str(HERE / "agent_io.py"), "next", str(bpath[cli["name"]]), "--out", str(A)])
    R.check(out.startswith("ALL_DONE"), "agent_io next should report ALL_DONE on a finished batch")
    rc, out = run(PY + [str(HERE / "agent_io.py"), "put", str(bpath[cli["name"]]), cli["question_ids"][0], "--out", str(A), "--value", "  "])
    R.check(rc != 0, "agent_io should reject an empty answer")
    (A / f"{f_int['name']}.jsonl.abc123.tmp").unlink()
    rc, out = run(PY + [str(HERE / "status.py"), "--batches", str(bdir), "--answers", str(A), "--judge-batches", str(JB), "--judged", str(J), "--json"])
    rep = json.loads(out[:out.rindex("]") + 1])
    R.check(all(b["state"] == "done" for b in rep[0]["runs"][str(A)]["batches"]), "status.py: reader batches not all done after completion")
    for f in files:
        got = {r["question_id"]: r["answer"] for r in C.read_jsonl(A / f"{f['name']}.jsonl")}
        R.check(got == {q: synth[(f["condition"], q)] for q in f["question_ids"]}, f"{f['name']}: assembled answers differ")
    # judge batches
    rc, out = run(PY + [str(HERE / "make_judge_batches.py"), "--answers", str(A), "--batches", str(bdir), "--out", str(JB)])
    R.check(rc == 0, f"make_judge_batches failed: {out[-300:]}")
    jm = json.loads((JB / "manifest.json").read_text())
    n_items = 0
    for cond, c in man["conditions"].items():
        R.check(jm["conditions"].get(cond, {}).get("questions") == c["questions"], f"judge batches for {cond}: wrong item count")
    expect = {}
    for f in jm["files"]:
        rows = C.read_jsonl(JB / f"{f['name']}.jsonl")
        R.check(len(rows) <= 50, f"{f['name']}: more than 50 judge items")
        for r in rows:
            n_items += 1
            q = S[r["question_id"]]
            hyp = synth[(f["condition"], r["question_id"])]
            R.check(r["prompt"] == T.judge_prompt(q["question_type"], q["question"], q["answer"], hyp, C.is_abs(r["question_id"])),
                    f"{f['name']}/{r['question_id']}: judge prompt is not the official one")
            if C.is_abs(r["question_id"]):
                R.check(r["prompt"].startswith("I will give you an unanswerable question"), f"{r['question_id']}: abstention template not used")
            ok = (hyp == IDK) if C.is_abs(r["question_id"]) else (hyp == str(q["answer"]))
            expect[(f["condition"], r["question_id"])] = ok
            jb = JB / f"{f['name']}.jsonl"
            agent_io.put_value(jb, r["question_id"], "Yes." if ok else "no", J)
            flip = (n_items % 7 == 0)
            agent_io.put_value(jb, r["question_id"], "yes" if ok != flip else "no", J2)
    rc, out = run(PY + [str(HERE / "status.py"), "--batches", str(bdir), "--answers", str(A), "--judge-batches", str(JB), "--judged", str(J), str(J2)])
    R.check(rc == 0, f"status.py: not all done after the synthetic judge runs: {out[-300:]}")
    # scoring
    so = D / "qa_scores.json"
    rc, out = run(PY + [str(HERE / "score.py"), "--judged", str(J), "--judged2", str(J2), "--judge-batches", str(JB), "--out", str(so)])
    R.check(rc == 0, f"score.py failed: {out[-300:]}")
    sc = json.loads(so.read_text())
    summary = {}
    for cond in man["conditions"]:
        items = {q: v for (c, q), v in expect.items() if c == cond}
        k, n = sum(items.values()), len(items)
        r = sc["results"][cond]
        R.check(r["overall"]["correct"] == k and r["overall"]["n"] == n and r["overall"]["accuracy"] == k / n, f"{cond}: overall accuracy not reproduced")
        lo, hi = C.wilson(k, n)
        R.check(r["overall"]["ci95"] == [lo, hi], f"{cond}: Wilson interval")
        for t in C.QTYPES:
            v = [x for q, x in items.items() if S[q]["question_type"] == t]
            if v:
                R.check(r["by_type"][t]["correct"] == sum(v) and r["by_type"][t]["n"] == len(v), f"{cond}/{t}: per-type accuracy")
        va = [x for q, x in items.items() if C.is_abs(q)]
        R.check(r["abstention"]["correct"] == sum(va) and r["abstention"]["n"] == len(va), f"{cond}: abstention accuracy")
        summary[cond] = {"expected": f"{k}/{n}", "scored": f"{r['overall']['correct']}/{r['overall']['n']}", "abstention": f"{sum(va)}/{len(va)}"}
    # kappa, computed from the confusion counts
    keys = sorted(expect)
    x = [int(expect[k]) for k in keys]
    flips = {k for i, k in enumerate(keys_in_judge_order(jm, JB)) if (i + 1) % 7 == 0}
    y = [int(expect[k]) ^ (k in flips) for k in keys]
    n = len(x)
    a11 = sum(1 for i, j in zip(x, y) if i and j)
    a00 = sum(1 for i, j in zip(x, y) if not i and not j)
    po = (a11 + a00) / n
    pe = (sum(x) / n) * (sum(y) / n) + (1 - sum(x) / n) * (1 - sum(y) / n)
    kap = (po - pe) / (1 - pe)
    R.check(abs(sc["agreement"]["all"]["kappa"] - kap) < 1e-12 and sc["agreement"]["all"]["n"] == n, "Cohen's kappa not reproduced")
    summary["kappa_all"] = {"expected": round(kap, 6), "scored": round(sc["agreement"]["all"]["kappa"], 6), "n": n, "flipped": len(flips)}
    R.info["dry_run"] = summary


def keys_in_judge_order(jm, JB):
    out = []
    for f in jm["files"]:
        for r in C.read_jsonl(JB / f"{f['name']}.jsonl"):
            out.append((f["condition"], r["question_id"]))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--batches", default=str(C.ROOT / "batches"))
    ap.add_argument("--skip-dry-run", action="store_true")
    a = ap.parse_args()
    bdir = pathlib.Path(a.batches)
    R = Report()
    check_templates(R)
    check_batches(R, bdir)
    if not a.skip_dry_run:
        dry_run(R, bdir)
    R.info["result"] = "PASS" if not R.fail else "FAIL"
    R.info["failures"] = R.fail[:50]
    R.info["n_failures"] = len(R.fail)
    if bdir.resolve() == (C.ROOT / "batches").resolve():
        C.atomic_write(C.OUT / "dry_run.json", json.dumps(R.info, indent=1) + "\n")
    print(json.dumps(R.info, indent=1))
    print("DRY RUN PASSED" if not R.fail else f"DRY RUN FAILED ({len(R.fail)} problems)")
    sys.exit(0 if not R.fail else 1)


if __name__ == "__main__":
    main()
