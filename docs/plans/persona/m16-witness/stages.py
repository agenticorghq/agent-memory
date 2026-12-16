"""Compare a serial synthetic diagnostic to the first independent run."""
from collections import Counter
import json
from pathlib import Path
import sys


def cases(filename):
    data = json.loads(Path(filename).read_text())
    return [(run["persona"], {k: v for k, v in case.items() if k != "elapsed_us"})
            for run in data["runs"] if run["iteration"] == 0 for case in run["cases"]]


def check(first, diagnostic, log):
    base = cases(first)
    other = cases(diagnostic)
    if base != other or len(base) != 176:
        raise ValueError("the diagnostic must reproduce all 176 cases")
    records = [json.loads(line[len("stages "):]) for line in Path(log).read_text().splitlines()
               if line.startswith("stages ")]
    calls = [(person, c) for person, c in base if c["method"] == "Recall"]
    if len(calls) != 124 or len(calls) != len(records):
        raise ValueError("incomplete Recall trace")

    def complete(groups, labels):
        return all(set(group).intersection(labels) for group in groups)

    issues = []
    matches = Counter()
    for (person, case), entry in zip(calls, records):
        if entry["checkpoint"] != case["id"]:
            raise ValueError("out-of-order trace")
        groups = case["expected"]["groups"]
        if not groups:
            continue
        required = sum(len(g) > 0 for g in groups)
        found = [min((entry["eligible"].index(k) + 1 for k in g if k in entry["eligible"]), default=None)
                 for g in groups]
        selected = complete(groups, entry["selected"])
        eligible = complete(groups, entry["eligible"])
        packed = complete(groups, case["ranked"])
        if case["passed"]:
            matches["passed_with_primary"] += 1
            matches["complete_input"] += int(eligible)
            matches["complete_selection"] += int(selected)
            matches["complete_delivery"] += int(packed)
            continue
        issues.append(dict(persona=person, check=case["id"], route=entry["route"], required=required,
                           eligible_positions=found, complete_input=eligible, complete_selection=selected,
                           selected_count=len(entry["selected"]),
                           complete_delivery=packed, review=entry["review"], considered=entry["considered"],
                           scored=entry["scored"]))
    if len(issues) != sum(not c["passed"] for _, c in base):
        raise ValueError("not all misses are accounted for")
    return dict(cases=len(base), calls=len(calls), control=matches, misses=issues)


if __name__ == "__main__":
    print(json.dumps(check(*sys.argv[1:]), indent=2))
