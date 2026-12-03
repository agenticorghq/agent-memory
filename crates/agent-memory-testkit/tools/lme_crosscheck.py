"""Cross-checks the LongMemEval adapter's metrics with the spike's Python port of the official code,
and traces where the engine's generator lists differ from the spike's (E2).

1. For every `rankings_<condition>_turn.jsonl` of an engine run, recomputes the official metrics
   with `spikes/lme-baseline/py/common.py` (`metrics_for`, the line-by-line port of LongMemEval's
   eval_utils.py) over the official turn corpus built from the raw S file, averages them over the
   scored questions (abstention and no-user-evidence questions skipped) and compares every value
   with the engine's `results.json`. Any difference above 1e-9 fails.
2. Compares the engine's lists with the spike's (`data/work/rankings_*_turn.jsonl`): top-10 and
   top-50 overlap of engine lexical vs spike full FTS5 BM25, engine vector vs spike exact cosine,
   engine hybrid vs spike hybrid (rule off), and which questions the hybrid wins or loses on
   session recall_all@10 against the spike's rule-off hybrid, split by whether an evidence turn
   was chunked.

Reads untrusted data: run with `python -I`; paths are arguments.
Run: spikes/lme-baseline/.venv/bin/python -I crates/agent-memory-testkit/tools/lme_crosscheck.py \
         spikes/lme-baseline <engine out dir>
Writes <engine out dir>/crosscheck.json; exit code 0 = metrics identical.
"""
import collections
import json
import pathlib
import sys


def main():
    spike = pathlib.Path(sys.argv[1]).resolve()
    out = pathlib.Path(sys.argv[2]).resolve()
    sys.dont_write_bytecode = True  # read the spike, never write into it
    sys.path.insert(0, str(spike / "py"))
    import common as C  # noqa: E402  (the spike's trusted module)

    S = C.load_json(C.RAW / C.FILES["s"][0])
    corpus, qtype, keep, chunked_ev = {}, {}, set(), {}
    for q in S:
        ids, long_ev = [], False
        for sid, sess in zip(q["haystack_session_ids"], q["haystack_sessions"]):
            for ti, cid in C.official_turn_ids(sid, sess):
                ids.append(cid)
                if "answer" in cid and len(sess[ti - 1]["content"].encode()) > 2000:
                    long_ev = True
        corpus[q["question_id"]] = ids
        qtype[q["question_id"]] = q["question_type"]
        chunked_ev[q["question_id"]] = long_ev
        if not C.is_abs(q["question_id"]) and C.has_user_target(q):
            keep.add(q["question_id"])
    res = json.loads((out / "results.json").read_text())
    report = {"metrics": {}, "max_abs_diff": 0.0}
    per_q = {}
    for f in sorted(out.glob("rankings_*_turn.jsonl")):
        cond = f.name[len("rankings_"):-len("_turn.jsonl")].replace("_plus_", "+")
        rows = C.read_jsonl(f)
        sums = collections.defaultdict(float)
        by_type = collections.defaultdict(lambda: collections.defaultdict(float))
        n_type = collections.Counter()
        pq = {}
        for r in rows:
            qid = r["question_id"]
            ids = corpus[qid]
            idx = {c: i for i, c in enumerate(ids)}
            rank = [idx[c] for c in r["ranked"]]
            m = C.metrics_for(rank, ids, "turn")
            pq[qid] = m
            if qid not in keep:
                continue
            n_type[qtype[qid]] += 1
            for lv in ("turn", "session"):
                for k, v in m[lv].items():
                    sums[(lv, k)] += v
                    by_type[qtype[qid]][(lv, k)] += v
        per_q[cond] = pq
        n = len([r for r in rows if r["question_id"] in keep])
        want = res["conditions"].get(cond)
        diffs = []
        if want is not None:
            for (lv, k), v in sums.items():
                diffs.append(abs(v / n - want["avg"][lv][k]))
            for t, d in by_type.items():
                for (lv, k), v in d.items():
                    diffs.append(abs(v / n_type[t] - want["by_type"][t][lv][k]))
        md = max(diffs) if diffs else None
        report["metrics"][cond] = {"n": n, "values_compared": len(diffs), "max_abs_diff": md}
        if md is not None:
            report["max_abs_diff"] = max(report["max_abs_diff"], md)

    # Engine lists against the spike's lists.
    def load(name):
        p = spike / "data" / "work" / f"rankings_{name}_turn.jsonl"
        return {r["question_id"]: r["ranked"] for r in C.read_jsonl(p)} if p.exists() else {}

    def engine(cond):
        p = out / f"rankings_{cond.replace('+', '_plus_')}_turn.jsonl"
        return {r["question_id"]: r["ranked"] for r in C.read_jsonl(p)} if p.exists() else {}

    pairs = [("lexical", "lexical_full"), ("vector", "vector_full"), ("hybrid", "hybrid_unw50"),
             ("lexical_no_floor", "lexical"), ("hybrid_no_floor", "hybrid")]
    overlap = {}
    for e, s in pairs:
        E, Sp = engine(e), load(s)
        if not E or not Sp:
            continue
        o10, o50, same10 = [], [], 0
        for qid in keep:
            a, b = E[qid], Sp[qid][:50]
            o10.append(len(set(a[:10]) & set(b[:10])) / 10)
            o50.append(len(set(a[:50]) & set(b[:50])) / max(1, min(50, len(b))))
            same10 += a[:10] == b[:10]
        overlap[f"engine {e} vs spike {s}"] = {"top10_overlap": sum(o10) / len(o10), "top50_overlap": sum(o50) / len(o50),
                                               "identical_top10": same10, "questions": len(keep)}
    report["list_overlap"] = overlap

    # Session recall_all@10: engine hybrid against the spike's rule-off hybrid, per question.
    sp = load("hybrid_unw50")
    if sp and "hybrid" in per_q:
        wins, losses = collections.Counter(), collections.Counter()
        for qid in keep:
            ids = corpus[qid]
            idx = {c: i for i, c in enumerate(ids)}
            ms = C.metrics_for([idx[c] for c in sp[qid]], ids, "turn")
            a = per_q["hybrid"][qid]["session"]["recall_all@10"]
            b = ms["session"]["recall_all@10"]
            key = (qtype[qid], "evidence turn chunked" if chunked_ev[qid] else "no chunked evidence")
            if a > b:
                wins[key] += 1
            elif a < b:
                losses[key] += 1
        report["hybrid_vs_spike_rule_off_session_recall_all@10"] = {
            "engine_wins": {f"{t} / {c}": n for (t, c), n in sorted(wins.items())},
            "engine_losses": {f"{t} / {c}": n for (t, c), n in sorted(losses.items())},
            "questions_with_a_chunked_evidence_turn": sum(chunked_ev[q] for q in keep),
        }
    (out / "crosscheck.json").write_text(json.dumps(report, indent=1) + "\n")
    print(json.dumps(report, indent=1))
    ok = report["max_abs_diff"] <= 1e-9 and all(m["max_abs_diff"] is not None for m in report["metrics"].values())
    print("CROSSCHECK PASSED" if ok else "CROSSCHECK FAILED")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
