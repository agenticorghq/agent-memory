"""QA reader batches for the I3 confirmation (plan i3-fixes), without any LLM call.

Like lme_i2_batches.py (same question set: the confirm half of the stratified split plus the confirm
half of the questions the retrieval metrics skip; same template, builder and batch files), for
conditions whose context has each extracted fact as its own dated history item, placed in date order
among the packed sessions (`lme_i3_pack`; the I2 notes block is gone).

`--cond name=<rankings.jsonl>,<facts.jsonl>:SPEC:F[:MODE]` where SPEC is an I1 packing (`S2f:16000`,
or `S0f:16000`-style specs), F the facts cap in tokens (0: no facts, the I1 context) and MODE `items`
(default) or `day`, optionally followed by round-25 flags joined with `+`: `rel` (every date line says
how many days before the question it is) and `marks` (facts of one claim marked newest / older),
e.g. `items+rel+marks` (`lme_i4_pack`). A facts-only condition is `SPEC` with a one-session cap, e.g. `S0:16000` with
F > 0 packs no sessions.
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
import lme_i3_pack as P2  # noqa: E402
import lme_i4_pack as P4  # noqa: E402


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
        parts = spec_f.split(":")
        mode, flags = "items", set()
        if parts[-1].split("+")[0] in ("items", "day"):
            mode, *fl = parts.pop().split("+")
            flags = set(fl)
            assert flags <= {"rel", "marks"}, f"--cond {c}: unknown flags {flags}"
        spec, f = ":".join(parts[:-1]), parts[-1]
        rpath, _, fpath = paths.partition(",")
        conds[name] = (rpath, fpath, P.parse(spec), int(f), mode, flags)
    batches = out / "batches"
    if batches.exists():
        shutil.rmtree(batches)
    batches.mkdir(parents=True)
    manifest = {
        "template": "official LongMemEval reader (chain-of-note, json history), via the spike's py/templates.py; each extracted fact is a retrieved history item of its own (lme_i3_pack)",
        "facts_item": {"prefix": P2.NOTE, "role": "assistant", "session_date": "the fact's own date (valid_from) in the dataset's session-date format", "position": "in date order among the sessions", "content": "Note: <fact text>"},
        "tokens_rule": "approximate: ceil(chars / 4)", "batch_size": MB.BATCH,
        "split": {"seed": B.SEED, "how": "stratified by question type; confirm half", "scored_confirm": len(confirm),
                  "extra_confirm": {g: sum(v == g for v in groups.values()) for g in ("abstention", "unscored")}},
        "groups": {qid: groups[qid] for qid in order}, "conditions": {}, "files": [],
    }
    loaded = {}
    for cond, (rpath, fpath, p, f, mode, flags) in conds.items():
        ranking = {r["question_id"]: r["ranked"] for r in C.read_jsonl(rpath)}
        facts = {r["question_id"]: r["facts"] for r in C.read_jsonl(fpath)} if fpath else {}
        loaded[cond] = (ranking, facts)
        rows, infos = [], {}
        for qid in order:
            q = Sq[qid]
            items, info = P2.pack(C, MB, T, q, ranking[qid], facts.get(qid, []), p["spec"], f, mode)
            items = P4.annotate(items, q["question_date"], facts.get(qid, []), "rel" in flags, "marks" in flags)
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
            "selection": {"packing": p["spec"], "facts_cap_tokens": f, "facts_mode": mode, "flags": sorted(flags), "history_cap_tokens": p["cap"],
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


def is_fact_block(entry, mode):
    """A history item that is a fact: one assistant turn whose content is the note prefix (`items`) or the notes header (`day`)."""
    prefix = P2.NOTE if mode == "items" else "Notes:\n- "
    return len(entry) == 1 and entry[0].get("role") == "assistant" and entry[0].get("content", "").startswith(prefix)


def check_prompt(R, VP, T, C, r, tk, q, ranked, facts, p, f, mode="items", flags=frozenset()):
    """The session checks of lme_i1_batches on the history without the fact items, and the fact items' own:
    every fact is an engine-retrieved fact's text under that fact's own date (the dataset's date format),
    the facts fit their cap, and facts and sessions together are in date order and numbered 1..n."""
    qid, pr = r["question_id"], r["prompt"]
    tag = f"{p['spec']}+F{f}/{qid}"
    suffix = f"\n\nCurrent Date: {q['question_date']}\nQuestion: {q['question']}\nAnswer (step by step):"
    if not (R.check(pr.startswith(T.READER_PREFIX), f"{tag}: template prefix") and R.check(pr.endswith(suffix), f"{tag}: date/question suffix")):
        return
    hist = pr[len(T.READER_PREFIX):-len(suffix)]
    R.check(T.reader_prompt(hist, q["question_date"], q["question"]) == pr, f"{tag}: not the template around the history")
    blocks = VP.parse_history(hist)
    if not R.check(blocks is not None and len(blocks) > 0, f"{tag}: history does not parse"):
        return
    R.check([b[0] for b in blocks] == list(range(1, len(blocks) + 1)), f"{tag}: item numbering")
    # The cap holds for the packed items; round-25 annotations (relative dates, marks) add a few
    # tokens per item on top, bounded by --max-prompt-tokens.
    plain = hist
    if flags:
        plain = "".join(T.session_block(n, P4.strip_date(d, q["question_date"]) if "rel" in flags and d[22:] == P4.age_phrase(d[:22], q["question_date"]) else d,
                                        [{"role": "assistant", "content": P2.NOTE + P4.strip_mark(e[0]["content"][len(P2.NOTE):])}] if is_fact_block(e, mode) and mode == "items" else e)
                        for n, d, e in blocks)
    R.check(len(plain) <= p["cap"] * C.CHARS_PER_TOKEN, f"{tag}: history over the cap")
    allowed = {}
    for x in facts:
        if x.get("valid_from") is not None:
            allowed.setdefault(x["text"], set()).add(P2.stamp(x["valid_from"])[0])
    day_ok = {P2.stamp_of_day(P2.day_key(x["valid_from"])) for x in facts if x.get("valid_from") is not None}
    fact_chars, sessions, order = 0, [], []
    marks = P4.fact_marks(facts) if "marks" in flags else {}
    for num, date, entry in blocks:
        if "rel" in flags:
            # Round 25: the date line names its distance to the question; it must be the right one.
            try:
                date = P4.strip_date(date, q["question_date"])
            except ValueError:
                R.check(False, f"{tag}: item {num}: wrong relative date")
                continue
        if marks and is_fact_block(entry, mode) and mode == "items":
            text = entry[0]["content"][len(P2.NOTE):]
            plain = P4.strip_mark(text)
            R.check(marks.get(plain, "") == text[len(plain):], f"{tag}: item {num}: wrong newest/older mark")
            entry = [{"role": "assistant", "content": P2.NOTE + plain}]
        try:
            order.append(C.parse_date(date))
        except ValueError:
            R.check(False, f"{tag}: item {num}: date {date!r} is not the dataset's format")
            continue
        if not is_fact_block(entry, mode):
            sessions.append((num, date, entry))
            continue
        fact_chars += len(T.session_block(num, date, entry))
        if mode == "items":
            text = entry[0]["content"][len(P2.NOTE):]
            R.check(date in allowed.get(text, ()), f"{tag}: item {num}: a fact the engine did not retrieve, or under another date")
        else:
            content = entry[0]["content"]
            lines = content[len("Notes:\n- "):].split("\n- ")   # a fact's own line breaks stay inside its line
            R.check(content.startswith("Notes:\n- ") and date in day_ok and all(l in allowed for l in lines), f"{tag}: item {num}: day notes")
        R.check(VP.turns_ok(entry), f"{tag}: item {num}: turn fields")
    R.check(order == sorted(order), f"{tag}: items not in date order")
    R.check(fact_chars <= f * C.CHARS_PER_TOKEN, f"{tag}: facts over their cap")
    R.check(f > 0 or fact_chars == 0, f"{tag}: facts with no facts cap")
    if sessions:
        h2 = "".join(T.session_block(i + 1, d, e) for i, (_, d, e) in enumerate(sessions))
        pr2 = T.reader_prompt(h2, q["question_date"], q["question"])
        B.check_session_prompt(R, VP, T, C, {**r, "prompt": pr2}, tk, q, ranked, {**p, "cap": p["cap"]})
    for bad in ("has_answer", "answer_session_ids", "question_type", "haystack_session_ids"):
        R.check(bad not in pr, f"{tag}: label field {bad!r} in prompt")


def dry_run(a, conds, loaded, manifest, Sq, C, MB, T, VP, A, P, out):
    R = VP.Report()
    batches = out / "batches"
    stats = {"prompts": 0, "with_facts_item": 0, "files": 0}
    want = list(manifest["groups"])
    for cond, (rpath, fpath, p, f, mode, flags) in conds.items():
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
                stats["with_facts_item"] += P2.NOTE in r["prompt"] or "Notes:" in r["prompt"]
                check_prompt(R, VP, T, C, r, tk, Sq[r["question_id"]], ranking[r["question_id"]], facts.get(r["question_id"], []), p, f, mode, flags)
                R.check(tk <= a.max_prompt_tokens, f"{cond}/{r['question_id']}: {tk} tokens over {a.max_prompt_tokens}")
        R.check(seen == want, f"{cond}: ids do not cover the confirm set in dataset order")
    split = json.load(open(a.split))
    R.check(not set(want) & set(split["fit"]), "a fit-half question is in the batches")
    # Negative controls on the last condition that has fact items.
    last = [c for c, v in conds.items() if v[3] > 0 and v[2].get("n", 0) > 0][-1]
    _, _, lp, lf, lmode, lflags = conds[last]
    lrank, lfacts = loaded[last]
    rows = C.read_jsonl(batches / f"{last}_01.jsonl")
    marker = f'"content": "{P2.NOTE}' if lmode == "items" else '"content": "Notes:\\n- '
    r = next(x for x in rows if marker in x["prompt"] and len(str(Sq[x["question_id"]]["answer"])) >= 4 and not C.is_abs(x["question_id"]))
    q = Sq[r["question_id"]]
    pr = r["prompt"]
    i = pr.index(marker)
    head = pr.rindex("### Session ", 0, i)
    block = pr[head:pr.index("\n", pr.index("[{", i)) + 1]
    date_line = block[block.index("Session Date: "):block.index("\nSession Content:")]
    mutants = {
        "has_answer flag": pr.replace('"role": "user", ', '"role": "user", "has_answer": true, ', 1),
        "edited fact": pr.replace(marker, marker + "X", 1),
        "invented fact": pr.replace(marker, marker + "The user owns a unicorn. ", 1),
        "fact under another date": pr.replace(date_line, "Session Date: 2099/01/01 (Thu) 00:00", 1),
        "fact moved out of date order": pr.replace(block, "", 1).replace("\n\nCurrent Date:", block.rstrip("\n") + "\n\nCurrent Date:", 1),
        "facts over their cap": pr[:head] + block.replace("### Session", "### Session", 1) * (lf * 4 // max(len(block), 1) + 2) + pr[head:],
        "wrong question date": pr.replace(f"Current Date: {q['question_date']}", "Current Date: 2099/01/01 (Thu) 00:00"),
        "edited turn": pr.replace('"role": "user", "content": "', '"role": "user", "content": "X', 1),
    }
    if "rel" in lflags:
        mutants["wrong relative date"] = pr.replace(" days before the current date)", "0 days before the current date)", 1)
    caught = {}
    for name, mp in mutants.items():
        N = VP.Report()
        check_prompt(N, VP, T, C, {**r, "prompt": mp}, C.est_tokens(mp), q, lrank[r["question_id"]], lfacts.get(r["question_id"], []), lp, lf, lmode, lflags)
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
