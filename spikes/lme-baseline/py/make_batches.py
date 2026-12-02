"""Builds the reader batch files for the Haiku sub-agents, and batches/manifest.json.

Conditions (all with the official reader template, CoT variant, JSON history format, user and
assistant turns, items sorted chronologically; see py/templates.py):
  hybrid          our search layer: the hybrid ranking at turn level (design path: lexical
                  'complete' shape + centred-code vector search, RRF k = 60), each retrieved user
                  turn expanded into its round (the turn and the next turn, as the official
                  "flat-turn" reader does), top 10 rounds (the paper's better top-k for round values,
                  Table 3: GPT-4o 0.670 at top-10 vs 0.615 at top-5), filled in rank order under a
                  history cap of 6,000 tokens (4 chars per token): the round that crosses the cap is
                  cut to fit (its assistant text first, then its user text, marked "[truncated]")
                  and filling stops; a cut that would leave < 150 tokens is skipped instead.
  oracle          the evidence sessions only (longmemeval_oracle.json), whole sessions; upper bound.
  fullctx_sample  the whole S history (every session, whole) for 30 questions sampled with
                  random.Random(SEED); the no-memory long-context baseline.

Files: batches/<condition>_<nn>.jsonl, 25 questions each, rows {question_id, question_type, prompt}
in dataset order, and batches/manifest.json (file list, counts, approximate tokens, cost estimate).

Run: .venv/bin/python -I py/make_batches.py [--ranking data/work/rankings_hybrid_turn.jsonl]
"""
import argparse
import datetime as dt
import json
import os
import random
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import common as C  # noqa: E402
import templates as T  # noqa: E402

BATCH = 25
TOPK_ROUNDS = 10
HISTORY_CAP_TOKENS = 6000
MIN_CUT_TOKENS = 150
SEED = 20261202
FULLCTX_N = 30
TRUNC_MARK = " [truncated]"
BATCHES = C.ROOT / "batches"

# Planning assumptions for the cost estimate (manifest.json), Claude Haiku 5.5 list prices from the
# claude-api reference cached 2026-11-03: $0.10 / $0.50 per MTok for prompts up to 100K tokens,
# $0.50 / $2.50 beyond. Output: the official CoT reader allows 800 tokens (gen_length); 350 is
# the planning mean. Judge: official max_tokens 10.
PRICE = {"model": "claude-haiku-5-5", "in_le_100k": 0.10, "out_le_100k": 0.50, "in_gt_100k": 0.50, "out_gt_100k": 2.50,
         "source": "claude-api skill model table (cached 2026-11-03); check current pricing before running"}
READER_OUT_MEAN, READER_OUT_MAX = 350, 800
JUDGE_OUT = 10
AGENT_OVERHEAD = 20000  # assumed tokens per sub-agent launch (system prompt, tools, instructions)


def strip(turn):
    return {k: v for k, v in turn.items() if k != "has_answer"}


def history(items):
    """items: [(sort_key, date, entry)] -> history string (chronological)."""
    items = sorted(items, key=lambda x: x[0])
    return "".join(T.session_block(i + 1, date, entry) for i, (_, date, entry) in enumerate(items))


def cut_round(entry, max_chars):
    """Shorten a round's contents (last turn first) so that its rendered block fits max_chars."""
    entry = [dict(t) for t in entry]
    for idx in range(len(entry) - 1, -1, -1):
        over = len(T.session_block(99, "2023/01/01 (Sun) 00:00", entry)) - max_chars
        if over <= 0:
            break
        c = entry[idx]["content"]
        keep = max(0, len(c) - over - len(TRUNC_MARK) - 8)
        entry[idx]["content"] = c[:keep] + TRUNC_MARK
    return entry


def hybrid_items(q, ranked_ids):
    """Rounds of the top retrieved user turns, rank order, under the history cap."""
    cid2loc = {}
    for pos, (sid, sess) in enumerate(zip(q["haystack_session_ids"], q["haystack_sessions"])):
        for ti, cid in C.official_turn_ids(sid, sess):
            cid2loc[cid] = (pos, ti)
    budget = HISTORY_CAP_TOKENS * C.CHARS_PER_TOKEN
    items, used, info = [], 0, {"rounds": 0, "cut": 0, "skipped_ranks": [], "included": []}
    for rank, cid in enumerate(ranked_ids[:TOPK_ROUNDS]):
        info["included"].append(cid)
        pos, ti = cid2loc[cid]
        sess, date = q["haystack_sessions"][pos], q["haystack_dates"][pos]
        entry = [strip(t) for t in sess[ti - 1:ti + 1]]          # the user turn and the next turn
        key = (C.parse_date(date), pos, ti)
        size = len(T.session_block(TOPK_ROUNDS, date, entry))
        if used + size <= budget:
            items.append((key, date, entry))
            used += size
            info["rounds"] += 1
            continue
        if budget - used >= MIN_CUT_TOKENS * C.CHARS_PER_TOKEN:
            entry = cut_round(entry, budget - used)
            items.append((key, date, entry))
            used += len(T.session_block(TOPK_ROUNDS, date, entry))
            info["rounds"] += 1
            info["cut"] = 1
        else:
            info["skipped_ranks"].append(rank + 1)
            info["included"].pop()
        break
    return items, info


def session_items(q):
    return [((C.parse_date(d), pos), d, [strip(t) for t in s])
            for pos, (d, s) in enumerate(zip(q["haystack_dates"], q["haystack_sessions"]))]


def fullctx_ids(S):
    ids = sorted(q["question_id"] for q in S)
    return set(random.Random(SEED).sample(ids, FULLCTX_N))


def cost(in_tok_per_prompt, n_out_mean):
    """Dollar estimate for one API call per question (the official protocol)."""
    total = 0.0
    for t in in_tok_per_prompt:
        if t > 100_000:
            total += t * PRICE["in_gt_100k"] / 1e6 + n_out_mean * PRICE["out_gt_100k"] / 1e6
        else:
            total += t * PRICE["in_le_100k"] / 1e6 + n_out_mean * PRICE["out_le_100k"] / 1e6
    return round(total, 2)


def agent_estimates(files_prompts):
    """Input tokens an agent harness would send, before prompt caching (a rough planning figure).
    Each tool call re-sends the agent's whole context. Per question: one call per prompt page
    (`next`/`show`, PAGE_CHARS each) plus one `put`. per_question: a fresh sub-agent per question
    (context = overhead + the prompt read so far). per_batch: one sub-agent per batch file, which
    keeps every earlier prompt and answer in its context."""
    page = 20000
    per_q = per_b = 0
    for prompts in files_prompts:
        ctx = AGENT_OVERHEAD
        for pr in prompts:
            pages = -(-len(pr) // page)
            for j in range(1, pages + 2):
                read = min(j, pages) * page / C.CHARS_PER_TOKEN
                per_q += AGENT_OVERHEAD + min(read, len(pr) / C.CHARS_PER_TOKEN)
                per_b += ctx + min(read, len(pr) / C.CHARS_PER_TOKEN)
            ctx += len(pr) / C.CHARS_PER_TOKEN + READER_OUT_MEAN
    return {"one_subagent_per_question": round(per_q), "one_subagent_per_batch_file": round(per_b),
            "assumptions": f"{AGENT_OVERHEAD} tokens of harness context per sub-agent, one tool call per 20,000-char page plus one to save, no prompt caching"}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ranking", default=str(C.WORK / "rankings_hybrid_turn.jsonl"))
    ap.add_argument("--out", default=str(BATCHES))
    args = ap.parse_args()
    out = C.pathlib.Path(args.out)
    S = C.load_json(C.RAW / C.FILES["s"][0])
    O = {q["question_id"]: q for q in C.load_json(C.RAW / C.FILES["oracle"][0])}
    ranking = {r["question_id"]: r["ranked"] for r in C.read_jsonl(args.ranking)}
    sample = fullctx_ids(S)

    conds = {"hybrid": [], "oracle": [], "fullctx_sample": []}
    hyb_info = []
    for q in S:
        qid, qt = q["question_id"], q["question_type"]
        items, info = hybrid_items(q, ranking[qid])
        if not C.is_abs(qid) and C.has_user_target(q):
            gold = {cid for sid, s in zip(q["haystack_session_ids"], q["haystack_sessions"]) for _, cid in C.official_turn_ids(sid, s) if "answer" in cid}
            gold_s = {g.rsplit("_", 1)[0] for g in gold}
            inc = set(info["included"])
            inc_s = {i.rsplit("_", 1)[0] for i in inc}
            info["cov"] = (bool(gold & inc), gold <= inc, bool(gold_s & inc_s), gold_s <= inc_s)
        hyb_info.append(info)
        conds["hybrid"].append({"question_id": qid, "question_type": qt,
                                "prompt": T.reader_prompt(history(items), q["question_date"], q["question"])})
        conds["oracle"].append({"question_id": qid, "question_type": qt,
                                "prompt": T.reader_prompt(history(session_items(O[qid])), q["question_date"], q["question"])})
        if qid in sample:
            conds["fullctx_sample"].append({"question_id": qid, "question_type": qt,
                                            "prompt": T.reader_prompt(history(session_items(q)), q["question_date"], q["question"])})

    out.mkdir(parents=True, exist_ok=True)
    for old in out.glob("*.jsonl"):
        old.unlink()
    manifest = {
        "created": dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds"),
        "dataset": {"hf_repo": C.HF_REPO, "revision": C.HF_REVISION},
        "template": {"source": f"{C.LME_REPO}/blob/{C.LME_COMMIT}/src/generation/run_generation.py",
                     "variant": "prepare_prompt, retrieval branch, merge_key_expansion_into_value='none', cot=True; history_format='json', useronly=false"},
        "tokens_rule": "approximate: ceil(chars / 4)",
        "batch_size": BATCH,
        "reader_output": "answers/<condition>_<nn>.jsonl, rows {question_id, answer}",
        "conditions": {},
        "files": [],
    }
    for cond, rows in conds.items():
        files, toks_all = [], []
        for b in range(0, len(rows), BATCH):
            part = rows[b:b + BATCH]
            name = f"{cond}_{b // BATCH + 1:02d}"
            C.write_jsonl(out / f"{name}.jsonl", part)
            toks = [C.est_tokens(r["prompt"]) for r in part]
            toks_all += toks
            files.append({"name": name, "file": f"batches/{name}.jsonl", "condition": cond, "questions": len(part),
                          "question_ids": [r["question_id"] for r in part],
                          "approx_tokens": sum(toks), "max_prompt_tokens": max(toks)})
        manifest["files"] += files
        n = len(rows)
        c = {"questions": n, "files": len(files),
             "approx_input_tokens": sum(toks_all),
             "approx_tokens_per_file": {"min": min(f["approx_tokens"] for f in files), "max": max(f["approx_tokens"] for f in files),
                                        "mean": round(sum(f["approx_tokens"] for f in files) / len(files))},
             "approx_tokens_per_prompt": {"min": min(toks_all), "median": sorted(toks_all)[n // 2], "max": max(toks_all)},
             "est_output_tokens": {"planning_mean": n * READER_OUT_MEAN, "max": n * READER_OUT_MAX},
             "est_cost_usd_one_call_per_question": cost(toks_all, READER_OUT_MEAN),
             "est_agent_input_tokens": agent_estimates([[r["prompt"] for r in rows[b:b + BATCH]] for b in range(0, len(rows), BATCH)])}
        if cond == "hybrid":
            c["selection"] = {"granularity": "round (retrieved user turn + next turn)", "top_k": TOPK_ROUNDS,
                              "history_cap_tokens": HISTORY_CAP_TOKENS, "ranking": os.path.relpath(args.ranking, C.ROOT),
                              "rounds_per_question_mean": round(sum(i["rounds"] for i in hyb_info) / n, 2),
                              "questions_with_10_rounds": sum(i["rounds"] == TOPK_ROUNDS for i in hyb_info),
                              "questions_with_a_cut_round": sum(i["cut"] for i in hyb_info)}
            cov = [i["cov"] for i in hyb_info if "cov" in i]
            c["selection"]["evidence_in_prompt"] = {
                "questions": len(cov),
                "note": "retrieval-scored questions (official skip rules); evidence = user turns with has_answer in evidence sessions",
                "any_evidence_turn": round(sum(x[0] for x in cov) / len(cov), 4), "all_evidence_turns": round(sum(x[1] for x in cov) / len(cov), 4),
                "any_evidence_session": round(sum(x[2] for x in cov) / len(cov), 4), "all_evidence_sessions": round(sum(x[3] for x in cov) / len(cov), 4)}
        if cond == "fullctx_sample":
            c["sample"] = {"seed": SEED, "n": FULLCTX_N, "method": "random.Random(seed).sample(sorted question ids, 30)",
                           "question_ids": sorted(sample),
                           "by_type": {t: sum(r["question_type"] == t for r in rows) for t in C.QTYPES},
                           "abstention": sum(C.is_abs(r["question_id"]) for r in rows)}
        manifest["conditions"][cond] = c
    # judge pass estimate: official judge prompt with a placeholder response of the planning length
    jt = []
    for q in S:
        p = T.judge_prompt(q["question_type"], q["question"], q["answer"], "x" * (READER_OUT_MEAN * C.CHARS_PER_TOKEN), C.is_abs(q["question_id"]))
        jt.append(C.est_tokens(p))
    per_q = sum(jt) / len(jt)
    nj = sum(m["questions"] for m in manifest["conditions"].values())
    manifest["judge_pass"] = {"batch_size": 50, "questions": nj,
                              "approx_input_tokens": round(per_q * nj), "approx_input_tokens_per_item": round(per_q),
                              "est_output_tokens": nj * JUDGE_OUT,
                              "est_cost_usd_one_call_per_item": cost([per_q] * nj, JUDGE_OUT),
                              "note": "estimated with a reader answer of the planning mean length; make_judge_batches.py writes the exact sizes"}
    manifest["pricing_assumption"] = PRICE
    manifest["totals"] = {"approx_input_tokens_readers": sum(m["approx_input_tokens"] for m in manifest["conditions"].values()),
                          "est_output_tokens_readers_planning": sum(m["est_output_tokens"]["planning_mean"] for m in manifest["conditions"].values()),
                          "est_cost_usd_readers_plus_one_judge_pass": round(sum(m["est_cost_usd_one_call_per_question"] for m in manifest["conditions"].values())
                                                                           + manifest["judge_pass"]["est_cost_usd_one_call_per_item"], 2)}
    C.atomic_write(out / "manifest.json", json.dumps(manifest, indent=1) + "\n")
    summary = {k: {x: v[x] for x in ("questions", "files", "approx_input_tokens", "approx_tokens_per_file", "approx_tokens_per_prompt",
                                     "est_cost_usd_one_call_per_question")} for k, v in manifest["conditions"].items()}
    print(json.dumps({"conditions": summary, "hybrid_selection": manifest["conditions"]["hybrid"]["selection"],
                      "judge_pass": manifest["judge_pass"], "totals": manifest["totals"]}, indent=1))


if __name__ == "__main__":
    main()
