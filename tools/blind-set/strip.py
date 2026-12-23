#!/usr/bin/env python3
"""Copy a benchmark report without the texts of the set: ids, results and counts, which is all that table.py reads.

    strip.py <raw report> > <report>
"""

import json
import sys

from table import cases

KEEP = "id category kind method passed answer_status injection ranked primary_at_10".split()


def strip(report):
    kept = []
    for case in cases(report):
        expected = {key: case["expected"][key] for key in ("groups", "snippet_groups")}
        kept.append({**{key: case[key] for key in KEEP}, "expected": expected})
    return {"summary": report["summary"], "cases": kept}


if __name__ == "__main__":
    with open(sys.argv[1], encoding="utf-8") as raw:
        json.dump(strip(json.load(raw)), sys.stdout)
