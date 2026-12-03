"""QA reader batches for the I2 confirmation (plan i2-extraction, step 6), without any LLM call.

Like lme_i1_batches.py (same question set: the confirm half of the stratified split plus the confirm
half of the questions the retrieval metrics skip; same template, builder and batch files), for
conditions whose context is the dated extracted facts item (`lme_i2_pack`) followed by the I1
packing in what is left of the cap.

`--cond name=<rankings.jsonl>,<facts.jsonl>:SPEC:F` where SPEC is an I1 packing (`S2f:16000`,
or `S0f:16000`-style specs), F the facts cap in tokens (0: no facts item, the I1 context). A
facts-only condition is `SPEC` with a one-session cap, e.g. `S0:16000` with F > 0 packs no sessions.
Writes <out>/batches/<cond>_NN.jsonl, <out>/batches/manifest.json and <out>/dry_run.json (every
prompt parsed back: the facts item's lines against the engine's facts, the sessions against the
dataset verbatim and in date order, caps, label leaks, negative controls, the answer / judge round
trip through the spike's own tools). Reads untrusted data: run with `python -I`.
"""
import argparse
import glob
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import lme_i1_batches as B  # noqa: E402
import lme_i2_pack as P2  # noqa: E402


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("spike")
    ap.add_argument("--split", required=True)
    ap.add_argument("--cond", action="append", required=True, help="name=rankings.jsonl,facts.jsonl:SPEC:F (the first is the baseline)")
    ap.add_argument("--max-prompt-tokens", type=int, default=16_500)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    spike = pathlib.Path(a.spike).resolve()
    sys.dont_write_bytecode = True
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
    scored = {q["question_id"] for q in S if not C.is_abs(q["question_id"]) and C.has_user_target(q)}
    assert scored == fit | confirm and not fit & confirm
    typed = {}
    for q in S:
        if q["question_id"] not in scored:
            typed.setdefault((q["question_type"], C.is_abs(q["question_id"])), []).append(q["question_id"])
    extra = set()
    for _, ids in sorted(typed.items()):
        extra |= set(B.shuffle_split(ids, B.SEED)[1])
    groups = {}
    for q in S:
        qid = q["question_id"]
        if qid in confirm:
            groups[qid] = "scored"
        elif qid in extra:
            groups[qid] = "abstention" if C.is_abs(qid) else "unscored"
    order = [q["question_id"] for q in S if q["question_id"] in groups]

    conds = {}
    for c in a.cond:
        name, rest = c.split("=", 1)
        paths, spec_f = rest.split(":", 1)
        spec, _, f = spec_f.rpartition(":")
        rpath, _, fpath = paths.partition(",")
        conds[name] = (rpath, fpath, P.parse(spec), int(f))
    batches = out / "batches"
    if batches.exists():
        shutil.rmtree(batches)
    batches.mkdir(parents=True)
    manifest = {
        "template": "official LongMemEval reader (chain-of-note, json history), via the spike's py/templates.py; extracted facts are one retrieved history item (lme_i2_pack)",
        "facts_item": {"header": P2.HEADER, "role": "assistant", "session_date": "the question date", "position": "first", "line": "- YYYY-MM-DD: <fact text>"},
        "tokens_rule": "approximate: ceil(chars / 4)", "batch_size": MB.BATCH,
        "split": {"seed": B.SEED, "how": "stratified by question type; confirm half", "scored_confirm": len(confirm),
                  "extra_confirm": {g: sum(v == g for v in groups.values()) for g in ("abstention", "unscored")}},
        "groups": {qid: groups[qid] for qid in order}, "conditions": {}, "files": [],
    }
    loaded = {}
    for cond, (rpath, fpath, p, f) in conds.items():
        ranking = {r["question_id"]: r["ranked"] for r in C.read_jsonl(rpath)}
        facts = {r["question_id"]: r["facts"] for r in C.read_jsonl(fpath)} if fpath else {}
        loaded[cond] = (ranking, facts)
        rows, infos = [], {}
        for qid in order:
            q = Sq[qid]
            items, info = P2.pack(C, MB, T, q, ranking[qid], facts.get(qid, []), p["spec"], f)
            infos[qid] = info
            rows.append({"question_id": qid, "question_type": q["question_type"], "prompt": T.reader_prompt(MB.history(items), q["question_date"], q["question"])})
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
            inc = set(infos[qid]["included"]) | set(infos[qid]["fact_turns"])
            ins = {i.rsplit("_", 1)[0] for i in inc}
            cov.append((bool(gold & inc), gold <= inc, bool(gs & ins), gs <= ins))
        manifest["conditions"][cond] = {
            "questions": n, "files": len(files), "approx_input_tokens": sum(toks_all),
            "approx_tokens_per_prompt": {"min": min(toks_all), "median": sorted(toks_all)[n // 2], "mean": round(sum(toks_all) / n), "max": max(toks_all)},
            "est_output_tokens": {"planning_mean": n * MB.READER_OUT_MEAN, "max": n * MB.READER_OUT_MAX},
            "selection": {"packing": p["spec"], "facts_cap_tokens": f, "history_cap_tokens": p["cap"],
                          "facts_per_prompt_mean": round(sum(i["facts"] for i in infos.values()) / n, 2),
                          "sessions_or_rounds_per_prompt_mean": round(sum(i["rounds"] for i in infos.values()) / n, 2),
                          "ranking": str(pathlib.Path(rpath).resolve()), "facts": str(pathlib.Path(fpath).resolve()) if fpath else None,
                          "evidence_in_prompt_scored_confirm_text_or_facts": {
                              "questions": len(cov), "any_evidence_turn": round(sum(x[0] for x in cov) / len(cov), 4),
                              "all_evidence_turns": round(sum(x[1] for x in cov) / len(cov), 4),
                              "any_evidence_session": round(sum(x[2] for x in cov) / len(cov), 4),
                              "all_evidence_sessions": round(sum(x[3] for x in cov) / len(cov), 4)}},
        }
    first = next(iter(conds))
    b0 = manifest["conditions"][first]["approx_input_tokens"]
    manifest["token_cost_change"] = {f"{c}_over_{first}": round(manifest["conditions"][c]["approx_input_tokens"] / b0, 3) for c in conds}
    C.atomic_write(batches / "manifest.json", json.dumps(manifest, indent=1) + "\n")
    report = dry_run(a, conds, loaded, manifest, Sq, C, MB, T, VP, agent_io, P, out)
    (out / "dry_run.json").write_text(json.dumps(report, indent=1) + "\n")
    print(json.dumps({"conditions": manifest["conditions"], "token_cost_change": manifest["token_cost_change"],
                      "dry_run": {k: v for k, v in report.items() if k != "failures"}, "failures": report["failures"][:10]}, indent=1))
    print("DRY RUN PASSED" if not report["failures"] else f"DRY RUN FAILED ({len(report['failures'])})")
    sys.exit(1 if report["failures"] else 0)


def check_prompt(R, VP, T, C, r, tk, q, ranked, facts, p, f):
    """The session checks of lme_i1_batches on the history without the facts item, and the facts item's own."""
    qid, pr = r["question_id"], r["prompt"]
    tag = f"{p['spec']}+F{f}/{qid}"
    suffix = f"\n\nCurrent Date: {q['question_date']}\nQuestion: {q['question']}\nAnswer (step by step):"
    if not (R.check(pr.startswith(T.READER_PREFIX), f"{tag}: template prefix") and R.check(pr.endswith(suffix), f"{tag}: date/question suffix")):
        return
    hist = pr[len(T.READER_PREFIX):-len(suffix)]
    R.check(T.reader_prompt(hist, q["question_date"], q["question"]) == pr, f"{tag}: not the template around the history")
    blocks = VP.parse_history(hist)
    if not R.check(blocks is not None and len(blocks) > 0 or (blocks == [] and False), f"{tag}: history does not parse"):
        return
    R.check(len(hist) <= p["cap"] * C.CHARS_PER_TOKEN, f"{tag}: history over the cap")
    rest = blocks
    lines_ok = {P2.fact_line(x) for x in facts if x.get("valid_from") is not None}
    if blocks[0][2] and blocks[0][2][0].get("content", "").startswith(P2.HEADER):
        num, date, entry = blocks[0]
        R.check(f > 0, f"{tag}: a facts item with no facts cap")
        R.check(num == 1 and date == q["question_date"] and len(entry) == 1 and entry[0]["role"] == "assistant", f"{tag}: facts item shape")
        body = entry[0]["content"].split("\n")
        R.check(body[0] == P2.HEADER and len(body) > 1, f"{tag}: facts header")
        R.check(all(l in lines_ok for l in body[1:]), f"{tag}: a fact line the engine did not retrieve")
        dates = [l[2:12] for l in body[1:]]
        R.check(dates == sorted(dates), f"{tag}: fact lines not in date order")
        R.check(len(T.session_block(1, date, entry)) <= f * C.CHARS_PER_TOKEN, f"{tag}: facts item over its cap")
        rest = blocks[1:]
    if rest:
        h2 = "".join(T.session_block(i + 1, d, e) for i, (_, d, e) in enumerate(rest))
        pr2 = T.reader_prompt(h2, q["question_date"], q["question"])
        B.check_session_prompt(R, VP, T, C, {**r, "prompt": pr2}, tk, q, ranked, p)
    for bad in ("has_answer", "answer_session_ids", "question_type", "haystack_session_ids"):
        R.check(bad not in pr, f"{tag}: label field {bad!r} in prompt")


def dry_run(a, conds, loaded, manifest, Sq, C, MB, T, VP, A, P, out):
    R = VP.Report()
    batches = out / "batches"
    stats = {"prompts": 0, "with_facts_item": 0, "files": 0}
    want = list(manifest["groups"])
    for cond, (rpath, fpath, p, f) in conds.items():
        ranking, facts = loaded[cond]
        files = [x for x in manifest["files"] if x["condition"] == cond]
        seen = []
        for i, fl in enumerate(files):
            rows = C.read_jsonl(batches / f"{fl['name']}.jsonl")
            stats["files"] += 1
            R.check(len(rows) == (len(want) - MB.BATCH * (len(files) - 1) if i == len(files) - 1 else MB.BATCH), f"{fl['name']}: {len(rows)} rows")
            R.check(all(set(r) == {"question_id", "question_type", "prompt"} for r in rows), f"{fl['name']}: unexpected fields")
            R.check([r["question_id"] for r in rows] == fl["question_ids"], f"{fl['name']}: ids differ from the manifest")
            toks = [C.est_tokens(r["prompt"]) for r in rows]
            R.check(sum(toks) == fl["approx_tokens"], f"{fl['name']}: token count differs from the manifest")
            seen += fl["question_ids"]
            for r, tk in zip(rows, toks):
                stats["prompts"] += 1
                stats["with_facts_item"] += P2.HEADER in r["prompt"]
                check_prompt(R, VP, T, C, r, tk, Sq[r["question_id"]], ranking[r["question_id"]], facts.get(r["question_id"], []), p, f)
                R.check(tk <= a.max_prompt_tokens, f"{cond}/{r['question_id']}: {tk} tokens over {a.max_prompt_tokens}")
        R.check(seen == want, f"{cond}: ids do not cover the confirm set in dataset order")
    split = json.load(open(a.split))
    R.check(not set(want) & set(split["fit"]), "a fit-half question is in the batches")
    # Negative controls on the last condition that has a facts item.
    last = [c for c, v in conds.items() if v[3] > 0 and v[2].get("n", 0) > 0][-1]
    _, _, lp, lf = conds[last]
    lrank, lfacts = loaded[last]
    rows = C.read_jsonl(batches / f"{last}_01.jsonl")
    r = next(x for x in rows if P2.HEADER in x["prompt"] and len(str(Sq[x["question_id"]]["answer"])) >= 4 and not C.is_abs(x["question_id"]))
    q = Sq[r["question_id"]]
    fl = r["prompt"].split("\n- ", 2)
    mutants = {
        "has_answer flag": r["prompt"].replace('"role": "user", ', '"role": "user", "has_answer": true, ', 1),
        "edited fact": r["prompt"].replace("\\n- 20", "\\n- 21", 1),
        "invented fact": r["prompt"].replace(P2.HEADER + "\\n", P2.HEADER + "\\n- 2023-01-01: The user owns a unicorn.\\n", 1),
        "facts item over its cap": r["prompt"].replace(P2.HEADER + "\\n", P2.HEADER + "\\n" + "- 2023-01-01: x\\n" * (lf * 4), 1),
        "wrong question date": r["prompt"].replace(f"Current Date: {q['question_date']}", "Current Date: 2099/01/01 (Thu) 00:00"),
        "edited turn": r["prompt"].replace('"role": "user", "content": "', '"role": "user", "content": "X', 1),
    }
    caught = {}
    for name, mp in mutants.items():
        N = VP.Report()
        check_prompt(N, VP, T, C, {**r, "prompt": mp}, C.est_tokens(mp), q, lrank[r["question_id"]], lfacts.get(r["question_id"], []), lp, lf)
        caught[name] = bool(N.fail)
        R.check(N.fail, f"negative control not caught: {name}")
    tmp = pathlib.Path(tempfile.mkdtemp(prefix="i2_dry_"))
    try:
        root = tmp / "root"
        shutil.copytree(batches, root / "batches")
        for cond in conds:
            got = sorted(glob.glob(str(root / "batches" / f"{cond}_[0-9][0-9].jsonl")))
            R.check(len(got) == len([x for x in manifest["files"] if x["condition"] == cond]), f"runner glob finds {len(got)} {cond} files")
            for b in got:
                rows = A.load_batch(b)
                for k, row in enumerate(rows):
                    err, _, _ = A.put_value(b, row["question_id"], "synthetic answer" if k % 2 else "I don't know.", A.default_out(b), rows)
                    R.check(err is None, f"put rejected: {err}")
                R.check(len(A.done_ids(b, A.default_out(b))) == len(rows), f"{b}: answers not all saved")
        R.check((root / "answers" / f"{list(conds)[-1]}_01.jsonl").exists(), "assembled answers missing")
        spike_py = pathlib.Path(C.__file__).resolve().parent
        res = subprocess.run([sys.executable, "-I", str(spike_py / "make_judge_batches.py"), "--answers", str(root / "answers"),
                              "--batches", str(root / "batches"), "--out", str(root / "judge_batches")], capture_output=True, text=True)
        R.check(res.returncode == 0, f"make_judge_batches failed: {res.stdout[-200:]}{res.stderr[-200:]}")
        jm = json.loads((root / "judge_batches" / "manifest.json").read_text())
        R.check(set(jm["conditions"]) == set(conds), "judge batches do not cover every condition")
        R.check(sum(v["questions"] for v in jm["conditions"].values()) == len(conds) * len(want), "judge batches miss questions")
        stats["judge_files"] = len(jm["files"])
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    return {"questions_per_condition": len(want), "stats": stats, "negative_controls_caught": caught, "failures": R.fail}


if __name__ == "__main__":
    main()
