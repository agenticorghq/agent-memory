#!/usr/bin/env python3
"""Spike S-5: print the latency tables of RESULTS.md from results/lat.tsv and results/lat-trace.tsv,
and the size table from target/spike/sizes.tsv.  Usage: python3 scripts/report.py [spike dir]"""
import csv
import os
import sys

d = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")


def rows(name):
    p = os.path.join(d, name)
    if not os.path.exists(p):
        return []
    with open(p) as f:
        return list(csv.DictReader(f, delimiter="\t"))


lat = rows("results/lat.tsv")
trace = {r["label"]: r for r in rows("results/lat-trace.tsv")}
if lat:
    floor = float(lat[0]["p50_ms"])
    print("| Operation (fresh process) | n | p50 ms | p95 ms | p99 ms | mean ms | p50 over the exec floor | failures | load before→after | other CPU |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: |")
    for r in lat:
        over = float(r["p50_ms"]) - floor
        print(f"| {r['label']} | {r['n']} | {float(r['p50_ms']):.2f} | {float(r['p95_ms']):.2f} | {float(r['p99_ms']):.2f} | "
              f"{float(r['mean_ms']):.2f} | {over:+.2f} | {r['failures']} | {r['load']} | {r['other_cpu']} |")
    print()
if trace:
    print("Phase p50s from the traced pass (µs; `main` = exec→main):")
    print()
    print("| Operation | n | p50 ms | phases (p50 µs) |")
    print("| --- | ---: | ---: | --- |")
    for label, r in trace.items():
        print(f"| {label} | {r['n']} | {float(r['p50_ms']):.2f} | {r.get('phase_p50_us', '')} |")
    print()
sizes = rows("target/spike/sizes.tsv")
if sizes:
    base = next((int(r["bytes"]) for r in sizes if r["variant"] == "lc-base"), None)
    print("| Binary | Bytes | vs lc-base | Crates (closure / linked) | Linked crates not in lc-base | Dynamic libraries |")
    print("| --- | ---: | ---: | ---: | ---: | --- |")
    for r in sizes:
        b = int(r["bytes"])
        delta = f"{(b - base) / 1024:+.1f} KiB" if base and r["variant"].startswith("lc-") else "-"
        print(f"| `{r['variant']}` | {b:,} | {delta} | {r['crates']} / {r['linked_crates']} | {r['new_linked_vs_base']} | {r['dynamic_libs']} |")
