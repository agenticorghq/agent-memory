"""Reader-context evidence coverage and retrieval metrics for the I1 cycle (plan i1-answer-quality).

For each ranking file (the engine's `rankings_<condition>_turn.jsonl`, official turn ids) and each
context budget (top R rounds under a cap of T tokens), packs the reader context exactly as the QA
prompt builder does (the spike's `make_batches.hybrid_items`: each retrieved user turn expanded to
its round, filled in rank order, the round that crosses the cap cut to fit) and measures how much of
the evidence is inside it: any / all evidence turns and sessions, per question type, on the fit
half, the confirm half and both. The same table carries the official retrieval metrics of the
ranking itself (turn `ndcg_any@10` and `recall_all@10`, session `recall_all@10`) and the prompt's
size in estimated tokens. Retrieval-scored questions only (the official skip rules: no abstention,
a user turn with the evidence), which is what the spike's own `evidence_in_prompt` counts.

No LLM is called. The spike's files are only read. Reads untrusted data: run with `python -I`.

Run: spikes/lme-baseline/.venv/bin/python -I crates/agent-memory-testkit/tools/lme_i1_eval.py \
         spikes/lme-baseline --split <split.json> --out <result.json> [--md <table.md>] \
         [--budget 10:6000 --budget 15:9000 ...] <name>=<ranking.jsonl> ...
`split.json` is {"fit": [ids], "confirm": [ids]} (the adapter's stratified split, seed 20261203;
`results.json` -> calibration.split).
"""
import argparse
import json
import pathlib
import sys

HALVES = ("fit", "confirm", "all")


def load_modules(spike):
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))  # lme_i1_pack (trusted)
    sys.path.insert(0, str(spike / "py"))
    import common as C  # noqa: E402
    import make_batches as MB  # noqa: E402
    import templates as T  # noqa: E402
    return C, MB, T


def scored_questions(C, S):
    return [q for q in S if not C.is_abs(q["question_id"]) and C.has_user_target(q)]


def pack(MB, T, C, q, ranked, spec):
    """The reader context of one question under a packing spec (lme_i1_pack): rounds or whole sessions."""
    import lme_i1_pack as P
    items, info = P.pack(C, MB, T, q, ranked, P.parse(spec))
    prompt = T.reader_prompt(MB.history(items), q["question_date"], q["question"])
    return info, C.est_tokens(prompt)


def coverage(C, q, info):
    gold = {cid for sid, s in zip(q["haystack_session_ids"], q["haystack_sessions"]) for _, cid in C.official_turn_ids(sid, s) if "answer" in cid}
    gold_s = {g.rsplit("_", 1)[0] for g in gold}
    inc = set(info["included"])
    inc_s = {i.rsplit("_", 1)[0] for i in inc}
    return (bool(gold & inc), gold <= inc, bool(gold_s & inc_s), gold_s <= inc_s)


def retrieval(C, q, ranked):
    """Official metrics of the ranking itself: (turn ndcg_any@10, turn recall_all@10, session recall_all@10)."""
    ids = [cid for sid, s in zip(q["haystack_session_ids"], q["haystack_sessions"]) for _, cid in C.official_turn_ids(sid, s)]
    pos = {c: i for i, c in enumerate(ids)}
    idx = [pos[c] for c in ranked if c in pos]
    m = C.metrics_for(idx, ids, "turn")
    return (m["turn"]["ndcg_any@10"], m["turn"]["recall_all@10"], m["session"]["recall_all@10"], m["session"]["ndcg_any@10"])


def mean(xs):
    return sum(xs) / len(xs) if xs else float("nan")


def summarize(rows):
    """rows: [(cov4, tokens, rounds, retr4)] -> dict."""
    n = len(rows)
    toks = sorted(r[1] for r in rows)
    return {
        "n": n,
        "any_turn": mean([r[0][0] for r in rows]), "all_turn": mean([r[0][1] for r in rows]),
        "any_session": mean([r[0][2] for r in rows]), "all_session": mean([r[0][3] for r in rows]),
        "tokens_mean": mean(toks), "tokens_p50": toks[n // 2] if n else 0, "tokens_max": toks[-1] if n else 0,
        "rounds_mean": mean([r[2] for r in rows]),
        "turn_ndcg_any@10": mean([r[3][0] for r in rows]), "turn_recall_all@10": mean([r[3][1] for r in rows]),
        "session_recall_all@10": mean([r[3][2] for r in rows]), "session_ndcg_any@10": mean([r[3][3] for r in rows]),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("spike")
    ap.add_argument("--split", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--md")
    ap.add_argument("--budget", action="append", help="ROUNDS:CAP_TOKENS or S<n>[t][f]:CAP_TOKENS (lme_i1_pack; default 10:6000)")
    ap.add_argument("rankings", nargs="+", help="name=ranking.jsonl")
    args = ap.parse_args()
    spike = pathlib.Path(args.spike).resolve()
    C, MB, T = load_modules(spike)
    budgets = args.budget or ["10:6000"]
    split = json.load(open(args.split))
    half_of = {i: "fit" for i in split["fit"]}
    half_of.update({i: "confirm" for i in split["confirm"]})
    S = C.load_json(C.RAW / C.FILES["s"][0])
    qs = scored_questions(C, S)
    missing = [q["question_id"] for q in qs if q["question_id"] not in half_of]
    if missing:
        sys.exit(f"{len(missing)} scored questions are in neither half, e.g. {missing[0]}")
    result = {"budgets": budgets, "types": C.QTYPES, "conditions": {}}
    for spec in args.rankings:
        name, path = spec.split("=", 1)
        ranking = {r["question_id"]: r["ranked"] for r in C.read_jsonl(path)}
        retr = {q["question_id"]: retrieval(C, q, ranking[q["question_id"]]) for q in qs}
        per_budget = {}
        for spec in budgets:
            rows = {}  # (half, type) -> list
            for q in qs:
                qid = q["question_id"]
                info, toks = pack(MB, T, C, q, ranking[qid], spec)
                row = (coverage(C, q, info), toks, info["rounds"], retr[qid])
                for h in (half_of[qid], "all"):
                    rows.setdefault((h, q["question_type"]), []).append(row)
                    rows.setdefault((h, "ALL"), []).append(row)
            per_budget[spec] = {h: {t: summarize(rows[(h, t)]) for t in ["ALL"] + C.QTYPES if (h, t) in rows} for h in HALVES}
        result["conditions"][name] = per_budget
    pathlib.Path(args.out).write_text(json.dumps(result, indent=1) + "\n")
    md = render(result)
    if args.md:
        pathlib.Path(args.md).write_text(md)
    print(md)


def render(result):
    out = []
    for name, per_budget in result["conditions"].items():
        for b, halves in per_budget.items():
            out.append(f"\n### {name} (packing {b})\n")
            for h in HALVES:
                out.append(f"\n{h} half\n")
                out.append("| type | n | any turn | all turns | any session | all sessions | tokens mean/max | ndcg@10 | R_all@10 | sess R_all@10 |")
                out.append("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
                for t, s in halves[h].items():
                    out.append(
                        f"| {t} | {s['n']} | {100 * s['any_turn']:.1f} | {100 * s['all_turn']:.1f} | {100 * s['any_session']:.1f} | "
                        f"{100 * s['all_session']:.1f} | {s['tokens_mean']:.0f}/{s['tokens_max']} | {s['turn_ndcg_any@10']:.3f} | "
                        f"{s['turn_recall_all@10']:.3f} | {s['session_recall_all@10']:.3f} |")
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    main()
