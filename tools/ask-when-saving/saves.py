"""Agents that are told things and save them, with the real tools of a real server: do they end what the news replaces?

  setup <run> <agent-memoryd> <messages> <port>   a fresh server with 80 notes and those that the messages are about
  describe <run>                                  instructions and tools, as an agent gets them
  ask <run> <n>                                   what the user writes
  call <run> <n> <tool> <json>                    a call over MCP. It is noted
  score <run>                                     A: replaces a memory, B: only looks like it, C: new. SHOW=1 lists the memories
  stop <run>

<agent-memoryd> is built with `--features embed`. Needs SAVES_WORK (an empty folder), SAVES_CLI (the `agent-memory` program) and SAVES_MODELS (the folder of
the installed models). Listens on this machine only. The messages are mixed, always in the same way.
"""

import fcntl
import json
import os
import pathlib
import random
import re
import signal
import sqlite3
import subprocess
import sys
import time
import urllib.request

W, M = pathlib.Path(os.environ["SAVES_WORK"]), os.environ["SAVES_MODELS"].rstrip("/") + "/"
BANK = pathlib.Path(__file__).parents[2] / "crates/agent-memory-testkit/tests/data/consolidation-4.txt"
NOTES = [line[2:] for line in BANK.read_text().splitlines() if line.startswith("- ")][:80]


def tasks(run):
    return json.loads((W / run / "tasks.json").read_text())


def rpc(run, method, params, session=None):
    d = W / run
    h = {"Authorization": "Bearer " + (d / "key").read_text(), "Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
    if session:
        h["mcp-session-id"] = session
    req = urllib.request.Request(
        f"http://127.0.0.1:{(d / 'port').read_text()}/mcp", json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode(), h
    )
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req, timeout=60) as r:
        t = r.read().decode()
        if t.startswith(("event", "data")):
            t = [l[5:] for l in t.splitlines() if l.startswith("data:")][-1]
        return json.loads(t), r.headers.get("mcp-session-id")


def start(run):
    said, s = rpc(run, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "agent", "version": "1"}})
    return said, s


def tool(run, name, args):
    _, s = start(run)
    said = rpc(run, "tools/call", {"name": name, "arguments": args}, s)[0]
    return "\n".join(c.get("text", "") for c in said.get("result", {}).get("content", [])) or json.dumps(said.get("error"))


def env(run):
    h = W / run
    return {k: v for k, v in os.environ.items() if not k.startswith("AGENT_MEMORY")} | {
        "HOME": str(h),
        "XDG_RUNTIME_DIR": str(h / "run"),
        "XDG_CONFIG_HOME": str(h / "config"),
        "AGENT_MEMORY_KEYRING": "off",
        "AGENT_MEMORY_DATA_ROOT": str(h / "data"),
        "AGENT_MEMORY_CONFIG": str(h / "c.toml"),
        "AGENT_MEMORY_SERVER": f"unix://{h}/run/s.sock",
    }


def setup(run, server, messages, port):
    h = W / run
    if h.exists():
        sys.exit("exists")
    (h / "run").mkdir(parents=True)
    os.chmod(h, 0o700)
    os.chmod(h / "run", 0o700)
    ts = []
    lines = [l for l in open(messages) if l.strip() and l[0] != "#"]
    random.Random(1419).shuffle(lines)
    for line in lines:
        kind, old, says = [x.strip() for x in line.split(" | ")]
        ts.append({"kind": kind, "old": None if old == "-" else old, "says": says})
    (h / "c.toml").write_text(
        f'[recall]\nverify_on_read = true\nverifier_model_dir = "{M}verifier-v5-multilingual"\ndeep_verifier_model_dir = "{M}verifier-deep-v1"\n[curator]\nmodel_dir = "{M}curator-0.5b-v3-q8"\n'
    )
    e = env(run)
    subprocess.run([server, "init", "--listen", "127.0.0.1:0", "--socket", h / "run/s.sock"], env=e, check=True, capture_output=True)
    with open(h / "log", "w") as log:
        p = subprocess.Popen(
            [
                server,
                "serve",
                "--socket",
                h / "run/s.sock",
                "--listen",
                "off",
                "--mcp-http-listen",
                f"127.0.0.1:{port}",
                "--mcp-http-no-tls",
                "--download",
                "manual",
                "--model-dir",
                M + "granite-r2",
            ],
            env=e,
            stdout=log,
            stderr=log,
            start_new_session=True,
        )
    (h / "pid").write_text(str(p.pid))
    (h / "port").write_text(port)
    for _ in range(100):
        if (h / "run/s.sock").exists() or p.poll() is not None:
            break
        time.sleep(0.1)
    time.sleep(0.5)
    created = subprocess.run([os.environ["SAVES_CLI"], "agent", "create", "Asks", "--agent-id", "agt_asks"], env=e, capture_output=True, text=True)
    key = subprocess.run([server, "mcp-key", "create", "agt_asks"], env=e, capture_output=True, text=True)
    found = re.search(r"^key\s+(\S+)", key.stdout, re.M)
    if not found:
        sys.exit(f"{created} {key}")
    (h / "key").write_text(found[1])
    for note in NOTES:
        tool(run, "memory_remember", {"text": note})
    for t in ts:
        if t["old"]:
            t["ref"] = re.search(r"m-\w+", tool(run, "memory_remember", {"text": t["old"]}))[0]
    (h / "tasks.json").write_text(json.dumps(ts))
    print(run, len(ts), "messages")


def describe(run):
    said, s = start(run)
    print(said["result"]["instructions"], *map(json.dumps, rpc(run, "tools/list", {}, s)[0]["result"]["tools"]), sep="\n")


def ask(run, n):
    print(tasks(run)[int(n)]["says"])


def call(run, n, name, args):
    t0 = time.time()
    text = tool(run, name, json.loads(args))
    ms = round((time.time() - t0) * 1e3)
    with open(W / run / "calls.jsonl", "a") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.write(json.dumps([int(n), name, json.loads(args), text, ms]) + "\n")
    print(text)


def score(run):
    db = sqlite3.connect(f"file:{next((W / run).glob('data/agents/*/memory.db'))}?mode=ro", uri=True)
    rows = db.execute(
        "select ref, text, status in (2, 3, 4) and (valid_to is null or valid_to > ?) from memories order by rid", (time.time() * 1e3,)
    ).fetchall()
    holds = {ref: held for ref, _, held in rows}
    if os.environ.get("SHOW"):
        for ref, text, held in rows:
            print("  ", "now " if held else "over", ref, text)
    calls = {}
    for line in open(W / run / "calls.jsonl"):
        n, *call = json.loads(line)
        calls.setdefault(n, []).append(call)
    for kind in "ABC":
        c = dict.fromkeys(("messages", "saved", "ended", "ended by the agent", "named something", "named the right one", "text saved twice", "tokens"), 0)
        for n, t in enumerate(tasks(run)):
            if t["kind"] != kind:
                continue
            saves = [(args, text) for tool, args, text, _ in calls.get(n, []) if tool == "memory_remember"]
            named = [text for _, text in saves if "similar, and still" in text]
            refs = {(args.get("text"), ref[0]) for args, text in saves if (ref := re.search(r"m-\w+", text))}
            says = [args for tool, args, *_ in calls.get(n, []) if tool in ("memory_remember", "memory_forget")]
            c["messages"] += 1
            c["saved"] += bool(refs)
            c["ended"] += t["old"] is not None and not holds[t["ref"]]
            c["ended by the agent"] += t["old"] is not None and any(t["ref"] in json.dumps(a) for a in says)
            c["named something"] += bool(named)
            c["named the right one"] += t["old"] is not None and any(t["ref"] in text for text in named)
            c["text saved twice"] += len({text for text, _ in refs}) < len(refs)
            c["tokens"] += sum(len(json.dumps(args)) + len(text) for _, args, text, _ in calls.get(n, [])) // 4
        print(run, kind, ", ".join(f"{k} {v}" for k, v in c.items()))
    known = {t["ref"] for t in tasks(run) if t["old"]} | {
        ref for said in calls.values() for _, _, text, _ in said for ref in re.findall(r"^ok (m-\w+)", text, re.M)
    }
    print(run, "ended besides:", [text for ref, text, held in rows if not held and ref not in known])


def stop(run):
    os.kill(int((W / run / "pid").read_text()), signal.SIGTERM)


if __name__ == "__main__":
    todo = {f.__name__: f for f in (setup, describe, ask, call, score, stop)}
    if len(sys.argv) < 3 or sys.argv[1] not in todo:
        sys.exit(__doc__)
    todo[sys.argv[1]](*sys.argv[2:])
