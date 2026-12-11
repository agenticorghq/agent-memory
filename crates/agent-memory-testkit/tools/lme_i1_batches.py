"""QA reader batches for the I1 confirmation (plan i1-answer-quality, step 7), without any LLM call.

Builds, for the **confirm half only**, the reader batches of several conditions from engine rankings
with the spike's own template and builder (`make_batches.hybrid_items` for rounds; whole-session
packing for lever 6, `lme_i1_pack.py`). A condition is `--cond name=<ranking.jsonl>:<spec>` with the
spec of `lme_i1_pack` (`20:11800` rounds and cap; `S2f:16000` the 2 best sessions whole plus rounds
to fill the cap; `D3c:12000` dense, round 47). The first `--cond` is the baseline.

The question set is the confirm half of the adapter's stratified split (seed 20261203; scored
questions) plus the confirm half of the questions the retrieval metrics skip (abstention, and the
questions whose evidence is not in a user turn), split by the same seeded generator within each
(type, abstention) group. Each question's group is in the manifest (`groups`), so a score can be
cut to the 211 scored questions or taken over all of them.

Writes <out>/batches/<cond>_NN.jsonl (25 rows each: {question_id, question_type, prompt}),
<out>/batches/manifest.json (files, token estimates, cost, selection, coverage of the context) and
<out>/dry_run.json: the dry run (every prompt parsed back into verbatim dataset turns by the spike's
own `check_prompt`, caps and rounds, negative controls, a synthetic answer / judge-batch round trip
through the spike's `agent_io` and `make_judge_batches`, and the runner's glob).

Reads untrusted data: run with `python -I`. The spike's files are only read.
Run: spikes/lme-baseline/.venv/bin/python -I crates/agent-memory-testkit/tools/lme_i1_batches.py \
         spikes/lme-baseline --split split.json --base-ranking <hybrid.jsonl> --best-ranking <best.jsonl> \
         --best-rounds 20 --best-cap 12000 --out /home/user/lme-e2/qa_i1
"""
import argparse
import contextlib
import glob
import io
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile

SEED = 20_261_203
M64 = (1 << 64) - 1


def shuffle_split(ids, seed):
    """The adapter's `split`: sorted ids, splitmix64 Fisher-Yates, first half (rounded down) fits."""
    ids = sorted(ids)
    state = seed

    def nxt():
        nonlocal state
        state = (state + 0x9E3779B97F4A7C15) & M64
        z = state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & M64
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & M64
        return z ^ (z >> 31)

    for i in range(len(ids) - 1, 0, -1):
        j = nxt() % (i + 1)
        ids[i], ids[j] = ids[j], ids[i]
    half = len(ids) // 2
    return ids[:half], ids[half:]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("spike")
    ap.add_argument("--split", required=True)
    ap.add_argument("--cond", action="append", required=True, help="name=ranking.jsonl:spec (the first is the baseline)")
    ap.add_argument("--max-prompt-tokens", type=int, default=16_500)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    spike = pathlib.Path(a.spike).resolve()
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))  # lme_i1_pack (trusted)
    sys.path.insert(0, str(spike / "py"))
    import common as C  # noqa: E402
    import make_batches as MB  # noqa: E402
    import templates as T  # noqa: E402
    import validate_pipeline as VP  # noqa: E402
    import agent_io  # noqa: E402
    import lme_i1_pack as P  # noqa: E402

    out = pathlib.Path(a.out).resolve()
    S = C.load_json(C.RAW / C.FILES["s"][0])
    Sq = {q["question_id"]: q for q in S}
    split = json.load(open(a.split))
    fit, confirm = set(split["fit"]), set(split["confirm"])

    # The confirm half: scored questions from the split file, the rest by the same seeded split.
    scored = {q["question_id"] for q in S if not C.is_abs(q["question_id"]) and C.has_user_target(q)}
    assert scored == fit | confirm and not fit & confirm, "the split file does not cover the scored questions"
    groups = {}
    typed = {}
    for q in S:
        if q["question_id"] in scored:
            continue
        key = (q["question_type"], C.is_abs(q["question_id"]))
        typed.setdefault(key, []).append(q["question_id"])
    extra_confirm = set()
    for key, ids in sorted(typed.items()):
        _, c = shuffle_split(ids, SEED)
        extra_confirm |= set(c)
    for q in S:
        qid = q["question_id"]
        if qid in confirm:
            groups[qid] = "scored"
        elif qid in extra_confirm:
            groups[qid] = "abstention" if C.is_abs(qid) else "unscored"
    # The same generator reproduces the adapter's stratified split of the scored questions.
    by_type = {}
    for qid in scored:
        by_type.setdefault(Sq[qid]["question_type"], []).append(qid)
    re_fit, re_conf = set(), set()
    for t, ids in sorted(by_type.items()):
        f, c = shuffle_split(ids, SEED)
        re_fit |= set(f)
        re_conf |= set(c)
    assert (re_fit, re_conf) == (fit, confirm), "the Python split differs from the adapter's"
    order = [q["question_id"] for q in S if q["question_id"] in groups]

    conds = {}
    for c in a.cond:
        name, rest = c.split("=", 1)
        path, spec = rest.rsplit(":", 2)[0], ":".join(rest.rsplit(":", 2)[1:])
        conds[name] = (path, P.parse(spec))
    batches = out / "batches"
    if batches.exists():
        shutil.rmtree(batches)
    batches.mkdir(parents=True)
    manifest = {
        "template": "official LongMemEval reader (chain-of-note, json history), via the spike's py/templates.py and make_batches.hybrid_items",
        "tokens_rule": "approximate: ceil(chars / 4)",
        "batch_size": MB.BATCH,
        "split": {"seed": SEED, "how": "stratified by question type; confirm half", "scored_confirm": len(confirm),
                  "extra_confirm": {g: sum(v == g for v in groups.values()) for g in ("abstention", "unscored")}},
        "groups": {qid: groups[qid] for qid in order},
        "conditions": {}, "files": [],
    }
    info_of = {}
    for cond, (ranking_path, p) in conds.items():
        ranking = {r["question_id"]: r["ranked"] for r in C.read_jsonl(ranking_path)}
        rows, infos = [], {}
        for qid in order:
            q = Sq[qid]
            items, info = P.pack(C, MB, T, q, ranking[qid], p)
            infos[qid] = info
            rows.append({"question_id": qid, "question_type": q["question_type"],
                         "prompt": T.reader_prompt(MB.history(items), q["question_date"], q["question"])})
        info_of[cond] = infos
        files, toks_all = [], []
        for b in range(0, len(rows), MB.BATCH):
            part = rows[b:b + MB.BATCH]
            name = f"{cond}_{b // MB.BATCH + 1:02d}"
            C.write_jsonl(batches / f"{name}.jsonl", part)
            toks = [C.est_tokens(r["prompt"]) for r in part]
            toks_all += toks
            files.append({"name": name, "file": f"batches/{name}.jsonl", "condition": cond, "questions": len(part),
                          "question_ids": [r["question_id"] for r in part], "approx_tokens": sum(toks), "max_prompt_tokens": max(toks)})
        manifest["files"] += files
        n = len(rows)
        cov = []
        for qid in order:
            if groups[qid] != "scored":
                continue
            q = Sq[qid]
            gold = {cid for sid, s in zip(q["haystack_session_ids"], q["haystack_sessions"]) for _, cid in C.official_turn_ids(sid, s) if "answer" in cid}
            gs = {g.rsplit("_", 1)[0] for g in gold}
            inc = set(infos[qid]["included"])
            ins = {i.rsplit("_", 1)[0] for i in inc}
            cov.append((bool(gold & inc), gold <= inc, bool(gs & ins), gs <= ins))
        manifest["conditions"][cond] = {
            "questions": n, "files": len(files), "approx_input_tokens": sum(toks_all),
            "approx_tokens_per_prompt": {"min": min(toks_all), "median": sorted(toks_all)[n // 2], "mean": round(sum(toks_all) / n), "max": max(toks_all)},
            "est_output_tokens": {"planning_mean": n * MB.READER_OUT_MEAN, "max": n * MB.READER_OUT_MAX},
            "est_cost_usd_one_call_per_question_haiku": MB.cost(toks_all, MB.READER_OUT_MEAN),
            "selection": {"packing": p["spec"], "granularity": {"sessions": "whole sessions (best first, date order) then rounds", "dense": "retrieved user turns grouped per session (the top hits as rounds)"}.get(p["kind"], "round (retrieved user turn + next turn)"),
                          "history_cap_tokens": p["cap"],
                          "ranking": str(pathlib.Path(ranking_path).resolve()),
                          "rounds_or_sessions_per_question_mean": round(sum(i["rounds"] for i in infos.values()) / n, 2),
                          "questions_with_a_cut_round": sum(i["cut"] for i in infos.values()),
                          "evidence_in_prompt_scored_confirm": {
                              "questions": len(cov), "any_evidence_turn": round(sum(x[0] for x in cov) / len(cov), 4),
                              "all_evidence_turns": round(sum(x[1] for x in cov) / len(cov), 4),
                              "any_evidence_session": round(sum(x[2] for x in cov) / len(cov), 4),
                              "all_evidence_sessions": round(sum(x[3] for x in cov) / len(cov), 4)}},
        }
    first = next(iter(conds))
    b0 = manifest["conditions"][first]["approx_input_tokens"]
    manifest["token_cost_change"] = {f"{c}_over_{first}": round(manifest["conditions"][c]["approx_input_tokens"] / b0, 3) for c in conds}
    manifest["token_cost_change"]["context_cap_tokens"] = {c: v[1]["cap"] for c, v in conds.items()}
    C.atomic_write(batches / "manifest.json", json.dumps(manifest, indent=1) + "\n")

    report = dry_run(a, conds, manifest, Sq, C, MB, T, VP, agent_io, out)
    (out / "dry_run.json").write_text(json.dumps(report, indent=1) + "\n")
    print(json.dumps({"conditions": manifest["conditions"], "split": manifest["split"], "token_cost_change": manifest["token_cost_change"],
                      "dry_run": {k: v for k, v in report.items() if k != "failures"}, "failures": report["failures"][:10]}, indent=1))
    print("DRY RUN PASSED" if not report["failures"] else f"DRY RUN FAILED ({len(report['failures'])})")
    sys.exit(1 if report["failures"] else 0)


def check_session_prompt(R, VP, T, C, r, tk, q, ranked, p):
    """The checks of `check_prompt` for a whole-session or dense packing: every block is a session of
    the question's history (whole, or its turns in order for a round fill or a dense block), verbatim,
    in date order."""
    qid, pr = r["question_id"], r["prompt"]
    tag = f"{p['spec']}/{qid}"
    R.check(r["question_type"] == q["question_type"], f"{tag}: question_type")
    suffix = f"\n\nCurrent Date: {q['question_date']}\nQuestion: {q['question']}\nAnswer (step by step):"
    if not (R.check(pr.startswith(T.READER_PREFIX), f"{tag}: template prefix") and R.check(pr.endswith(suffix), f"{tag}: date/question suffix")):
        return
    hist = pr[len(T.READER_PREFIX):-len(suffix)]
    R.check(T.reader_prompt(hist, q["question_date"], q["question"]) == pr, f"{tag}: not the template around the history")
    blocks = VP.parse_history(hist)
    if not R.check(blocks is not None and len(blocks) > 0, f"{tag}: history does not parse"):
        return
    R.check([b[0] for b in blocks] == list(range(1, len(blocks) + 1)), f"{tag}: session numbering")
    R.check(all(VP.turns_ok(b[2]) for b in blocks), f"{tag}: turn fields")
    for bad in ("has_answer", "answer_session_ids", "question_type", "haystack_session_ids"):
        R.check(bad not in pr, f"{tag}: label field {bad!r} in prompt")
    R.check(len(hist) <= p["cap"] * C.CHARS_PER_TOKEN, f"{tag}: history over the cap")
    ranked_pos = set()
    cid_pos = {}
    for pos, (sid, s) in enumerate(zip(q["haystack_session_ids"], q["haystack_sessions"])):
        for _, cid in C.official_turn_ids(sid, s):
            cid_pos[cid] = pos
    ranked_pos = {cid_pos[c] for c in ranked if c in cid_pos}
    keys = []
    for bi, (_, d, e) in enumerate(blocks):
        hit = None
        for pos, (dd, s) in enumerate(zip(q["haystack_dates"], q["haystack_sessions"])):
            if dd != d or pos not in ranked_pos:
                continue
            full = [{k: v for k, v in t.items() if k != "has_answer"} for t in s]
            it = iter(full)
            if all(any(t == u for u in it) for t in e):  # the block's turns, in order, are the session's
                hit = (C.parse_date(d), pos)
                break
        if R.check(hit is not None, f"{tag}: block {bi + 1} is not a retrieved session's turns"):
            keys.append(hit)
    R.check([k[0] for k in keys] == sorted(k[0] for k in keys), f"{tag}: blocks not in date order")
    ans = str(q["answer"])
    if len(ans) >= 4 and ans in T.READER_PREFIX + f"\n\nCurrent Date: {q['question_date']}\nQuestion: \nAnswer (step by step):":
        R.check(False, f"{tag}: gold answer in the prompt frame")


def check_any(R, VP, T, C, MB, cond_p, r, tk, q, ranked, stats):
    if cond_p["kind"] == "rounds":
        MB.TOPK_ROUNDS, MB.HISTORY_CAP_TOKENS = cond_p["rounds"], cond_p["cap"]
        VP.check_prompt(R, "hybrid", r, tk, q, None, ranked, stats)
    else:
        check_session_prompt(R, VP, T, C, r, tk, q, ranked, cond_p)


def dry_run(a, conds, manifest, Sq, C, MB, T, VP, A, out):
    R = VP.Report()
    batches = out / "batches"
    stats = {"prompts": 0, "gold_in_history": 0, "frame_leaks": 0, "hybrid_cut_rounds": 0, "files": 0}
    want = list(manifest["groups"])
    for cond, (ranking_path, p) in conds.items():
        ranking = {r["question_id"]: r["ranked"] for r in C.read_jsonl(ranking_path)}
        files = [f for f in manifest["files"] if f["condition"] == cond]
        seen = []
        for i, f in enumerate(files):
            rows = C.read_jsonl(batches / f"{f['name']}.jsonl")
            stats["files"] += 1
            R.check(len(rows) == (len(want) - MB.BATCH * (len(files) - 1) if i == len(files) - 1 else MB.BATCH), f"{f['name']}: {len(rows)} rows")
            R.check(all(set(r) == {"question_id", "question_type", "prompt"} for r in rows), f"{f['name']}: unexpected fields")
            R.check([r["question_id"] for r in rows] == f["question_ids"], f"{f['name']}: ids differ from the manifest")
            toks = [C.est_tokens(r["prompt"]) for r in rows]
            R.check(sum(toks) == f["approx_tokens"], f"{f['name']}: token count differs from the manifest")
            seen += f["question_ids"]
            for r, tk in zip(rows, toks):
                stats["prompts"] += 1
                check_any(R, VP, T, C, MB, p, r, tk, Sq[r["question_id"]], ranking[r["question_id"]], stats)
                R.check(tk <= a.max_prompt_tokens, f"{cond}/{r['question_id']}: {tk} tokens over {a.max_prompt_tokens}")
        R.check(seen == want, f"{cond}: ids do not cover the confirm set in dataset order")
    # The confirm set is disjoint from the fit half.
    split = json.load(open(a.split))
    R.check(not set(want) & set(split["fit"]), "a fit-half question is in the batches")
    # Negative controls on the last condition's prompts.
    last = list(conds)[-1]
    lpath, lp = conds[last]
    last_rank = {r["question_id"]: r["ranked"] for r in C.read_jsonl(lpath)}
    rows = C.read_jsonl(batches / f"{last}_01.jsonl")
    r = next(x for x in rows if len(str(Sq[x["question_id"]]["answer"])) >= 4 and not C.is_abs(x["question_id"]))
    q = Sq[r["question_id"]]
    mutants = {
        "has_answer flag": r["prompt"].replace('"role": "user", ', '"role": "user", "has_answer": true, ', 1),
        "gold answer in the frame": r["prompt"].replace("\nCurrent Date: ", f"\nAnswer hint: {q['answer']}\nCurrent Date: ", 1),
        "edited turn": r["prompt"].replace('"content": "', '"content": "X', 1),
        "wrong question date": r["prompt"].replace(f"Current Date: {q['question_date']}", "Current Date: 2099/01/01 (Thu) 00:00"),
        "history over the cap": r["prompt"].replace("\nCurrent Date: ", "\n" + "x" * (lp["cap"] * 4) + "\nCurrent Date: ", 1),
    }
    caught = {}
    for name, mp in mutants.items():
        N = VP.Report()
        check_any(N, VP, T, C, MB, lp, {**r, "prompt": mp}, C.est_tokens(mp), q, last_rank[r["question_id"]], dict(stats))
        caught[name] = bool(N.fail)
        R.check(N.fail, f"negative control not caught: {name}")
    # A synthetic reader / judge round trip through the spike's agent_io and make_judge_batches, and the
    # runner's glob (lme_api_run.items): batches/<cond>_NN.jsonl and judge_batches/<cond>_NN.jsonl.
    tmp = pathlib.Path(tempfile.mkdtemp(prefix="i1_dry_"))
    try:
        root = tmp / "root"
        shutil.copytree(batches, root / "batches")
        for cond in conds:
            got = sorted(glob.glob(str(root / "batches" / f"{cond}_[0-9][0-9].jsonl")))
            R.check(len(got) == len([f for f in manifest["files"] if f["condition"] == cond]), f"runner glob finds {len(got)} {cond} files")
            for b in got:
                rows = A.load_batch(b)
                interrupted = cond == list(conds)[0] and b.endswith("_01.jsonl")
                for k, row in enumerate(rows):
                    if interrupted and k >= 10:
                        break
                    err, _, _ = A.put_value(b, row["question_id"], "synthetic answer" if k % 2 else "I don't know.", A.default_out(b), rows)
                    R.check(err is None, f"put rejected: {err}")
                done = A.done_ids(b, A.default_out(b))
                R.check(len(done) == (10 if interrupted else len(rows)), f"{b}: {len(done)} saved")
                if interrupted:  # resume: only the missing are left, then the file is assembled
                    for row in rows[10:]:
                        A.put_value(b, row["question_id"], "synthetic answer", A.default_out(b), rows)
                    R.check(len(A.done_ids(b, A.default_out(b))) == len(rows), "resume did not complete the batch")
        R.check((root / "answers" / f"{list(conds)[-1]}_01.jsonl").exists(), "assembled answers missing")
        spike_py = pathlib.Path(C.__file__).resolve().parent
        res = subprocess.run([sys.executable, "-I", str(spike_py / "make_judge_batches.py"), "--answers", str(root / "answers"),
                              "--batches", str(root / "batches"), "--out", str(root / "judge_batches")], capture_output=True, text=True)
        R.check(res.returncode == 0, f"make_judge_batches failed: {res.stdout[-200:]}{res.stderr[-200:]}")
        jm = json.loads((root / "judge_batches" / "manifest.json").read_text())
        R.check(set(jm["conditions"]) == set(conds), "judge batches do not cover both conditions")
        R.check(sum(v["questions"] for v in jm["conditions"].values()) == len(conds) * len(want), "judge batches miss questions")
        stats["judge_files"] = len(jm["files"])
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    return {"questions_per_condition": len(want), "stats": stats, "negative_controls_caught": caught, "failures": R.fail}


if __name__ == "__main__":
    main()
