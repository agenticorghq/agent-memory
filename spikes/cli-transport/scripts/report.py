#!/usr/bin/env python3
"""Markdown tables for RESULTS.md from target/spike/{sizes.tsv,results/*}.
Usage: python3 scripts/report.py [target/spike]"""
import pathlib, statistics, sys

S = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "target/spike")
R = S / "results"


def rows(path):
    out = {}
    if path.exists():
        for line in path.read_text().splitlines():
            parts = line.split("\t")
            out[parts[0]] = dict(f.split("=", 1) for f in parts[1:] if "=" in f)
    return out


def ms(v):
    try:
        return f"{float(v) / 1000:.2f}"
    except (TypeError, ValueError):
        return "-"


def ph(r, k):  # p50 of a phase "p50/p95", in ms
    return ms(r[k].split("/")[0]) if r and k in r else "-"


def table(head, body):
    print("| " + " | ".join(head) + " |")
    print("| " + " | ".join(["---"] + ["---:"] * (len(head) - 1)) + " |")
    for b in body:
        print("| " + " | ".join(str(x) for x in b) + " |")
    print()


lat, mix = rows(R / "lat.tsv"), rows(R / "mix.tsv")
NAMES = {
    "uds": "V1 AMP frame / UDS", "uds-clap": "V1 with clap", "tcp": "V4 AMP frame / TCP, no TLS",
    "tls-rustls": "V2 AMP frame / TLS, rustls + ring", "tls-rustls-awslc": "V2 rustls + aws-lc-rs",
    "tls-rustls-awslc-nojitter": "V2 rustls + aws-lc-rs, no jitter entropy",
    "tls-ossl-off": "V2 OpenSSL, full handshake", "tls-ossl-on": "V2 OpenSSL, resumed (session file)",
    "tls-ossl-0rtt": "V2 OpenSSL, resumed + 0-RTT reads", "tls-ossl-static-0rtt": "V2 OpenSSL static, 0-RTT reads",
    "grpc": "V3 gRPC / TLS, tonic",
}

# 1. Sizes
print("### Sizes (stripped bytes; MB = 10^6)\n")
sizes = {}
for line in (S / "sizes.tsv").read_text().splitlines()[1:]:
    v, p, b, c, l, libs = line.split("\t")
    sizes.setdefault(v, {})[p] = (int(b), c, l, libs)
body = []
for v, ps in sizes.items():
    mb = lambda p: f"{ps[p][0] / 1e6:.2f}"
    _, c, l, libs = ps["rel-z"]
    body.append([f"`{v}`", mb("rel-z"), mb("rel-s"), mb("release"), f"{c} / {l}", libs.replace(",", ", ")])
table(["Binary", "opt z", "opt s", "opt 3", "crates: closure / linked", "dynamic libraries"], body)

# 2. Headline: interleaved
for op in ["recall", "remember"]:
    floor = mix.get("mix exec-floor")
    print(f"### `{op}`, fresh process per call, interleaved (rel-z, ms)\n")
    body = []
    for key in ["uds", "tcp", "tls-rustls", "grpc", "tls-ossl-0rtt"]:
        r = mix.get(f"mix {key} {op}")
        if not r:
            continue
        over = ms(float(r["p50"]) - float(floor["p50"])) if floor else "-"
        body.append([NAMES[key], ms(r["p50"]), ms(r["p95"]), ms(r["p99"]), ms(r["mean"]), over,
                     ph(r, "main"), ph(r, "args"), ph(r, "runtime"), ph(r, "connect"), ph(r, "handshake"),
                     ph(r, "rr"), ph(r, "exit")])
    if op == "recall" and floor:
        body.insert(0, ["exec floor (`am-uds --version`)", ms(floor["p50"]), ms(floor["p95"]), ms(floor["p99"]), ms(floor["mean"]),
                        "0", "-", "-", "-", "-", "-", "-", "-"])
    n = next(iter(mix.values()))["n"] if mix else "?"
    table(["Variant", "p50", "p95", "p99", "mean", "p50 over floor", "exec→main", "setup", "runtime", "connect",
           "handshake", "request/response", "exit"], body)
print(f"(n = {n} per variant; every round runs each variant once.)\n")

# 3. Sequential, all variants, rel-z
for op in ["recall", "remember"]:
    print(f"### `{op}`, one batch per variant (rel-z, ms; server CPU in µs)\n")
    body = []
    for key, name in NAMES.items():
        r = lat.get(f"rel-z {key} {op}")
        if not r:
            continue
        extra = f" (resumed {r['resumed']}, 0-RTT {r['early']})" if "resumed" in r else ""
        srv = r.get("srv_tls_conn_cpu_us") or r.get("srv_conn_cpu_us") or "-"
        hs = r.get("srv_tls_hs_cpu_us", "-")
        body.append([name + extra, r["n"], ms(r["p50"]), ms(r["p95"]), ms(r["p99"]), ph(r, "main"), ph(r, "args"),
                     ph(r, "connect"), ph(r, "handshake"), ph(r, "rr"), ph(r, "save-tickets"), ph(r, "exit"),
                     srv, hs, r.get("srv_cpu_us_per_call", "-"), r["load"], r.get("other_cpu", "-")])
    table(["Variant", "n", "p50", "p95", "p99", "exec→main", "setup", "connect", "handshake", "request/response",
           "save tickets", "exit", "srv thread CPU/conn", "of which handshake", "srv process CPU/call", "load", "other CPU"], body)

# 4. Profiles, interleaved
print("### Optimization level, interleaved (`recall`, p50 / p95 ms)\n")
body = []
for key in ["uds", "tls-rustls", "grpc"]:
    cells = [NAMES[key]]
    for p in ["rel-z", "rel-s", "release"]:
        r = mix.get(f"mix profile {p} {key} recall")
        cells.append(f"{ms(r['p50'])} / {ms(r['p95'])}" if r else "-")
    body.append(cells)
table(["Variant", "opt z", "opt s", "opt 3"], body)

# 5. Exec floors
print("### Exec floor per binary (`--version`, rel-z, p50 / p95 ms)\n")
body = [[f"`{v}`", f"{ms(r['p50'])} / {ms(r['p95'])}"] for v in sizes if (r := lat.get(f"rel-z {v} exec-floor"))]
table(["Binary", "exec floor"], body)

# 6. RSS
rss = R / "rss.tsv"
if rss.exists():
    print("### Peak RSS (`recall`, rel-z, median of 5, MB)\n")
    body = []
    for line in rss.read_text().splitlines()[1:]:
        v, op, vals = line.split("\t")
        if op == "recall":
            body.append([f"`{v}`", f"{statistics.median(int(x) for x in vals.split()) / 1024:.1f}"])
    table(["Binary", "peak RSS"], body)

# 7. In-process rustls
inproc = rows(R / "inproc.tsv")
if inproc:
    print("### rustls in one process (release harness; µs p50 / p95 / p99)\n")
    body = [[k.replace("rustls-inproc ", ""), r["n"], r["resumed"], r["early"], r["connect"], r["handshake"], r["rr"], r["total"]]
            for k, r in inproc.items()]
    table(["Mode", "n", "resumed", "0-RTT", "connect", "handshake", "request/response", "total"], body)

# 8. Remote
print("### Through the 10 ms RTT relay (rel-z, ms; a real link adds 1 RTT for TCP connect)\n")
body = []
for op in ["recall", "remember"]:
    for key in ["tcp", "tls-rustls", "grpc", "tls-ossl-on", "tls-ossl-0rtt"]:
        r = lat.get(f"rtt10 {key} {op}")
        if r:
            body.append([NAMES[key], op, r["n"], ms(r["p50"]), ms(r["p95"]), ms(r["mean"]), ph(r, "handshake"), ph(r, "rr"),
                         r.get("resumed", "-"), r.get("early", "-")])
table(["Variant", "op", "n", "p50", "p95", "mean", "handshake", "request/response", "resumed", "0-RTT"], body)

# 9. Load
load = rows(R / "load.tsv")
if load:
    print("### 16 parallel CLI processes, 4,000 `recall` calls each (release binaries)\n")
    body = [[NAMES[k.split()[1]], r["calls_per_s"], r["server_cpu_us_per_call"], r["tls_conn_cpu_us"], r["tls_handshake_cpu_us"],
             r["resumed"], r["early"], r["fail"]] for k, r in load.items()]
    table(["Variant", "calls/s", "server CPU/call µs (process)", "TLS thread CPU/conn µs", "of which handshake",
           "resumed", "0-RTT", "failures"], body)

# 10. hyperfine
hf = R / "hf.tsv"
if hf.exists():
    print("### hyperfine cross-check (`recall`, rel-z, no trace, ms)\n")
    body = []
    for line in hf.read_text().splitlines()[1:]:
        name, n, load_, p50, p95, p99, mean = line.split("\t")
        body.append([name, n, ms(p50), ms(p95), ms(p99), ms(mean), load_])
    table(["Variant", "n", "p50", "p95", "p99", "mean", "load"], body)
