"""Contradictory facts among the facts a reader context packs (improvement cycle I3, fix F3).

A contradictory pair is two facts of one question's packed facts that name the same subject and the
same single-valued predicate with different objects while both are current (neither carries a
`valid_to`): the reader then sees an outdated value next to the current one. The predicates are the
registry's cardinality-one ones (`agent-memory-core/src/model/predicates.rs`; the extractor's
synonyms are already read as them in the stored triple). `loose` is the same count for every other
predicate that has a triple: a measure of what the registry does not cover, not of contradictions
(a person buys, visits and owns several things).

The facts are `facts_<cond>.jsonl` of the bench (`triple` and `valid_to` per fact), packed exactly as
the I3 reader context packs them (`lme_i3_pack.fact_items`, facts cap F tokens, `items` mode). No LLM
is called; the spike's files are only read. Run with `python -I`.

Run: spikes/lme-baseline/.venv/bin/python -I crates/agent-memory-testkit/tools/lme_i3_contradictions.py \
         spikes/lme-baseline --split split.json --out result.json --cap 4000 name=<facts.jsonl> ...
"""
import argparse
import json
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import lme_i1_eval as E1  # noqa: E402
import lme_i3_pack as P3  # noqa: E402

# Cardinality `one` in the registry (storage section 3.3 and the I3 additions).
SINGLE = {"MERGED_INTO", "RENAMED_TO", "REPORTS_TO", "STATUS", "VERSION", "USES_ALGORITHM", "LOCATED_IN",
          "LIVES_IN", "WORKS_AT", "WORKS_AS"}


def key(s):
    return re.sub(r"[^a-z0-9]+", "", (s or "").lower())


def pairs(facts, only_single=True):
    """Pairs (i, j) of facts, same subject and predicate, different objects, both current."""
    groups = {}
    for f in facts:
        t = f.get("triple")
        if not t or f.get("valid_to") is not None:
            continue
        if only_single and t[1] not in SINGLE:
            continue
        groups.setdefault((key(t[0]), t[1]), {}).setdefault(key(t[2]), []).append(f)
    out = []
    for g in groups.values():
        objs = list(g)
        for a in range(len(objs)):
            for b in range(a + 1, len(objs)):
                out.append((g[objs[a]][0], g[objs[b]][0]))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("spike")
    ap.add_argument("--split", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--cap", type=int, default=4000)
    ap.add_argument("conds", nargs="+", help="name=facts.jsonl")
    a = ap.parse_args()
    spike = pathlib.Path(a.spike).resolve()
    C, MB, T = E1.load_modules(spike)
    split = json.load(open(a.split))
    half_of = {i: "fit" for i in split["fit"]}
    half_of.update({i: "confirm" for i in split["confirm"]})
    S = C.load_json(C.RAW / C.FILES["s"][0])
    qs = E1.scored_questions(C, S)
    result = {}
    for spec in a.conds:
        name, path = spec.split("=", 1)
        facts = {r["question_id"]: r["facts"] for r in C.read_jsonl(path)}
        agg = {}
        for q in qs:
            qid = q["question_id"]
            _, chosen = P3.fact_items(C, T, q, facts.get(qid, []), a.cap)
            strict, loose = pairs(chosen), pairs(chosen, only_single=False)
            with_triple = sum(1 for f in chosen if f.get("triple"))
            single = sum(1 for f in chosen if f.get("triple") and f["triple"][1] in SINGLE)
            for h in (half_of[qid], "all"):
                for t in (q["question_type"], "ALL"):
                    r = agg.setdefault((h, t), {"n": 0, "facts": 0, "with_triple": 0, "single_valued": 0, "pairs": 0, "questions_with_pair": 0, "loose_pairs": 0})
                    r["n"] += 1
                    r["facts"] += len(chosen)
                    r["with_triple"] += with_triple
                    r["single_valued"] += single
                    r["pairs"] += len(strict)
                    r["questions_with_pair"] += int(bool(strict))
                    r["loose_pairs"] += len(loose)
        result[name] = {f"{h}/{t}": v for (h, t), v in sorted(agg.items())}
    pathlib.Path(a.out).write_text(json.dumps(result, indent=1) + "\n")
    for name, rows in result.items():
        print(f"\n### {name}: contradictory pairs among the packed facts (cap {a.cap} tokens)\n")
        print("| half / type | n | facts per question | with triple | single-valued | pairs | questions with a pair | loose pairs |")
        print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
        for k, v in rows.items():
            if k.split("/")[1] == "ALL" or k.startswith("fit/") or k.startswith("confirm/"):
                n = v["n"]
                print(f"| {k} | {n} | {v['facts'] / n:.1f} | {v['with_triple'] / n:.1f} | {v['single_valued'] / n:.2f} | {v['pairs']} | {v['questions_with_pair']} | {v['loose_pairs']} |")


if __name__ == "__main__":
    main()
