#!/usr/bin/env python3
"""Tables of RESULTS.md from out/*.json. Run from spikes/libsql: python3 tables.py [n ...]

Parity rows: each engine ran the query/write/open phases twice, interleaved ABBA (sqlite r1, libsql r1,
libsql r2, sqlite r2); a cell is the mean of the two rounds' p50 and p95 (ms). The 1M runs have one
round per engine on the same file.
"""
import json, os, sys, glob

def load(path):
    try:
        return json.load(open(path))
    except Exception:
        return None

ONLY = None  # e.g. {"r3", "r4"}: restrict the parity tables to these rounds


def rounds(engine, n, kinds="r"):
    out = []
    for p in sorted(sum((glob.glob(f"out/bench_{engine}_{n}_{k}[0-9].json") for k in kinds), [])):
        tag = p.rsplit("_", 1)[1].split(".")[0]
        if ONLY and tag not in ONLY and not tag.startswith("w"):
            continue
        d = load(p)
        if d:
            out.append(d)
    return out

def get(d, path):
    for k in path.split("/"):
        if d is None or k not in d:
            return None
        d = d[k]
    return d

def cell(rs, path, key):
    vals = [get(r, path) for r in rs]
    vals = [v[key] if isinstance(v, dict) else v for v in vals if v is not None]
    if not vals:
        return None
    return sum(vals) / len(vals)

def fmt(x):
    if x is None:
        return "n/a"
    if abs(x) >= 100:
        return f"{x:,.0f}"
    if abs(x) >= 10:
        return f"{x:.1f}"
    if abs(x) >= 1:
        return f"{x:.2f}"
    return f"{x:.3f}"

READS = [
    ("FTS5 frequent term, top-50, design H16 shape", "query/fts_design_frequent"),
    ("FTS5 rare term, top-50, design H16 shape", "query/fts_design_rare"),
    ("FTS5 frequent, two round trips", "query/fts_two_step_frequent"),
    ("FTS5 rare, two round trips", "query/fts_two_step_rare"),
    ("FTS5 frequent-only window (AM-ADR-47: newest 2,000 + bm25)", "query/fts_window_frequent"),
    ("FTS5 frequent after ~1,000 small commits", "query_after_small_commits/fts_design_frequent"),
    ("Core binary codes top-400 + PK rerank (cosine in the core)", "query/vec_core_bits400_rerank50"),
    ("  of which: PK fetch of 400 vectors + rerank", "query/rerank400_pk"),
    ("H1 entity by name_key", "query/H1_name_key"),
    ("H2 entity by alias", "query/H2_alias"),
    ("H5 one hop, out-edges + predicate", "query/H5_out_pred"),
    ("H5 for hub nodes", "query/H5_out_pred_hubs"),
    ("H6 one hop, in-edges + predicate", "query/H6_in_pred"),
    ("H7 depth 2 (≤ 64 nodes, IN lists)", "query/H7_depth2"),
    ("H8 entity's recent mentions", "query/H8_mentions_recent"),
    ("H11 recent memories", "query/H11_recent"),
    ("Fetch 50 memories by rid", "query/fetch50_by_rid"),
]

WRITES = [
    ("Raw 4 KiB write + fsync on this disk", "write/raw_fsync_4k"),
    ("Durable one-row ack (memory + FTS5 + event, 1 txn, FULL)", "write/ack_single_row_full"),
    ("One-row ack, synchronous = NORMAL", "write/ack_single_row_normal"),
    ("Open + pragmas + schema check + close", "open/open_pragmas_query_close"),
    ("Open + first FTS query (rare) + close", "open/open_first_fts_close"),
    ("Open + first FTS query (frequent) + close", "open/open_first_fts_frequent_close"),
]

def parity(n):
    s, l = rounds("sqlite", n), rounds("libsql", n)
    if not s or not l:
        print(f"(no rounds for n={n})")
        return
    print(f"\n#### n = {n:,} ({len(s)} + {len(l)} rounds)\n")
    print("| Read, p50 / p95 ms | SQLite 3.54.1 | libSQL (SQLite 3.47.0) | libSQL / SQLite, p50 · p95 |")
    print("| --- | --- | --- | --- |")
    for label, path in READS:
        a50, a95 = cell(s, path, "p50_ms"), cell(s, path, "p95_ms")
        b50, b95 = cell(l, path, "p50_ms"), cell(l, path, "p95_ms")
        if a95 is None and b95 is None:
            continue
        ratio = f"{b50 / a50:.2f}× · {b95 / a95:.2f}×" if a95 and b95 else "n/a"
        print(f"| {label} | {fmt(a50)} / {fmt(a95)} | {fmt(b50)} / {fmt(b95)} | {ratio} |")
    print()
    # Write rows: the read rounds plus the extra write-only rounds (w2, w3 at 1M).
    s, l = rounds("sqlite", n, "rw"), rounds("libsql", n, "rw")
    print(f"\nWrite rounds: {len(s)} + {len(l)}.\n")
    print("| Write / open, p50 / p95 ms unless noted | SQLite 3.54.1 | libSQL (SQLite 3.47.0) | libSQL / SQLite |")
    print("| --- | --- | --- | --- |")
    for label, path in WRITES:
        a50, a95 = cell(s, path, "p50_ms"), cell(s, path, "p95_ms")
        b50, b95 = cell(l, path, "p50_ms"), cell(l, path, "p95_ms")
        if a95 is None and b95 is None:
            continue
        ratio = f"{b50 / a50:.2f}× · {b95 / a95:.2f}×" if a95 and b95 else "n/a"
        print(f"| {label} | {fmt(a50)} / {fmt(a95)} | {fmt(b50)} / {fmt(b95)} | {ratio} |")
    for label, path in [("Group commit, 64 acks/txn, savepoint per op, acks/s", "write/group_commit_acks_per_s"),
                        ("Pipeline commit (vector + code row, mentions, UPDATE; 64/txn), ops/s", "write/pipeline_ops_per_s"),
                        ("RSS growth: open one store (cache_size 2 MiB), KiB", "open/rss_kib_delta_open"),
                        ("RSS growth: + one frequent FTS query, KiB", "open/rss_kib_delta_after_fts")]:
        a, b = cell(s, path, None), cell(l, path, None)
        ratio = f"{b / a:.2f}×" if a and b else "n/a"
        print(f"| {label} | {fmt(a)} | {fmt(b)} | {ratio} |")
    loads = []
    for r in s + l:
        loads += [v for k, v in r.items() if k.startswith("load1_before_")]
    if loads:
        print(f"\n1-minute load at the start of the timed sections: {min(loads):.2f}–{max(loads):.2f} (median {sorted(loads)[len(loads)//2]:.2f}).")

def loads_table(n):
    for e in ["sqlite", "libsql"]:
        d = load(f"out/bench_{e}_{n}_load.json")
        if d and "load" in d:
            x = d["load"]
            print(f"- {e} load n={n}: {x['memories_per_s']:.0f} memories/s, memories {x['memories_s']:.1f} s, edges {x['edges_s']:.1f} s, total {x['total_s']:.1f} s, file {x['db_bytes']/1e6:.1f} MB, load1 {d.get('load1_before_load')}")

def fleet():
    for e in ["sqlite", "libsql"]:
        d = load(f"out/bench_{e}_1000_fleet.json")
        if d and "fleet" in d:
            f = d["fleet"]
            print(f"- {e} fleet: {f['stores']} stores × {f['memories_per_store']} memories ({f['file_bytes']/1e6:.1f} MB): open p50/p95 {f['open']['p50_ms']:.3f}/{f['open']['p95_ms']:.3f} ms; first queries p50/p95 {f['first_queries']['p50_ms']:.3f}/{f['first_queries']['p95_ms']:.3f} ms; RSS/store {f['rss_kib_per_store_open']:.0f} KiB after open, {f['rss_kib_per_store_after_queries']:.0f} KiB after queries; fds/store {f['fds_per_store']:.1f}; load1 {d.get('load1_before_fleet')}")

def vec():
    for p in sorted(glob.glob("out/vec_*.json")):
        d = load(p)
        if not d:
            continue
        print(f"\n- {os.path.basename(p)}: {d.get('variant')} | vectors: {d.get('vectors')}")
        b = d.get("build")
        if b:
            idx = [x for x in b.get("bytes_by_object", []) if "shadow:" in x and "meta" not in x]
            print(f"  build: {b['rows']} rows in {b['seconds']:.0f} s ({b['rows_per_s']:.0f} rows/s), file {b['db_bytes']/1e6:.0f} MB, index {idx}, curve {b.get('ms_per_row_curve(rows, ms/row over last step, load1)')}")
        q = d.get("query", {})
        for k, v in q.items():
            if isinstance(v, dict) and "recall_at_50" in v:
                print(f"  {k}: recall@50 {v['recall_at_50']:.4f} (p05 {v.get('recall_p05', 0):.2f}); p50/p95 {v['latency']['p50_ms']:.2f}/{v['latency']['p95_ms']:.2f} ms; load {v.get('load1_before')}")
        i = d.get("insert")
        if i:
            print(f"  insert: one row/txn p50/p95 {i['single_row_txn_full']['p50_ms']:.2f}/{i['single_row_txn_full']['p95_ms']:.2f} ms; 64/txn {i['group64_rows_per_s']:.0f} rows/s (per row p50/p95 {i['group64_per_row']['p50_ms']:.3f}/{i['group64_per_row']['p95_ms']:.3f} ms); delete p50/p95 {i['delete_single_row_txn_full']['p50_ms']:.2f}/{i['delete_single_row_txn_full']['p95_ms']:.2f}; file {i['db_bytes']/1e6:.0f} MB; integrity {i.get('integrity_check')}; load {i.get('load1_before')}")

if __name__ == "__main__":
    args = sys.argv[1:]
    if args and args[0].startswith("--only="):
        ONLY = set(args.pop(0).split("=", 1)[1].split(","))
    ns = [int(x) for x in args] or [100000, 1000000]
    for n in ns:
        loads_table(n)
        parity(n)
    fleet()
    vec()


def vec_table(n=100000):
    """Markdown table of §5.2 from out/vec_libsql_*_<n>_wiki*.json."""
    rows = []
    none = load(f"out/vec_libsql_none_{n}_wiki.json") or {}
    base_ins = none.get("insert", {})
    q = none.get("query", {})
    for kp in [400, 800, 1600]:
        v = q.get(f"core codes popcount top-{kp} + exact rerank by PK")
        if v:
            rows.append((f"**Design: core codes, popcount top-{kp} + PK rerank**", f"{v['recall_at_50']:.3f}", f"{v['latency']['p50_ms']:.2f} / {v['latency']['p95_ms']:.2f}",
                         "codes loaded in {:.0f} ms".format(q.get('core_codes_load_ms', 0)), "`code` column, 48 B/row", f"{base_ins['single_row_txn_full']['p50_ms']:.2f} / {base_ins['single_row_txn_full']['p95_ms']:.2f}",
                         f"{base_ins['group64_rows_per_s']:,.0f} ({base_ins['group64_per_row']['p50_ms']:.3f} / {base_ins['group64_per_row']['p95_ms']:.3f})", "5.6 MB resident (56 B/row)"))
    for v, tag, label in [("f32_1bit", "wiki", "libSQL `float1bit` neighbours (search_l 200)"), ("f32_1bit", "wiki_sl1000", "libSQL `float1bit`, `search_l=1000`"),
                          ("f32_8", "wiki", "libSQL `float8` neighbours"), ("f8_1bit", "wiki", "libSQL `F8_BLOB` column, `float1bit` neighbours")]:
        d = load(f"out/vec_libsql_{v}_{n}_{tag}.json")
        if not d:
            continue
        b, qq, i = d.get("build", {}), d.get("query", {}), d.get("insert", {})
        idx = next((int(x.split(": ")[1]) for x in b.get("bytes_by_object", []) if x.startswith("mv_idx_shadow:")), 0)
        curve = b.get("ms_per_row_curve(rows, ms/row over last step, load1)", [])
        bt = f"{b.get('seconds', 0):.0f} s ({curve[0][1]:.1f} → {curve[-1][1]:.1f} ms/row)" if curve else "n/a"
        ins = i.get("single_row_txn_full")
        g = i.get("group64_per_row")
        for kq in [50, 100, 200]:
            key = "vector_top_k(50)" if kq == 50 else f"vector_top_k({kq}) + exact rerank by PK"
            x = qq.get(key)
            if not x:
                continue
            first = kq == 50
            rows.append((label + ("" if first else f", k = {kq} + rerank"), f"{x['recall_at_50']:.3f}", f"{x['latency']['p50_ms']:.2f} / {x['latency']['p95_ms']:.2f}",
                         bt if first else "", "" if not first else f"{idx / 1e6:,.0f} MB ({idx / n / 1e3:.1f} KB/row)",
                         (f"{ins['p50_ms']:.2f} / {ins['p95_ms']:.2f}" if ins and first else ""),
                         (f"{i['group64_rows_per_s']:,.0f} ({g['p50_ms']:.2f} / {g['p95_ms']:.2f})" if g and first else ""), "page cache (≤ cache_size + mmap)" if first else ""))
    print("| Path | recall@50 | query p50 / p95 ms | build (100k rows) | index on disk | durable one-row insert p50 / p95 ms | 64 inserts per txn: rows/s (per row p50 / p95 ms) | RAM |")
    print("| --- | --- | --- | --- | --- | --- | --- | --- |")
    for r in rows:
        print("| " + " | ".join(r) + " |")


def enc_table():
    """§7: libSQL + SQLite3MultipleCiphers, plain vs AES-256-CBC, same binary (mean of rounds)."""
    def rs(prefix):
        return [d for d in (load(p) for p in sorted(glob.glob(f"out/bench_libsql_100000_{prefix}_r*.json"))) if d]
    # Only the rounds interleaved in run_enc2.sh (aes r1, plain r3, aes r2, plain r4); plain r1/r2 ran
    # an hour earlier under a different load and are kept in out/ but not compared.
    plain = [d for d in (load(f"out/bench_libsql_100000_enc_plain_{r}.json") for r in ["r3", "r4"]) if d]
    aes = rs("enc_aes256cbc")
    if not plain or not aes:
        print("(encryption runs missing)")
        return
    def loadrate(rr):
        v = [r["load"]["memories_per_s"] for r in rr if "load" in r]
        return sum(v) / len(v) if v else None
    print(f"| Measure ({len(plain)} plain + {len(aes)} encrypted rounds) | plain | AES-256-CBC | overhead |")
    print("| --- | --- | --- | --- |")
    a, b = loadrate(plain), loadrate(aes)
    if a and b:
        print(f"| Bulk load, memories/s | {a:,.0f} | {b:,.0f} | {100 * (a / b - 1):+.0f} % time |")
    for label, path, key in [("Durable one-row ack, p50 ms", "write/ack_single_row_full", "p50_ms"), ("Durable one-row ack, p95 ms", "write/ack_single_row_full", "p95_ms"),
                             ("One-row ack, NORMAL, p50 ms", "write/ack_single_row_normal", "p50_ms"),
                             ("FTS5 frequent top-50, p50 ms", "query/fts_design_frequent", "p50_ms"), ("FTS5 rare top-50, p50 ms", "query/fts_design_rare", "p50_ms"),
                             ("H5 one hop, p50 ms", "query/H5_out_pred", "p50_ms"), ("H7 depth 2, p50 ms", "query/H7_depth2", "p50_ms"),
                             ("Fetch 50 memories by rid, p50 ms", "query/fetch50_by_rid", "p50_ms"),
                             ("Open + first FTS query (frequent), cache 2 MiB, p50 ms", "open/open_first_fts_frequent_close", "p50_ms")]:
        x, y = cell(plain, path, key), cell(aes, path, key)
        if x and y:
            print(f"| {label} | {fmt(x)} | {fmt(y)} | {100 * (y / x - 1):+.0f} % |")
    for label, path in [("Group commit, 64 acks/txn, acks/s", "write/group_commit_acks_per_s"), ("Pipeline commit, ops/s", "write/pipeline_ops_per_s")]:
        x, y = cell(plain, path, None), cell(aes, path, None)
        if x and y:
            print(f"| {label} | {fmt(x)} | {fmt(y)} | {100 * (x / y - 1):+.0f} % time |")
