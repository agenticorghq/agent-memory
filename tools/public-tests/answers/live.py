"""An agent with the real tools of a real server: does it ask memory as we think?

  setup <run> <of run> <server> <stores> <name> [<port>]   for each question of <of run>: which server, and the prompt without memories.
                           The servers take the ports from <port> (7810) on
  up <run>                 starts a server for each store of <run>, on a copy
  down <run>               stops them
  describe <run> <task>    the instructions and tools that come with memory, as an agent gets them
  ask <run> <task>         the request
  call <run> <task> <tool> <json> [<page>]   calls a tool over MCP, and notes it
  calls <run>              counts what was called, and the tokens

<server> is an agent-memoryd built with `--features agent-memoryd/embed`. <stores> are kept stores of `agent-memory-bench beam|memora`, and <name> how they are
called: `100K-{}`, or `weekly-{}`. RA_AGENT names the agent of the stores, if it is not agt_years. With RA_KEEP=1 what the calls gave is kept in texts.jsonl, and RA_STRIP is a
regular expression for what agents shall not see. Needs RA_WORK and the AGENT_MEMORY_*_DIR of the models. Listens on this machine only.
"""
import collections
import fcntl
import json
import os
import pathlib
import re
import shutil
import signal
import subprocess
import sys
import time
import urllib.request

WORK = pathlib.Path(os.environ["RA_WORK"])
PAGE = 24_000  # longer output is cut before the agent sees it
WRITES = {"memory_remember", "memory_forget", "memory_reflect", "memory_reconcile"}


def load(run):
    return json.loads((WORK / "live" / run / "live.json").read_text())


def setup(run, base, server, stores, name, port="7810"):
    about = json.loads((WORK / "in" / base / "about.json").read_text())
    came = json.loads((WORK / "in" / base / "recalled.json").read_text())
    live = {"server": server, "stores": {}, "tasks": {}}
    for task, a in about.items():
        prompt = (WORK / "in" / base / f"{task}.txt").read_text()
        assert prompt.count(came[task]) == 1, task
        store = name.format(a["whose"])
        live["stores"].setdefault(store, {"from": str(pathlib.Path(stores) / store), "port": int(port) + len(live["stores"])})
        live["tasks"][task] = {"store": store, "prompt": prompt.replace(came[task], "[not given here: get them with your memory tools]\n")}
    for folder in (WORK / "live" / run, WORK / "in" / run):
        folder.mkdir(parents=True, exist_ok=True)
    (WORK / "live" / run / "live.json").write_text(json.dumps(live))
    (WORK / "in" / run / "about.json").write_text(json.dumps({t: a | {"run": run} for t, a in about.items()}))


def up(run):
    live = load(run)
    for name, s in live["stores"].items():
        home = WORK / "live" / run / name
        env = os.environ | {
            "HOME": str(home), "XDG_RUNTIME_DIR": str(home / "run"), "XDG_CONFIG_HOME": str(home / "config"), "AGENT_MEMORY_KEYRING": "off",
            "AGENT_MEMORY_DATA_ROOT": str(home / "data"), "AGENT_MEMORY_CONFIG": str(home / "c.toml"),
        }
        if not (home / "key").exists():
            shutil.rmtree(home, ignore_errors=True)  # of a start that failed
            (home / "run").mkdir(parents=True)
            shutil.copytree(s["from"], home / "data")
            subprocess.run(["chmod", "-R", "go-rwx", home], check=True)
            (home / "c.toml").write_text("".join(
                ["[recall]\nverify_on_read = true\n"]
                + [f'{key} = "{os.environ[var]}"\n' for key, var in (("verifier_model_dir", "AGENT_MEMORY_VERIFIER_DIR"), ("deep_verifier_model_dir", "AGENT_MEMORY_DEEP_VERIFIER_DIR"))]))
            subprocess.run([live["server"], "init", "--listen", "127.0.0.1:0", "--socket", home / "run/s.sock"], env=env, check=True, capture_output=True)
        (home / "run/s.sock").unlink(missing_ok=True)
        with open(home / "log", "w") as log:
            p = subprocess.Popen([live["server"], "serve", "--socket", home / "run/s.sock", "--listen", "off", "--mcp-http-listen", f"127.0.0.1:{s['port']}", "--mcp-http-no-tls",
                                  "--download", "manual", "--model-dir", os.environ["AGENT_MEMORY_MODEL_DIR"]], env=env, stdout=log, stderr=log, start_new_session=True)
        (home / "pid").write_text(str(p.pid))
        for _ in range(100):
            if (home / "run/s.sock").exists() or p.poll() is not None:
                break
            time.sleep(0.1)
        time.sleep(0.2)  # a server whose port is taken ends just after it has made the socket
        if p.poll() is not None or not (home / "run/s.sock").exists():
            p.terminate()
            sys.exit(f"{name} did not start: {home / 'log'}. `down {run}` stops the others")
        if not (home / "key").exists():
            said = subprocess.run([live["server"], "mcp-key", "create", os.environ.get("RA_AGENT", "agt_years")], env=env, check=True, capture_output=True, text=True).stdout
            (home / "key").write_text(re.search(r"^key\s+(\S+)", said, re.M)[1])
    print(len(live["stores"]), "servers")


def down(run):
    for pid in (WORK / "live" / run).glob("*/pid"):
        try:
            os.kill(int(pid.read_text()), signal.SIGTERM)
        except ProcessLookupError:
            pass
        pid.unlink()


def rpc(run, store, method, params, session=None):
    headers = {"Authorization": "Bearer " + (WORK / "live" / run / store / "key").read_text(), "Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
    if session:
        headers["mcp-session-id"] = session
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    request = urllib.request.Request(f"http://127.0.0.1:{load(run)['stores'][store]['port']}/mcp", body, headers)
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=60) as r:
        text = r.read().decode()
        if text.startswith(("event", "data")):
            text = [line[5:] for line in text.splitlines() if line.startswith("data:")][-1]
        return json.loads(text), r.headers.get("mcp-session-id")


def start(run, task):
    store = load(run)["tasks"][task]["store"]
    said, session = rpc(run, store, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "agent", "version": "1"}})
    return store, said, session


def describe(run, task):
    store, said, session = start(run, task)
    print(said["result"]["instructions"], *map(json.dumps, rpc(run, store, "tools/list", {}, session)[0]["result"]["tools"]), sep="\n")


def ask(run, task):
    print(load(run)["tasks"][task]["prompt"])


def call(run, task, tool, args, page="1"):
    if tool in WRITES:
        sys.exit("not in this task: memory is for reading only")
    store, _, session = start(run, task)
    said = rpc(run, store, "tools/call", {"name": tool, "arguments": json.loads(args)}, session)[0]
    text, page = "\n".join(c.get("text", "") for c in said.get("result", {}).get("content", [])) or json.dumps(said.get("error")), int(page)
    if strip := os.environ.get("RA_STRIP"):
        text = re.sub(strip, "", text, flags=re.M)
    if page == 1:
        with open(WORK / "live" / run / "calls.jsonl", "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            f.write(json.dumps([task, tool, json.loads(args), len(text) // 4]) + "\n")
        if os.environ.get("RA_KEEP"):
            with open(WORK / "live" / run / "texts.jsonl", "a") as f:
                fcntl.flock(f, fcntl.LOCK_EX)
                f.write(json.dumps([task, tool, json.loads(args), text]) + "\n")
    print(text[(page - 1) * PAGE:page * PAGE])
    if (pages := -(-len(text) // PAGE)) > 1:
        print(f"[page {page} of {pages}: put the number of the page behind the JSON for the next]")


def calls(run):
    tasks, noted = load(run)["tasks"], collections.defaultdict(list)
    for line in open(WORK / "live" / run / "calls.jsonl"):
        task, *rest = json.loads(line)
        noted[task].append(rest)
    recalls = {t: [a for tool, a, _ in noted[t] if tool == "memory_recall"] for t in tasks}
    large = {t: [(a.get("k") or 20) > 50 for a in r] for t, r in recalls.items()}
    n = len(tasks)
    print(f"{n} questions, large at first {sum(r[:1] == [True] for r in large.values())}, large at some time {sum(map(any, large.values()))}, no recall {sum(not r for r in recalls.values())}, "
          f"{sum(map(len, recalls.values())) / n:.1f} recalls and {sum(k for t in tasks for *_, k in noted[t]) / n:.0f} tokens for each")


if __name__ == "__main__":
    todo = {f.__name__: f for f in (setup, up, down, describe, ask, call, calls)}
    if len(sys.argv) < 3 or sys.argv[1] not in todo:
        sys.exit(__doc__)
    todo[sys.argv[1]](*sys.argv[2:])
