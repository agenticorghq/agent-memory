#!/usr/bin/env python3
"""Percentiles (nearest rank, microseconds) from hyperfine --export-json files."""
import json, math, sys, pathlib

def pct(v, q):
    v = sorted(v)
    return v[max(1, math.ceil(q * len(v))) - 1]

print("name\tn\tload\tp50_us\tp95_us\tp99_us\tmean_us")
for path in sys.argv[1:]:
    for r in json.load(open(path))["results"]:
        if "times" in r:  # hyperfine 1.x
            t = [x * 1e6 for x in r["times"]]
        else:  # hyperfine 2.x
            t = [m["time_wall_clock"]["value"] * 1e6 for m in r["measurements"]]
        load = pathlib.Path(path).with_suffix(".load")
        load = load.read_text().split()[-1] if load.exists() else "?"
        print(f"{r.get('name') or r['command']}\t{len(t)}\t{load}\t{pct(t, .5):.0f}\t{pct(t, .95):.0f}\t{pct(t, .99):.0f}\t{sum(t) / len(t):.0f}")
