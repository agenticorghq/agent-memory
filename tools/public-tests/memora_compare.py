"""Memora weekly, a branch next to main: the model-based eval for iterating on learning and recall.

    python3 -I tools/public-tests/memora_compare.py               # your working tree, 2 people
    python3 -I tools/public-tests/memora_compare.py --people 4    # adds 2 people, keeps what is done
    python3 -I tools/public-tests/memora_compare.py --branch <commit>

Prints three numbers for both, what was closed or merged, and how wrong.txt differs. It needs no network:
data and models are read from folders (see `--help`). Learning takes longer than one command may, so it stops
after `--minutes` and says so: run the same command until it prints the numbers.
It is for iterating; a release decision needs the full run of external-results/beam-and-memora.
"""

import argparse
import difflib
import hashlib
import os
import pathlib
import re
import shutil
import sqlite3
import subprocess
import sys
import tarfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]
# The first two show most of what changes; see external-results/beam-and-memora/README.md.
PEOPLE = ["content_writer", "creative_designer", "academic_researcher", "business_executive"]
MODELS = {
    "AGENT_MEMORY_MODEL_DIR": "granite-embedding-97m-multilingual-r2",
    "AGENT_MEMORY_VERIFIER_DIR": "verifier-v5-multilingual",
    "AGENT_MEMORY_DEEP_VERIFIER_DIR": "verifier-deep-v1",
    "AGENT_MEMORY_CURATOR_DIR": "curator-0.5b-v3-q8",
}
NUMBERS = [
    ("Documents written together: there in a default recall", r"^\| documents written together \| \d+ \| ([^|]+) \|", "{0}"),
    ("Outdated facts closed, of those learned", r"Of \d+ outdated facts (\d+) were learned .*? Of these, (\d+) were closed", "{1} of {0}"),
    ("Finished to-dos closed, of those learned", r"Of \d+ finished to-dos (\d+) were learned, and (\d+) of these", "{1} of {0}"),
]
HOW = ["closed", "ended in part", "merged as the same"]
SHOWN = 60


def run(args, **more):
    return subprocess.run([str(a) for a in args], check=True, **more)


def commit(ref):
    found = subprocess.run(["git", "rev-parse", "--verify", "-q", f"{ref}^{{commit}}"], cwd=ROOT, capture_output=True, text=True)
    return found.stdout.strip()[:12]


def build(source, target):
    print(f"Building {source} ...", file=sys.stderr, flush=True)
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    run(["cargo", "build", "--quiet", "--locked", "--release", "-p", "agent-memory-bench"], cwd=source, env=env)
    return target / "release" / "agent-memory-bench"


def build_commit(sha, side, work):
    """The bench of a commit. Each side has its own sources and target: cargo can't tell two copies apart."""
    kept = work / "bin" / sha
    if not kept.is_file():
        source, unpacked = work / f"src-{side}", work / f"src-{side}.commit"
        # Kept when a build was stopped, so that it goes on.
        if not unpacked.is_file() or unpacked.read_text() != sha:
            unpacked.unlink(missing_ok=True)
            shutil.rmtree(source, ignore_errors=True)
            source.mkdir(parents=True)
            archive = subprocess.Popen(["git", "archive", sha], cwd=ROOT, stdout=subprocess.PIPE)
            # -m: newer than what was built before, so that cargo builds these files again.
            run(["tar", "-xm", "-C", source], stdin=archive.stdout)
            if archive.wait():
                sys.exit(f"git archive {sha} failed")
            unpacked.write_text(sha)
        built = build(source, work / f"target-{side}")
        kept.parent.mkdir(exist_ok=True)
        shutil.copy2(built, kept.with_suffix(".part"))
        kept.with_suffix(".part").rename(kept)
    return kept


def models(folders, work):
    """A folder for each model: the one the environment names, else unpacked from its archive."""
    env = {}
    for variable, name in MODELS.items():
        if not os.environ.get(variable):
            out = work / "models" / name
            if not out.is_dir():
                archive = next((f / f"{name}.tar" for f in folders if (f / f"{name}.tar").is_file()), None)
                if archive is None:
                    sys.exit(f"{name}.tar is in none of {', '.join(map(str, folders))}: set {variable} or --models")
                part = out.with_suffix(".part")
                shutil.rmtree(part, ignore_errors=True)
                with tarfile.open(archive) as tar:
                    tar.extractall(part, filter="data")
                part.rename(out)
        env[variable] = os.environ.get(variable) or str(work / "models" / name)
    return env


def results(binary, env, work):
    """One folder for each build and set of models, so that nothing old is taken for new."""
    key = hashlib.sha256(binary.read_bytes())
    for folder in env.values():
        for f in sorted(pathlib.Path(folder).iterdir()):
            key.update(f"{f.name} {f.stat().st_size}\n".encode())
    return work / "results" / key.hexdigest()[:16]


def memories(out, people):
    """What learning closed or merged, with what replaced it, read from the stores."""
    all = []
    for person in people:
        for path in sorted((out / "stores" / f"weekly-{person}").rglob("*.db")):
            db = sqlite3.connect(path)
            if not db.execute("SELECT 1 FROM sqlite_master WHERE name = 'memories'").fetchone():
                db.close()
                continue
            rows = db.execute("SELECT rid, text, retired_reason, valid_to, time_bounded, supersedes_rid FROM memories ORDER BY rid").fetchall()
            text = {r[0]: r[1] for r in rows}
            newer, same = {}, {}
            # 4: supersedes, from the newer to the older. 5: same event, from the merged one to the one kept.
            for start, kind, end in db.execute("SELECT from_rid, type, to_rid FROM links WHERE type IN (4, 5)"):
                if kind == 4:
                    newer.setdefault(end, set()).add(start)
                else:
                    same.setdefault(start, set()).add(end)
            for rid, *_, old in rows:
                if old is not None:
                    newer.setdefault(old, set()).add(rid)
            db.close()
            for rid, said, retired, valid_to, bounded, _ in rows:
                if retired == "merged":
                    how, by = HOW[2], same.get(rid, ())
                elif rid in newer:
                    how, by = HOW[0] if valid_to is not None else HOW[1], newer[rid]
                elif valid_to is not None and not bounded:
                    how, by = HOW[0], ()
                else:
                    continue
                all.append((person, how, said, tuple(sorted(text[r] for r in by if r in text))))
    return all


def line(entry):
    person, how, old, newer = entry
    short = lambda t: t if len(t) <= 160 else t[:159] + "…"
    by = "".join(f"\n      now: {short(t)}" for t in newer)
    return f"  [{how}] {person}: {short(old)}{by}"


def listed(title, entries, rest):
    print(f"\n{title} ({len(entries)}):")
    for entry in entries[:SHOWN]:
        print(line(entry))
    if len(entries) > SHOWN:
        print(f"  … {len(entries) - SHOWN} more in {rest}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--branch", help="commit to measure (default: the working tree)")
    parser.add_argument("--base", help="commit to compare with (default: origin/main, else main)")
    parser.add_argument("--people", type=int, choices=[2, 4], default=2)
    parser.add_argument("--workers", type=int, default=4, help="people at once, about 1 GB and 2 cores each")
    parser.add_argument("--minutes", type=float, default=6, help="stop learning after this long; 0: never")
    parser.add_argument("--data", type=pathlib.Path, default="/opt/agent-memory-eval/memora", help="a checkout of geniesinc/Memora")
    parser.add_argument(
        "--models",
        type=pathlib.Path,
        action="append",
        help="folder with the model archives (default: /opt/agent-memory-models and /opt/agent-memory-eval)",
    )
    options = parser.parse_args()
    deadline = time.monotonic() + 60 * options.minutes if options.minutes else None

    target = pathlib.Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target").resolve()
    work = target / "memora-compare"
    work.mkdir(parents=True, exist_ok=True)
    base = commit(options.base) if options.base else commit("origin/main") or commit("main")
    branch = commit(options.branch) if options.branch else None
    if not base or (options.branch and not branch):
        sys.exit("no such commit: name it with --base or --branch")
    env = models(options.models or [pathlib.Path("/opt/agent-memory-models"), pathlib.Path("/opt/agent-memory-eval")], work)

    people = PEOPLE[: options.people]
    data = work / "data" / str(options.people)
    (data / "data" / "weekly").mkdir(parents=True, exist_ok=True)
    for person in people:
        source = options.data.resolve() / "data" / "weekly" / person
        if not source.is_dir():
            sys.exit(f"no Memora data in {source}: see --data")
        link = data / "data" / "weekly" / person
        link.unlink(missing_ok=True)
        link.symlink_to(source)

    builds = {
        "main": build_commit(base, "base", work),
        "branch": build_commit(branch, "branch", work) if branch else build(ROOT, target),
    }
    outs = {side: results(binary, env, work) for side, binary in builds.items()}

    def bench(binary, out, workers):
        args = [str(binary), "memora", "--data", str(data), "--out", str(out), "--workers", str(workers)]
        if deadline:
            usage = subprocess.run([str(binary), "memora"], capture_output=True, text=True)
            if "--stop-after" in usage.stdout + usage.stderr:
                args += ["--stop-after", str(max(int(deadline - time.monotonic()), 1))]
            else:
                print(f"{binary.name} can't stop and go on: give this command hours, not minutes", file=sys.stderr)
        return subprocess.Popen(args, env=dict(os.environ, **env), stdout=subprocess.DEVNULL)

    def done(out):
        return all((out / f"weekly-{person}.json").is_file() for person in people)

    # One run for each folder: a branch that builds the same as main has nothing of its own to learn.
    to_do = {outs[side]: builds[side] for side in builds if not done(outs[side])}
    if to_do:
        print(f"Learning, {' and '.join(s for s in builds if outs[s] in to_do)} ...", file=sys.stderr, flush=True)
        running = [bench(binary, out, max(options.workers // len(to_do), 1)) for out, binary in to_do.items()]
        if any([r.wait() for r in running]):
            sys.exit("the bench failed, see above")
        if not all(done(out) for out in to_do):
            print("Not done yet: run the same command again, it goes on from here.")
            return
    # Both are counted by the branch, so that a change in counting is not taken for a change in memory.
    for out in outs.values():
        if bench(builds["branch"], out, options.workers).wait():
            sys.exit("the bench failed, see above")

    reports = {side: (out / "report.md").read_text() for side, out in outs.items()}
    lists = {side: memories(out, people) for side, out in outs.items()}
    print(f"Memora weekly, {len(people)} people: main is {base}, branch is {branch or 'the working tree'}\n")
    print("| | main | branch |\n| --- | ---: | ---: |")
    for title, pattern, shape in NUMBERS:
        found = [re.search(pattern, reports[side], re.M) for side in builds]
        cells = [shape.format(*(g.strip() for g in f.groups())) if f else "–" for f in found]
        print(f"| {title} | {cells[0]} | {cells[1]} |")
    for how in HOW:
        print(f"| Memories {how} | " + " | ".join(str(sum(e[1] == how for e in lists[side])) for side in builds) + " |")

    for side, out in outs.items():
        (out / "memories.txt").write_text("".join(line(e) + "\n" for e in lists[side]))
    everything = outs["branch"] / "memories.txt"
    listed("Closed or merged by the branch only", [e for e in lists["branch"] if e not in lists["main"]], everything)
    listed("Closed or merged by main only", [e for e in lists["main"] if e not in lists["branch"]], outs["main"] / "memories.txt")

    wrong = [(outs[side] / "wrong.txt").read_text().splitlines() for side in builds]
    diff = list(difflib.unified_diff(*wrong, "main/wrong.txt", "branch/wrong.txt", lineterm="", n=1))
    (outs["branch"] / "wrong.diff").write_text("".join(d + "\n" for d in diff))
    print(f"\nwrong.txt, main → branch ({len(diff)} lines of diff):")
    print("\n".join(diff[: 3 * SHOWN]))
    if len(diff) > 3 * SHOWN:
        print(f"… all of it in {outs['branch'] / 'wrong.diff'}")
    for side, out in outs.items():
        print(f"\n{side}: {out} (report.md, wrong.txt, memories.txt: everything it closed or merged)")


if __name__ == "__main__":
    main()
