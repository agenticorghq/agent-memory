"""Compare a standard audit with the same audit under the diagnostic patch."""
import collections
import json
from pathlib import Path
import sys


def cases(path):
    return [case for run in json.loads(path.read_text())["runs"]
            if run["iteration"] == 0 for case in run["cases"]]


def main(reference, observed, log):
    before, now = cases(reference), cases(observed)
    samples = [json.loads(line[8:]) for line in log.read_text().splitlines()
               if line.startswith("witness ")]
    assert len(before) == len(now) == 176
    for left, right in zip(before, now):
        for key in ("expected", "id", "answer_status", "passed", "ranked",
                    "snippets", "rules", "tokens"):
            assert left[key] == right[key], (key, left["id"])

    totals = collections.defaultdict(collections.Counter)
    calls = [case for case in now if case["method"] == "Recall"]
    assert len(samples) == len(calls) == 124
    for case, event in zip(calls, samples):
        assert case["id"] == event["checkpoint"]
        assert event["packed"] == case["snippets"]
        if not case["expected"]["snippet_groups"]:
            continue
        [[key]] = case["expected"]["snippet_groups"]
        eligible = dict(event["eligible"])
        totals[event["route"]].update(
            required=1,
            accepted=int(key.split("#")[0] in event["accepted"]),
            eligible=int(key in eligible),
            intact=int(eligible.get(key, False)),
            selected=int(key in dict(event["selected"])),
            packed=int(key in event["packed"]),
            passed=int(case["passed"]),
        )
    assert sum(counts["required"] for counts in totals.values()) == 16
    print(json.dumps(totals, sort_keys=True, indent=2))


if __name__ == "__main__":
    main(*(Path(p) for p in sys.argv[1:]))
