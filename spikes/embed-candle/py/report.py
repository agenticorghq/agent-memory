"""Markdown tables from out/bench/*.json (written by run_bench.sh).

Run: python3 -I py/report.py
"""
import json
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
runs = {p.stem: json.loads(p.read_text()) for p in sorted((ROOT / "out" / "bench").glob("*.json"))}
ORDER = ["candle-f32", "candle-f16", "candle-bf16", "candle-q8_0", "ort-f32", "ort-q8", "tract-f32", "tract-q8"]


def f(v, nd=1):
    return "–" if v is None else f"{v:.{nd}f}"


def by(lst, key, val):
    return next((x for x in lst if x.get(key) == val), {})


def table(head, rows):
    out = ["| " + " | ".join(head) + " |", "|" + "|".join(" --- " for _ in head) + "|"]
    out += ["| " + " | ".join(r) + " |" for r in rows]
    return "\n".join(out)


print("### Load and memory (4 threads)\n")
rows = []
for k, r in runs.items():
    if not k.endswith("-t4") and not k.startswith("load-"):
        continue
    L = r["load"]
    rows.append([k, f(L["tokenizer_ms"], 0), f(L["model_ms"], 0), f(L["rss_after_tokenizer_mb"], 0),
                 f(L.get("heap_after_tokenizer_mb"), 0), f(L["rss_after_load_mb"], 0), f(L.get("rss_after_trim_mb"), 0),
                 f(L["peak_rss_load_mb"], 0), f(r.get("rss_after_first_embed_mb"), 0),
                 f(r.get("peak_rss_after_512_mb"), 0), f(r.get("peak_rss_after_batch_mb"), 0),
                 f(r.get("peak_rss_end_mb"), 0) if "long" in r else "–", f(r.get("first_embed_64_ms"), 1)])
print(table(["run", "tokenizer load ms", "model load ms", "RSS after tokenizer MB", "tokenizer heap MB",
             "RSS after load MB", "after malloc_trim MB", "peak during load MB", "RSS after 1st query MB",
             "peak ≤ 512 tok MB", "peak batch 64 MB", "peak 2,048 tok MB", "1st query (64 tok) ms"], rows))

for t in ("t4", "t1"):
    print(f"\n### Single-query latency, ms, {t[1]} thread{'s' if t == 't4' else ''} (p50 / p95, 200 runs)\n")
    rows = []
    for b in ORDER:
        r = runs.get(f"{b}-{t}")
        if not r:
            continue
        cells = [b]
        for n in (16, 64, 256, 512):
            s = by(r["single"], "tokens", n)
            cells.append(f"{f(s.get('p50_ms'), 2)} / {f(s.get('p95_ms'), 2)}")
        other = max(s["other_cores"] for s in r["single"])
        cells += [f(r.get("tokenize_query_p50_ms") * 1000, 0), f"{other:.2f}"]
        rows.append(cells)
    print(table(["backend", "16 tok", "64 tok", "256 tok", "512 tok", "tokenize ~20-tok query p50 µs",
                 "max other procs (cores)"], rows))

for t in ("t4", "t1"):
    print(f"\n### Batch throughput at 128 tokens, memories/s, {t[1]} thread{'s' if t == 't4' else ''}\n")
    rows = []
    for b in ORDER:
        r = runs.get(f"{b}-{t}")
        if not r:
            continue
        cells = [b] + [f(by(r["batch"], "batch", n).get("memories_per_s"), 1) for n in (8, 32, 64)]
        other = max(s["other_cores"] for s in r["batch"])
        cells.append(f"{other:.2f}")
        rows.append(cells)
    print(table(["backend", "batch 8", "batch 32", "batch 64", "max other procs (cores)"], rows))

r2 = runs.get("candle-f32-t2")
if r2:
    print("\n### candle f32 with 2 threads\n")
    cells = ["candle-f32-t2"] + [f"{f(by(r2['single'], 'tokens', n).get('p50_ms'), 2)} / {f(by(r2['single'], 'tokens', n).get('p95_ms'), 2)}" for n in (16, 64, 256, 512)]
    cells += [f(by(r2["batch"], "batch", n).get("memories_per_s"), 1) for n in (8, 32, 64)]
    print(table(["run", "16 tok", "64 tok", "256 tok", "512 tok", "batch 8 /s", "batch 32 /s", "batch 64 /s"], [cells]))

print("\n### Long inputs (p50 of 5 runs, ms; peak RSS of the process, MB)\n")
rows = []
for b in ORDER:
    for t in ("t4", "t1"):
        r = runs.get(f"{b}-{t}")
        if not r:
            continue
        cells = [f"{b}-{t}"]
        for n in (512, 1024, 2048):
            if n == 512:
                cells.append(f(by(r["single"], "tokens", 512).get("p50_ms"), 1))
                continue
            s = by(r["long"], "tokens", n)
            cells.append(s.get("error", f(s.get("p50_ms"), 1)))
        cells.append(f(by(r["long"], "tokens", 2048).get("peak_rss_mb"), 0))
        rows.append(cells)
print(table(["run", "512 tok", "1,024 tok", "2,048 tok", "peak RSS after 2,048 MB"], rows))

print("\n### Measurement conditions\n")
import re  # noqa: E402
rows = []
for k, r in runs.items():
    log = (ROOT / "out" / "bench" / f"{k}.log").read_text()
    m = re.search(r"waited (\d+)s for load < 1.5; loadavg at start: ([\d.]+)", log)
    secs = [x for sec in ("single", "batch", "long") for x in r.get(sec, []) if "other_cores" in x]
    other = max((x["other_cores"] for x in secs), default=None)
    rows.append([k, m.group(2) if m else "–", m.group(1) if m else "–", f(other, 2)])
print(table(["run", "1-min load at start", "waited s", "max other procs during timed sections (cores)"], rows))
