"""Reader-context evidence coverage with extracted facts in timeline position (improvement cycle I3), by type and half.

Like lme_i2_eval.py (the same measures; its F = 0 row is the I1 context), with the facts of lme_i3_pack:
each fact its own history item in date order (`items`) or one item per day (`day`), instead of the I2
notes block. For rankings and facts written by `agent-memory-bench longmemeval --episodes
--extract-cache ...` (`rankings_<cond>_turn.jsonl`: raw turns and the evidence turns of extracted
facts in hit order; `facts_<cond>.jsonl`: the extracted facts among the hits). A context is the
facts (`lme_i3_pack`, at most F tokens) followed by the I1 packing in what is left of
the cap. Per question it measures which evidence is covered:

- by text: the evidence user turn (or a session's turns) is in the packed text;
- by facts: an included fact cites that user turn as evidence (the fact states what the turn says);
- either: the union. This is the figure that matters for the reader, which sees both.

`--budget SPEC:CAP:F[:MODE]` (e.g. `S2f:16000:3000:items`; F = 0 is the I1 context with this ranking; MODE `items` or `day`). No LLM
is called; the spike's files are only read; run with `python -I`.

Run: spikes/lme-baseline/.venv/bin/python -I crates/agent-memory-testkit/tools/lme_i3_eval.py \
         spikes/lme-baseline --split split.json --out result.json [--md table.md] \
         --budget S2f:16000:0 --budget S2f:16000:3000 name=<rankings.jsonl>,<facts.jsonl> ...
"""
import argparse
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import lme_i1_eval as E1  # noqa: E402
import lme_i3_pack as P2  # noqa: E402

HALVES = E1.HALVES


def gold_of(C, q):
    gold = {cid for sid, s in zip(q["haystack_session_ids"], q["haystack_sessions"]) for _, cid in C.official_turn_ids(sid, s) if "answer" in cid}
    return gold, {g.rsplit("_", 1)[0] for g in gold}


def cover(C, q, info):
    gold, gold_s = gold_of(C, q)
    text = set(info["included"])
    facts = set(info["fact_turns"])
    out = []
    for have in (text, facts, text | facts):
        have_s = {i.rsplit("_", 1)[0] for i in have}
        out += [bool(gold & have), gold <= have, bool(gold_s & have_s), gold_s <= have_s]
    return out  # text(4), facts(4), either(4): any turn, all turns, any session, all sessions


def summarize(rows):
    n = len(rows)
    m = lambda i: sum(r[0][i] for r in rows) / n if n else float("nan")
    toks = sorted(r[1] for r in rows)
    return {
        "n": n,
        "text": {"any_turn": m(0), "all_turns": m(1), "any_session": m(2), "all_sessions": m(3)},
        "facts": {"any_turn": m(4), "all_turns": m(5), "any_session": m(6), "all_sessions": m(7)},
        "either": {"any_turn": m(8), "all_turns": m(9), "any_session": m(10), "all_sessions": m(11)},
        "tokens_mean": sum(toks) / n if n else 0, "tokens_max": toks[-1] if n else 0,
        "facts_mean": sum(r[2] for r in rows) / n if n else 0,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("spike")
    ap.add_argument("--split", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--md")
    ap.add_argument("--budget", action="append", required=True, help="SPEC:CAP:F[:MODE]")
    ap.add_argument("conds", nargs="+", help="name=rankings.jsonl[,facts.jsonl]")
    a = ap.parse_args()
    spike = pathlib.Path(a.spike).resolve()
    C, MB, T = E1.load_modules(spike)
    split = json.load(open(a.split))
    half_of = {i: "fit" for i in split["fit"]}
    half_of.update({i: "confirm" for i in split["confirm"]})
    S = C.load_json(C.RAW / C.FILES["s"][0])
    qs = E1.scored_questions(C, S)
    result = {"budgets": a.budget, "conditions": {}}
    for spec in a.conds:
        name, paths = spec.split("=", 1)
        rpath, _, fpath = paths.partition(",")
        ranking = {r["question_id"]: r["ranked"] for r in C.read_jsonl(rpath)}
        facts = {r["question_id"]: r["facts"] for r in C.read_jsonl(fpath)} if fpath else {}
        per = {}
        for b in a.budget:
            parts = b.split(":")
            pk, cap, f = parts[0], parts[1], int(parts[2])
            mode = parts[3] if len(parts) > 3 else "items"
            rows = {}
            for q in qs:
                qid = q["question_id"]
                items, info = P2.pack(C, MB, T, q, ranking[qid], facts.get(qid, []), f"{pk}:{cap}", f, mode)
                toks = C.est_tokens(T.reader_prompt(MB.history(items), q["question_date"], q["question"]))
                row = (cover(C, q, info), toks, info["facts"])
                for h in (half_of[qid], "all"):
                    for t in (q["question_type"], "ALL"):
                        rows.setdefault((h, t), []).append(row)
            per[b] = {h: {t: summarize(rows[(h, t)]) for t in ["ALL"] + C.QTYPES if (h, t) in rows} for h in HALVES}
        result["conditions"][name] = per
    pathlib.Path(a.out).write_text(json.dumps(result, indent=1) + "\n")
    md = render(result)
    if a.md:
        pathlib.Path(a.md).write_text(md)
    print(md)


def render(result):
    out = []
    for name, per in result["conditions"].items():
        for b, halves in per.items():
            out.append(f"\n### {name} ({b})\n")
            for h in HALVES:
                out.append(f"\n{h} half. Cells: all evidence turns / all evidence sessions, either way (text or facts); in brackets text only.\n")
                out.append("| type | n | all turns | all sessions | any turn | any session | tokens mean/max | facts |")
                out.append("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
                for t, s in halves[h].items():
                    e, x = s["either"], s["text"]
                    out.append(
                        f"| {t} | {s['n']} | {100 * e['all_turns']:.1f} ({100 * x['all_turns']:.1f}) | {100 * e['all_sessions']:.1f} ({100 * x['all_sessions']:.1f}) | "
                        f"{100 * e['any_turn']:.1f} | {100 * e['any_session']:.1f} | {s['tokens_mean']:.0f}/{s['tokens_max']} | {s['facts_mean']:.1f} |")
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    main()
