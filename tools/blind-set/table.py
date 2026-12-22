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


def split(row):
    """Questions without an answer, and facts asked in the language of the memory or in another one (sets with `languages`)."""
    parts = {"ordinary, no answer": {}, "same language": {}, "another language": {}}
    names = dict(zip(["absence", "own_language", "cross_language"], parts))
    for key, case in row.items():
        if case["category"] in names:
            parts[names[case["category"]]][key] = case
        if case["category"] == "cross_language":
            asked, _, memory, _ = case["id"].split("-")
            parts.setdefault(f"{asked} about {memory}", {})[key] = case
    return dict([*list(parts.items())[:3], *sorted(list(parts.items())[3:])]) if parts["another language"] else {}


def groups(rows):
    print("\n| Verifier | Verify on read | Group | Passed | Answered when absent | Declined although known | Known and found |")
    print("| --- | --- | --- | ---: | ---: | ---: | ---: |")
    for (verifier, read), row in rows.items():
        for name, part in split(row).items():
            known = [c for c in part.values() if c["kind"] == "answerable"]
            print(f"| {verifier} | {read} | {name} | {counts(list(part.values()))} | {sum(c['passed'] for c in known)}/{len(known)} |")


def change(old, new):
    better = Counter(old[k]["category"] for k in old if new[k]["passed"] and not old[k]["passed"])
    worse = Counter(old[k]["category"] for k in old if old[k]["passed"] and not new[k]["passed"])
    b, w = better.total(), worse.total()
    # Two-sided sign test on the checks that changed.
    p = min(1.0, 2 * sum(comb(b + w, i) for i in range(min(b, w) + 1)) / 2 ** (b + w))
    return f"+{b} {dict(better)} / -{w} {dict(worse)}, chance of a gap this large by luck {p:.2f}"


def compare(before, after, renamed):
    for (verifier, read), old in before.items():
        new = after.get((renamed.get(verifier, verifier), read))
        if new is None:
            continue
        assert old.keys() == new.keys(), "not the same set"
        print(f"{verifier}, verify on read {read}: {change(old, new)}")
        for name, part in list(split(old).items())[:3]:
            print(f"    {name}: {change(part, new)}")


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
        if any(map(split, rows.values())):
            groups(rows)
    elif len(args) == 2:
        compare(load(args[0]), load(args[1]), renamed)
    else:
        sys.exit(__doc__)
