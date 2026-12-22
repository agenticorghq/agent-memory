"""One Linux trial of the offline M17 loopback workload. See m17-verification.md."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import random
import shutil
import socket
import subprocess
import tempfile
import time


QUERY_HASHES = {
    "short": "97590471dc9c36931165f0625362a77c9325200064c293544c4ba57e98e539c7",
    "long": "d8e35694d09ca8daee1e75c69dc7e9a696d8e57438fd2a8dffbf7d1d9decfcdf",
}


def queries(schedule):
    # The M5 expansion and M10 length experiment use the same initial 300 lines.
    seed = Path(__file__).with_name("arrival_seed.txt").read_bytes()
    if hashlib.sha256(seed).hexdigest() != "eb1409bfc50ca34cccd8b3138fe91a4f76ef1c8d1b48c004585fca8098ac8d45":
        raise ValueError("the 300 initial inputs changed")
    lines = seed.decode().splitlines()
    vocabulary = sorted(set(" ".join(lines).split()))
    rng = random.Random(42)
    while len(lines) < 1000:
        line = " ".join(rng.sample(vocabulary, 10))
        if line not in lines:
            lines.append(line)
    if schedule == "long":
        lines = [a + " " + b for a, b in zip(lines, lines[500:] + lines[:500])]
    if hashlib.sha256(("\n".join(lines) + "\n").encode()).hexdigest() != QUERY_HASHES[schedule]:
        raise ValueError("the query generator disagrees with the frozen inputs")
    return iter(lines)


def requests(schedule, trial):
    kinds = ["recall"] * 600 + ["context"] * 300 + ["capture"] * 100
    random.Random(41 + trial).shuffle(kinds)
    inputs = queries(schedule)
    for index, kind in enumerate(kinds):
        if kind == "recall":
            yield kind, next(inputs)
            continue
        if kind == "context":
            body = dict(brief=True, include_primer=False, max_tokens=512, touched=dict(tools=["calendar"]))
        else:
            messages = [
                dict(role="user", text=f"The next planning session {index} is tomorrow."),
                dict(role="assistant", text="I will check your calendar first."),
            ]
            body = dict(events=[dict(episode=dict(messages=messages))])
        yield kind, "--input-json", json.dumps(body)


def wal_size(path):
    try:
        return path.stat().st_size
    except FileNotFoundError:
        return 0


def exercise(cli, root, env, schedule, trial):
    wal = next((root / "data").glob("**/memory.db")).with_name("memory.db-wal")

    def call(due, kind, *args):
        row = dict(kind=kind, ok=False, late=False, off=False, walbefore=wal_size(wal))
        row["wait_ms"] = (time.monotonic() - due) * 1000
        try:
            proc = subprocess.run(
                [cli, kind, *args, "--format", "json"], cwd=root, env=env, capture_output=True, timeout=10
            )
            row["ms"] = (time.monotonic() - due) * 1000
            row["exit"] = proc.returncode
            body = json.loads(proc.stdout)
            row["code"] = (body.get("error") or {}).get("code")
            meta = body["meta"]
            degraded = meta.get("degraded") or []
            row.update(
                ok=proc.returncode == 0 and body["ok"],
                late="vector_late" in degraded,
                degraded=degraded,
                off=any(d.startswith("vector_") and d != "vector_late" for d in degraded),
                elapsed=meta.get("elapsed_ms", 0),
                tokens=meta.get("tokens", 0),
            )
        except (OSError, subprocess.TimeoutExpired, KeyError, ValueError, AttributeError, TypeError) as error:
            row.setdefault("ms", (time.monotonic() - due) * 1000)
            row["code"] = type(error).__name__
        row["walafter"] = wal_size(wal)
        return row

    for index in range(160):
        warm = call(time.monotonic(), "recall", f"warm the vector index {index}")
        if warm["ok"] and not warm["off"] and not warm["late"]:
            break
        time.sleep(0.25)
    else:
        raise RuntimeError("no warm, vector-enabled Recall succeeded")

    work = list(requests(schedule, trial))
    with ThreadPoolExecutor(max_workers=8) as pool:
        pending = []
        start = time.monotonic() + 0.2
        for index, args in enumerate(work):
            due = start + index * 0.040
            time.sleep(max(0, due - time.monotonic()))
            pending.append(pool.submit(call, due, *args))
        return [future.result() for future in pending]


def run(args, root):
    home = dict(
        HOME=root,
        XDG_CONFIG_HOME=root / "config",
        XDG_STATE_HOME=root / "state",
        XDG_RUNTIME_DIR=root / "run",
        AGENT_MEMORY_DATA_ROOT=root / "data",
    )
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        address = f"127.0.0.1:{sock.getsockname()[1]}"
    command = [args.daemon, "serve", "--listen", address, "--download", "manual", "--model-dir", args.model]
    if args.config:
        command += ["--config", args.config]
    server = subprocess.Popen(command, env=home, cwd=root, stdout=subprocess.DEVNULL)
    try:
        for _ in range(300):
            if server.poll() is not None:
                raise RuntimeError("daemon failed during startup")
            if (root / "run/agent-memory/agent-memoryd.sock").exists():
                break
            time.sleep(0.1)
        else:
            raise TimeoutError("daemon did not open its socket")
        time.sleep(0.5)
        issued = subprocess.check_output(
            [args.cli, "token", "issue", "agt_e2e", "--ttl-s", "3600", "--label", "measurement"],
            env=home, cwd=root, text=True, timeout=10,
        )
        env = dict(
            AGENT_MEMORY_AGENT="agt_e2e",
            AGENT_MEMORY_SERVER="tls://" + address,
            AGENT_MEMORY_SERVER_PIN=(root / "pin.txt").read_text().strip(),
            AGENT_MEMORY_TOKEN=next(line for line in issued.splitlines() if line.startswith("amt_")),
        )
        rows = exercise(args.cli, root, env, args.schedule, args.trial)
        status = Path(f"/proc/{server.pid}/status").read_text().splitlines()
        peak = int(next(line.split()[1] for line in status if line.startswith("VmHWM:")))
        after = int(next(line.split()[1] for line in status if line.startswith("VmRSS:")))
        report = json.loads(
            subprocess.check_output([args.daemon, "status", "--format", "json"], env=home, cwd=root, timeout=10)
        )
        return dict(
            schedule=args.schedule, trial=args.trial, query_sha256=QUERY_HASHES[args.schedule],
            daemon_peak_kib=peak, daemon_rss_kib=after, metrics=report["data"].get("metrics"), rows=rows,
        )
    finally:
        server.terminate()
        try:
            server.wait(timeout=45)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()
            raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("store", "cli", "daemon", "model"):
        parser.add_argument("--" + name, type=lambda s: Path(s).resolve(strict=True), required=True)
    parser.add_argument("--schedule", choices=QUERY_HASHES, required=True)
    parser.add_argument("--trial", choices=(1, 2, 3), type=int, required=True)
    parser.add_argument("--size", type=int, default=100000, help="memories in --store")
    parser.add_argument("--config", type=lambda s: Path(s).resolve(strict=True), help="the daemon's config.toml")
    args = parser.parse_args()
    name = f"n{args.size}"
    marker = args.store / f"populated-{args.size}"
    if not marker.is_file() or marker.read_text() != "ok" or any(p.is_symlink() for p in args.store.rglob("*")):
        parser.error(f"--store must point to a stopped {name} benchmark fixture without symlinks")
    with tempfile.TemporaryDirectory() as work:
        root = Path(work) / name
        shutil.copytree(args.store, root)
        result = run(args, root)
    result["daemon_sha256"] = hashlib.sha256(args.daemon.read_bytes()).hexdigest()
    result["cli_sha256"] = hashlib.sha256(args.cli.read_bytes()).hexdigest()
    print(json.dumps(result))
    if not all(row["ok"] for row in result["rows"]):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
