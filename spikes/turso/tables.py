#!/usr/bin/env python3
"""Prints the RESULTS.md benchmark tables from out/bench_<engine>_<n>.json (Turso vs SQLite)."""
import json
import os
import sys

OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), "out")


def load(engine, n):
    p = os.path.join(OUT, f"bench_{engine}_{n}.json")
    return json.load(open(p)) if os.path.exists(p) else None


def get(d, *path):
    for k in path:
        if d is None or k not in d:
            return None
        d = d[k]
    return d


def ms(s, key="p95_ms"):
    if s is None:
        return "–"
    v = s.get(key) if isinstance(s, dict) else s
    if v is None:
        return "–"
    return f"{v:.3f}" if v < 1 else (f"{v:.2f}" if v < 100 else f"{v:.0f}")


def num(v, fmt="{:,.0f}"):
    return "–" if v is None else fmt.format(v)


def ratio(t, s):
    if t is None or s is None or s == 0:
        return "–"
    r = t / s
    return f"{r:.2f}×" if r < 0.1 else f"{r:.1f}×"


QUERIES = [
    ("FTS, frequent term, top-50 + filter (engine's best shape)", ["query", "fts_single_frequent"], ["query", "fts_design_frequent"]),
    ("FTS, rare term, top-50 + filter (engine's best shape)", ["query", "fts_single_rare"], ["query", "fts_design_rare"]),
    ("FTS, frequent term, two round trips (top-200 rids, then fetch + filter)", ["query", "fts_two_step_frequent"], ["query", "fts_two_step_frequent"]),
    ("FTS, rare term, two round trips", ["query", "fts_two_step_rare"], ["query", "fts_two_step_rare"]),
    ("FTS frequent, after ~1,000 small commits", ["query_after_small_commits", "fts_single_frequent"], ["query_after_small_commits", "fts_design_frequent"]),
    ("FTS rare, after ~1,000 small commits", ["query_after_small_commits", "fts_single_rare"], ["query_after_small_commits", "fts_design_rare"]),
    ("Vector exact top-50, hot index (Turso: table scan; SQLite: vec0 f32)", ["query", "vec_exact_top50"], ["query", "vec_exact_top50"]),
    ("Vector exact top-50, scan of memory_vectors (same SQL both)", ["query", "vec_scan_canonical_top50"], ["query", "vec_scan_canonical_top50"]),
    ("Binary codes top-400 + f32 rerank top-50", ["query", "vec_bits400_rerank50"], ["query", "vec_bits400_rerank50"]),
    ("Core-resident binary codes: popcount scan in Rust top-400 + SQL rerank top-50", ["query", "vec_core_bits400_rerank50"], ["query", "vec_core_bits400_rerank50"]),
    ("  of which the in-memory popcount scan", ["query", "vec_core_bits_scan_only"], ["query", "vec_core_bits_scan_only"]),
    ("Rerank 400 candidates by memory_vectors PK", ["query", "rerank400_pk"], ["query", "rerank400_pk"]),
    ("Rerank 400 candidates by `space_id = 1 AND memory_rid IN (...)`", ["query", "rerank400_composite_in"], ["query", "rerank400_composite_in"]),
    ("H1 entity by name_key", ["query", "H1_name_key"], ["query", "H1_name_key"]),
    ("H2 entity by alias", ["query", "H2_alias"], ["query", "H2_alias"]),
    ("H5 out-edges, subject + predicate", ["query", "H5_out_pred"], ["query", "H5_out_pred"]),
    ("H5 for hub nodes", ["query", "H5_out_pred_hubs"], ["query", "H5_out_pred_hubs"]),
    ("H6 in-edges, object + predicate", ["query", "H6_in_pred"], ["query", "H6_in_pred"]),
    ("H5 written without explicit `subject_rid IS NOT NULL`", ["query", "H5_without_explicit_not_null"], ["query", "H5_without_explicit_not_null"]),
    ("H7 depth-2 expansion (≤ 64 nodes, IN lists)", ["query", "H7_depth2"], ["query", "H7_depth2"]),
    ("H8 entity's recent mentions", ["query", "H8_mentions_recent"], ["query", "H8_mentions_recent"]),
    ("H11 recent memories", ["query", "H11_recent"], ["query", "H11_recent"]),
    ("Fetch 50 memories by rid", ["query", "fetch50_by_rid"], ["query", "fetch50_by_rid"]),
]


def tables(n):
    t, s = load("turso", n), load("sqlite", n)
    if t is None and s is None:
        return
    print(f"\n### {n:,} memories\n")
    print("| Read (p50 / p95 ms) | Turso 0.8.4 | SQLite + FTS5 + sqlite-vec | Turso / SQLite (p95) |")
    print("| --- | --- | --- | --- |")
    for label, tp, sp in QUERIES:
        a, b = get(t, *tp), get(s, *sp)
        print(f"| {label} | {ms(a, 'p50_ms')} / {ms(a)} | {ms(b, 'p50_ms')} / {ms(b)} | {ratio(get(a, 'p95_ms'), get(b, 'p95_ms'))} |")
    print(f"| Binary path recall@50 vs exact | {num(get(t, 'query', 'vec_bits_recall_at_50'), '{:.3f}')} | {num(get(s, 'query', 'vec_bits_recall_at_50'), '{:.3f}')} | |")
    print()
    print("| Write / open / size | Turso 0.8.4 | SQLite + FTS5 + sqlite-vec | Turso / SQLite |")
    print("| --- | --- | --- | --- |")
    rows = [
        ("Raw 4 KiB write + fsync on this disk, p50 / p95 ms", ["write", "raw_fsync_4k"], "lat"),
        ("Single-row durable ack (memory + FTS + event; 1 txn; FULL), p50 / p95 ms", ["write", "ack_single_row_full"], "lat"),
        ("Single-row ack, synchronous = NORMAL, p50 / p95 ms", ["write", "ack_single_row_normal"], "lat"),
        ("Group commit: 64 acks/txn, savepoint per op (design), acks/s", ["write", "group_commit_acks_per_s"], "rate"),
        ("Group commit: 64 acks as one multi-row INSERT, acks/s", ["write", "group_commit_multirow_acks_per_s"], "rate"),
        ("Pipeline commit (3 vector rows + mentions + UPDATE, 64/txn), ops/s", ["write", "pipeline_ops_per_s"], "rate"),
        ("Bulk load, memories/s (100 rows per INSERT, + vectors + mentions)", ["load", "memories_per_s"], "rate"),
        ("Bulk load total, s (nodes + memories + edges)", ["load", "total_s"], "secs"),
        ("File size after load + checkpoint, MB", ["load", "db_bytes"], "mb"),
        ("Open + pragmas + schema check + close, p50 / p95 ms", ["open", "open_pragmas_query_close"], "lat"),
        ("Open + first FTS query (rare) + close, p50 / p95 ms", ["open", "open_first_fts_close"], "lat"),
        ("Open + first FTS query (frequent) + close, p50 / p95 ms", ["open", "open_first_fts_frequent_close"], "lat"),
        ("RSS growth: open one store / + one frequent FTS query, MiB", ["open"], "rss"),
        ("Process RSS before → after the FTS section of the query phase (the 100k Turso run still holds load-phase memory), MiB", ["query"], "rssq"),
    ]
    for label, path, kind in rows:
        a, b = get(t, *path), get(s, *path)
        if kind == "lat":
            r = ratio(get(a, "p95_ms"), get(b, "p95_ms"))
            print(f"| {label} | {ms(a, 'p50_ms')} / {ms(a)} | {ms(b, 'p50_ms')} / {ms(b)} | {r} |")
        elif kind == "rate":
            print(f"| {label} | {num(a)} | {num(b)} | {ratio(a, b)} |")
        elif kind == "secs":
            print(f"| {label} | {num(a, '{:.1f}')} | {num(b, '{:.1f}')} | {ratio(a, b)} |")
        elif kind == "mb":
            print(f"| {label} | {num(a / 1e6 if a else None, '{:.0f}')} | {num(b / 1e6 if b else None, '{:.0f}')} | {ratio(a, b)} |")
        elif kind == "kib":
            print(f"| {label} | {num(a / 1024 if a else None, '{:.0f}')} | {num(b / 1024 if b else None, '{:.0f}')} | |")
        elif kind == "rssq":
            fq = lambda d: "–" if d is None else f"{d['rss_kib_start'] / 1024:.0f} → {d['rss_kib_after_fts'] / 1024:.0f}"
            print(f"| {label} | {fq(a)} | {fq(b)} | |")
        elif kind == "rss":
            fa = lambda d: "–" if d is None else f"{d['rss_kib_delta_open'] / 1024:.1f} / {d['rss_kib_delta_after_fts'] / 1024:.1f}"
            print(f"| {label} | {fa(a)} | {fa(b)} | |")
    loads = sorted({round(v, 2) for d in (t, s) if d for k, v in d.items() if k.startswith("load1_before")})
    if loads:
        print(f"\n1-minute load average at the start of the timed sections: {min(loads)}–{max(loads)}.")


def fleet():
    t, s = load("turso", 1000), load("sqlite", 1000)
    if not (get(t, "fleet") or get(s, "fleet")):
        return
    print("\n### Fleet: 256 stores of 1,000 memories open at once\n")
    print("| | Turso 0.8.4 | SQLite + FTS5 + sqlite-vec |")
    print("| --- | --- | --- |")
    for label, key, f in [
        ("File size per store, MB", "file_bytes", lambda v: f"{v / 1e6:.1f}"),
        ("Open (open + pragmas + schema check), p50 / p95 ms", "open", lambda v: f"{ms(v, 'p50_ms')} / {ms(v)}"),
        ("First H1 + FTS + vector query per store, p50 / p95 ms", "first_queries", lambda v: f"{ms(v, 'p50_ms')} / {ms(v)}"),
        ("RSS per open store after open, KiB", "rss_kib_per_store_open", lambda v: f"{v:,.0f}"),
        ("RSS per open store after one query of each kind, KiB", "rss_kib_per_store_after_queries", lambda v: f"{v:,.0f}"),
        ("File descriptors per open store", "fds_per_store", lambda v: f"{v:.1f}"),
    ]:
        a, b = get(t, "fleet", key), get(s, "fleet", key)
        print(f"| {label} | {'–' if a is None else f(a)} | {'–' if b is None else f(b)} |")


for n in (100000, 1000000):
    tables(n)
fleet()
