"""Pool the three trials of one build and one query schedule. Include failed calls."""

import argparse
import json
from pathlib import Path

from arrivals import QUERY_HASHES, requests


def summarize(trials):
    trials = sorted(trials, key=lambda report: report["trial"])
    if [t["trial"] for t in trials] != [1, 2, 3]:
        raise ValueError("need exactly one of each trial")
    keys = ("schedule", "query_sha256", "daemon_sha256", "cli_sha256")
    result = {key: trials[0][key] for key in keys}
    schedule = result["schedule"]
    if result["query_sha256"] != QUERY_HASHES[schedule]:
        raise ValueError("unexpected query hash")
    for trial in trials:
        if any(trial[key] != result[key] for key in keys):
            raise ValueError("cannot pool different schedules or executables")
        expected = [args[0] for args in requests(schedule, trial["trial"])]
        if [row["kind"] for row in trial["rows"]] != expected:
            raise ValueError("missing, reordered or unexpected operations")
    result["daemon_peak_kib_by_trial"] = [t["daemon_peak_kib"] for t in trials]
    for kind in ("recall", "context", "capture"):
        rows = [r for t in trials for r in t["rows"] if r["kind"] == kind]
        times = sorted(r["ms"] for r in rows)
        result[kind] = dict(
            attempts=len(rows),
            failed=sum(not r["ok"] for r in rows),
            late=sum(r["late"] for r in rows),
            unavailable=sum(r["off"] for r in rows),
            **{f"p{p}_ms": times[len(rows) * p // 100] for p in (50, 95, 99)},
        )
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, nargs=3)
    print(json.dumps(summarize([json.loads(f.read_bytes()) for f in parser.parse_args().reports]), indent=2))
