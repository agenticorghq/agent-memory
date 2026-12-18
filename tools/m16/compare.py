"""Aggregate completed, paired persona reports without changing the scorer.

Usage: python3 tools/m16/compare.py PERSONA_PAIR MANIFEST.json
Each manifest entry is a group name mapped to an ordered dictionary with
one existing report path per reader. Relative paths start at the manifest.
Use a separate invocation for the independent histories.
"""
from collections import Counter
import hashlib
import itertools
import json
from pathlib import Path
import statistics
import subprocess
import sys


def cases(report):
    rows = [(run["persona"], case) for run in report["runs"]
            if run["iteration"] == 0 for case in run["cases"]]
    result = {(person, case["id"]): case for person, case in rows}
    if len(rows) != len(result) or len(result) != 176:
        raise ValueError("expected 176 unique first-iteration cases")
    if any(c["execution"] != "completed" for c in result.values()):
        raise ValueError("incomplete run")
    return result


def success(rows):
    return [sum(c["passed"] for c in rows), len(rows)]


def ranking(rows, name):
    hits = [c[name] for c in rows if c[name] is not None]
    return {"complete": sum(h["complete"] for h in hits), "n": len(hits),
            **{metric: statistics.mean(hit[metric] for hit in hits) if hits else None
               for metric in ("recall", "precision", "f1", "mrr", "ndcg")}}


def summarize(rows, negative_returns):
    recall = [c for c in rows if c["method"] == "Recall"]
    positive = [c for c in recall if c["kind"] == "answerable"]
    negative = [c for c in recall if c["kind"] == "absent"]
    abstain = [c for c in recall if c["answer_status"] == "abstain"]
    correct = sum(c["kind"] == "absent" for c in abstain)
    return {
        "passed": success(rows),
        "supported_recall": success(positive),
        "negative_returns": [negative_returns, len(negative)],
        "abstentions": len(abstain),
        "correct_abstentions": correct,
        "abstention_precision": correct / len(abstain) if abstain else None,
        "false_abstentions_on_answerable": sum(c["answer_status"] == "abstain" for c in positive),
        "missing_rules": sum(bool(c["missing_rules"]) for c in rows),
        "forbidden_hits": sum(bool(c["forbidden_hits"]) for c in rows),
        "delivered_status": Counter(c["answer_status"] or "unset" for c in recall),
        "mean_recall_tokens": statistics.mean(c["tokens"] for c in recall),
        "primary_at_10": ranking(rows, "primary_at_10"),
        "snippets_at_10": ranking(rows, "snippets_at_10"),
        **{key: {k: success([c for c in rows if c[key] == k])
                 for k in sorted({c[key] for c in rows})}
           for key in ("category", "kind")},
        "misses": Counter(c["id"] for c in rows if not c["passed"]),
    }


def match(binary, manifest):
    groups = json.loads(manifest.read_text())
    readers = list(next(iter(groups.values())))
    if len(readers) < 2:
        raise ValueError("a comparison needs two or more readers")
    all_rows = {r: [] for r in readers}
    negatives = Counter()
    pairs = list(itertools.combinations(readers, 2))
    changes = {f"{a}:{b}": {"gains": [], "losses": [], "same_pass_tokens": [0, 0],
                              "same_pass_supports": 0} for a, b in pairs}
    result = {"panels": {}, "changes": changes}
    for panel, inputs in groups.items():
        if list(inputs) != readers:
            raise ValueError("inconsistent readers")
        paths = {r: manifest.parent / p for r, p in inputs.items()}
        cols = {}
        result["panels"][panel] = info = {}
        for reader, path in paths.items():
            raw = path.read_bytes()
            data = json.loads(raw)
            cols[reader] = table = cases(data)
            all_rows[reader].extend(table.values())
            info[reader] = {"revision": data["engine_git_sha"],
                            "sha256": hashlib.sha256(raw).hexdigest(),
                            "passed": success(list(table.values()))}
        counts = {}
        for a, b in pairs:
            # persona_pair checks fixture digests, model, retrieval settings,
            # checkpoint IDs, expectations and both negative output surfaces.
            pair = json.loads(subprocess.check_output([binary, paths[a], paths[b]]))
            change = changes[f"{a}:{b}"]
            for i, reader in enumerate((a, b)):
                if pair["passed"][i] != info[reader]["passed"][0]:
                    raise ValueError("score mismatch")
                count = pair["exposed_negative_recall"][i]
                if counts.setdefault(reader, count) != count:
                    raise ValueError("inconsistent exposure count")
                change["same_pass_tokens"][i] += pair["shared_positive_tokens"][i]
            change["same_pass_supports"] += pair["shared_positive_recall"]
            for which in ("gains", "losses"):
                for size, person, checkpoint in pair[which]:
                    left, right = (cols[r][person, checkpoint] for r in (a, b))
                    change[which].append([panel, size, person, checkpoint,
                                          left["answer_status"], right["answer_status"]])
        negatives.update(counts)
    result["readers"] = {r: summarize(all_rows[r], negatives[r]) for r in readers}
    return result


if __name__ == "__main__":
    print(json.dumps(match(sys.argv[1], Path(sys.argv[2])), indent=2))
