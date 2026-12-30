"""Whole-Recall latency of several daemons on one machine, measured side by side.

    python3 tools/recall_ab.py --sync --load 4 before=/path/agent-memoryd after=/path/agent-memoryd,threads=1

Each daemon gets its own throwaway store with the same 30 memories. Every question goes to each of them in turn,
in a rotating order, so a noisy machine slows all of them alike. Models: ~/.cache/agent-memory/models.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
import itertools
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

MODELS = Path.home() / ".cache/agent-memory/models"
PEOPLE = ["Ana", "Bo", "Carla", "Dmitri", "Elena", "Farid", "Grace", "Hugo", "Ines", "Jonas"]
TEAMS = ["billing", "search", "payments", "mobile", "data", "support", "design", "security", "growth", "platform"]
DEPLOYS = itertools.product(["Monday", "Tuesday", "Friday"], ["main", "release", "canary"])
HABITS = ["mornings", "short notes", "video calls", "written memos", "afternoons"] * 2
MEMORIES = (
    [f"{p} leads the {t} team" for p, t in zip(PEOPLE, TEAMS)]
    + [f"The {t} service deploys on {day} from the {branch} branch" for t, (day, branch) in zip(TEAMS, DEPLOYS)]
    + [f"{p} prefers {h} for the weekly review with the {t} team" for p, h, t in zip(PEOPLE, HABITS, TEAMS[::-1])]
)
QUESTIONS = (
    [f"Who leads the {t} team right now?" for t in TEAMS]
    + [f"On which day does the {t} service deploy?" for t in TEAMS]
    + [f"How does {p} like to run the weekly review?" for p in PEOPLE]
    + [f"What is the branch the {t} service deploys from, and who should I ask about it?" for t in TEAMS]
)


class Daemon:
    def __init__(self, spec, args):
        self.name, rest = spec.split("=", 1)
        self.binary, *options = rest.split(",")
        options = dict(o.split("=", 1) for o in options)
        verifier = options.get("verifier", args.verifier)
        check = options.get("check", "on" if args.sync else "off") == "on"
        deep = f'deep_verifier_model_dir = "{MODELS / options["deep"]}"\n' if "deep" in options else ""
        threads = f"query_threads = {options['threads']}" if "threads" in options else ""
        self.work = tempfile.TemporaryDirectory()
        root = Path(self.work.name)
        for name in ("data", "config", "state", "run"):
            (root / name).mkdir(mode=0o700)
        self.env = dict(
            HOME=str(root), PATH=os.environ["PATH"], XDG_CONFIG_HOME=str(root / "config"),
            XDG_STATE_HOME=str(root / "state"), XDG_RUNTIME_DIR=str(root / "run"),
            AGENT_MEMORY_DATA_ROOT=str(root / "data"),
        )
        config = root / "config.toml"
        config.write_text(
            f"[embedding]\n{threads}\n[recall]\nverify_on_read = {str(check).lower()}\n"
            f'verifier_model_dir = "{MODELS / verifier}"\n{deep}'
        )
        subprocess.run([self.binary, "init"], env=self.env, capture_output=True, check=True)
        command = [self.binary, "serve", "--listen", "off", "--download", "manual"]
        command += ["--config", str(config), "--model-dir", str(MODELS / "granite-r2")]
        self.server = subprocess.Popen(command, env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.ms, self.degraded, self.answers = [], {}, []

    def call(self, *words):
        out = subprocess.run([self.binary, *words, "--format", "json"], env=self.env, capture_output=True, text=True)
        return out.stdout

    def fill(self):
        for _ in range(100):
            found = re.findall(r"agt_\w+", self.call("agent", "create", "demo"))
            if found:
                break
            time.sleep(0.3)
        self.agent = found[0]
        for text in MEMORIES:
            self.call("remember", text, "--agent", self.agent)
        for i in range(8):
            self.call("recall", f"warm {i}", "--agent", self.agent)

    def ask(self, questions):
        with ThreadPoolExecutor(len(questions)) as clients:
            for reply in clients.map(lambda q: self.call("recall", q, "--agent", self.agent), questions):
                self.note(json.loads(reply))

    def note(self, reply):
        self.ms.append(reply["meta"]["elapsed_ms"])
        self.answers.append([m.get("text") for m in reply["data"].get("memories", [])])
        for reason in reply["meta"].get("degraded", []):
            self.degraded[reason] = self.degraded.get(reason, 0) + 1

    def report(self, first):
        ms, n = sorted(self.ms), len(self.ms)
        status = Path(f"/proc/{self.server.pid}/status").read_text()
        mib = int(re.search(r"VmRSS:\s+(\d+)", status)[1]) // 1024
        same = sum(set(a) == set(b) for a, b in zip(self.answers, first.answers))
        print(
            f"{self.name:<12} mean {sum(ms) / n:5.1f} p50 {ms[n // 2]:>4} p95 {ms[int(n * 0.95)]:>4} max {ms[-1]:>4} ms  {mib} MiB"
            f"  same memories as {first.name}: {same}/{n}  {self.degraded}"
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("daemons", nargs="+", metavar="name=binary[,threads=N][,verifier=DIR][,deep=DIR][,check=on|off]")
    parser.add_argument("--sync", action="store_true", help="verify_on_read = true")
    parser.add_argument("--load", type=int, default=0, help="spinning processes beside the daemons")
    parser.add_argument("--nice", type=int, default=0, help="niceness of that load")
    parser.add_argument("--rounds", type=int, default=2, help="times 40 questions")
    parser.add_argument("--clients", type=int, default=1, help="how many ask a daemon at once")
    parser.add_argument("--unmarked", action="store_true", help="ask without question marks")
    parser.add_argument("--verifier", default="verifier-v5-multilingual")
    args = parser.parse_args()
    daemons, load = [Daemon(spec, args) for spec in args.daemons], []
    try:
        for daemon in daemons:
            daemon.fill()
        time.sleep(5)  # background checks of the new memories
        spin = ["nice", "-n", str(args.nice), "python3", "-c", "while 1: pass"]
        load = [subprocess.Popen(spin) for _ in range(args.load)]
        for turn in range(args.rounds):
            for i, question in enumerate(QUESTIONS):
                first = (i + turn) % len(daemons)
                question = question.rstrip("?") + (f" ({turn})" if turn else "") + ("" if args.unmarked else "?")
                asked = [question] + [f"[{c}] {question}" for c in range(1, args.clients)]
                for daemon in daemons[first:] + daemons[:first]:
                    daemon.ask(asked)
        for daemon in daemons:
            daemon.report(daemons[0])
    finally:
        for process in load:
            process.kill()
            process.wait()
        for daemon in daemons:
            daemon.server.terminate()
            daemon.server.wait(30)


if __name__ == "__main__":
    main()
