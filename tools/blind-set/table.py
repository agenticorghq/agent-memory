#!/usr/bin/env python3
"""Summarize runs of score.sh, or compare two. Prints counts only, never a text of the set.

    table.py <out dir>              one row per verifier and mode
    table.py <before dir> <after dir>   which checks changed, per row
Rows are named by the verifier's directory; compare with `--as old=new` when it was renamed.
"""

import json
import sys
from collections import Counter
from math import comb
from pathlib import Path


def cases(node):
    if isinstance(node, dict):
        if "injection" in node and "id" in node:
            yield node
        else:
            for key, value in node.items():
                if key != "first_iteration":
                    yield from cases(value)
    elif isinstance(node, list):
        for value in node:
            yield from cases(value)


def load(folder):
    """{(verifier, verify on read): {(part, history, check): result}}"""
    rows = {}
    for path in sorted(Path(folder).glob("*.json")):
        verifier, read, part = path.stem.rsplit(".", 2)
        report = json.loads(path.read_text())
        found, seen = {}, Counter()
        for case in cases(report):
            found[part, seen[case["id"]], case["id"]] = case
            seen[case["id"]] += 1
        summary = report["summary"]
        assert len(found) == summary["cases"] and sum(c["passed"] for c in found.values()) == summary["passed"], path
        assert not summary["errors"] + summary["blocked"] + summary["unsupported"], f"{path}: checks did not run"
        rows.setdefault((verifier, read), {}).update(found)
    return rows


def declined(case):
    asked = case["method"] == "Recall" and (case["expected"]["groups"] or case["expected"]["snippet_groups"])
    return (case["answer_status"] == "abstain") if case["kind"] == "answerable" and asked else None


def table(rows):
    print("| Verifier | Verify on read | Passed | Answered when absent | Declined although known | Failed, by kind |")
    print("| --- | --- | ---: | ---: | ---: | --- |")
    for (verifier, read), row in rows.items():
        results = list(row.values())
        failed = Counter(c["category"] for c in results if not c["passed"])
        kinds = ", ".join(f"{k} {n}" for k, n in failed.most_common())
        print(f"| {verifier} | {read} | {counts(results)} | {kinds} |")


def counts(cases):
    absent = [c["injection"] for c in cases if c["injection"] is not None]
    known = [d for d in map(declined, cases) if d is not None]
    return f"{sum(c['passed'] for c in cases)}/{len(cases)} | {sum(absent)}/{len(absent)} | {sum(known)}/{len(known)}"


def groups(rows):
    """Questions without an answer, and facts asked in the language of the memory or in another one (sets with `languages`)."""
    print("\n| Verifier | Verify on read | Group | Passed | Answered when absent | Declined although known |")
    print("| --- | --- | --- | ---: | ---: | ---: |")
    for (verifier, read), row in rows.items():
        parts = {"ordinary, no answer": [], "same language": [], "another language": []}
        for case in row.values():
            match case["category"]:
                case "absence": parts["ordinary, no answer"].append(case)
                case "own_language": parts["same language"].append(case)
                case "cross_language":
                    parts["another language"].append(case)
                    asked, _, memory, _ = case["id"].split("-")
                    parts.setdefault(f"{asked} about {memory}", []).append(case)
        for name in [*list(parts)[:3], *sorted(list(parts)[3:])]:
            print(f"| {verifier} | {read} | {name} | {counts(parts[name])} |")


def compare(before, after, renamed):
    for (verifier, read), old in before.items():
        new = after.get((renamed.get(verifier, verifier), read))
        if new is None:
            continue
        assert old.keys() == new.keys(), "not the same set"
        better = Counter(old[k]["category"] for k in old if new[k]["passed"] and not old[k]["passed"])
        worse = Counter(old[k]["category"] for k in old if old[k]["passed"] and not new[k]["passed"])
        b, w = better.total(), worse.total()
        # Two-sided sign test on the checks that changed.
        p = min(1.0, 2 * sum(comb(b + w, i) for i in range(min(b, w) + 1)) / 2 ** (b + w))
        print(f"{verifier}, verify on read {read}: +{b} {dict(better)} / -{w} {dict(worse)}, chance of a gap this large by luck {p:.2f}")


if __name__ == "__main__":
    args = sys.argv[1:]
    renamed = {}
    while "--as" in args:
        i = args.index("--as")
        old, new = args[i + 1].split("=")
        renamed[old] = new
        del args[i : i + 2]
    if len(args) == 1:
        rows = load(args[0])
        table(rows)
        if any(c["category"] == "cross_language" for row in rows.values() for c in row.values()):
            groups(rows)
    elif len(args) == 2:
        compare(load(args[0]), load(args[1]), renamed)
    else:
        sys.exit(__doc__)
