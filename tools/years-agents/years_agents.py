"""Real agents answer the questions of `agent-memory-bench years`, and each lost answer gets a cause.

  setup RUN QUESTIONS SERVER STORE PORT   the questions of one age (`agent-memory-bench years-questions AGE SEED`) for live.py
  said QUESTIONS STORE N                  adds up to N questions about what only the assistant said: why a ticket was closed
  tasks RUN PER                           which agent gets which questions, mixed
  save RUN TASK                           (an agent) the answer on stdin
  judge TAG SEED RUN...                   mixes the answers of some runs for the graders
  batch TAG B                             (a grader) prints a batch
  label TAG GRADER B                      (a grader) labels for all of batch B on stdin
  score TAG GRADER...                     right answers by kind of question, and items without a label
  dispute TAG A B NEW                     the items that two graders judged differently, as batches of a new tag for the grader "third"
  settle TAG A B NEW                      the labels that both gave, and else the third one, as the labels of the grader "final"
  causes TAG GRADER                       where each lost answer was lost, and what agents make of an old and a right value together

Needs RA_WORK. `live.py` of tools/public-tests/answers starts the servers (`up`, `down`) and passes the calls on. A life takes place from 2027 on,
so the servers need the clock of its last day: LD_PRELOAD the library made of clock.c, with CLOCK_SHIFT in seconds. README.md has every step.
"""
import collections
import datetime
import json
import os
import pathlib
import random
import re
import sqlite3
import sys

WORK = pathlib.Path(os.environ["RA_WORK"])
LABELS = ("right", "old", "both", "unknown", "wrong")
PER_BATCH = 40
T0, DAY = 1_799_020_800_000, 86_400_000  # the first day of a life, as in years/world.rs


def load(path):
    return json.loads(path.read_text())


def prompt(q):
    when = f" It is about how it was on {q['about']}, not about today." if q["about"] else ""
    return (f"Today is {q['today']}, late in the evening. In the middle of your work you need to know this:\n\n{q['question']}\n\n"
            f"\"I\" and \"me\" in the question are you, the assistant.{when}")


def setup(run, questions, server, store, port):
    asked = json.loads(pathlib.Path(questions).read_text())
    store = pathlib.Path(store)
    tasks, about = {}, {}
    for i, q in enumerate(asked):
        tasks[f"{i:04d}"], about[f"{i:04d}"] = {"store": store.name, "prompt": prompt(q)}, q
    for folder in (WORK / "live" / run, WORK / "in" / run, WORK / "out" / run):
        folder.mkdir(parents=True, exist_ok=True)
    (WORK / "live" / run / "live.json").write_text(json.dumps({"server": server, "stores": {store.name: {"from": str(store), "port": int(port)}}, "tasks": tasks}))
    (WORK / "in" / run / "about.json").write_text(json.dumps(about))
    print(len(tasks), collections.Counter(q["group"] for q in asked))


def database(store):
    return sqlite3.connect(f"file:{next(pathlib.Path(store).glob('agents/*/memory.db'))}?mode=ro", uri=True)


def said(questions, store, n):
    """Tickets that occur in one answer of the assistant, in the question before it, and nowhere else."""
    path, db = pathlib.Path(questions), database(store)
    asked = json.loads(path.read_text())
    texts = [t for (t,) in db.execute("SELECT text FROM memories UNION ALL SELECT text FROM episode_messages")]
    times = collections.Counter(x for t in texts for x in re.findall(r"icket (\d+)", t))
    found = []
    for text, at in db.execute("SELECT m.text, e.occurred_at FROM episode_messages m JOIN episodes e ON e.rid = m.episode_rid WHERE m.role = 'assistant' ORDER BY 2"):
        hit = re.search(r"Ticket (\d+) is closed\. It was (.+?) after all\.", text)
        if hit and times[hit[1]] == 2:
            found.append({
                "id": f"ticket {hit[1]}", "group": "assistant", "question": f"What was the cause of ticket {hit[1]}?", "subject": None, "today": asked[0]["today"], "about": None,
                "of": max(q["of"] for q in asked), "truth": {"is": hit[2]},
                "told": [{"day": (at - T0) // DAY, "date": f"{datetime.datetime.fromtimestamp(at / 1000, datetime.UTC):%-d %B %Y}", "text": hit[0], "value": hit[2], "way": "by the assistant", "door": "conversation", "until": None}],
            })
    n = min(int(n), len(found))
    chosen = [found[i * len(found) // n] for i in range(n)]
    path.write_text(json.dumps([q for q in asked if q["group"] != "assistant"] + chosen, indent=1))
    print(n, "of", len(found))


def tasks(run, per):
    about = load(WORK / "in" / run / "about.json")
    kinds = sorted(about, key=lambda t: (about[t]["group"], t))
    count = -(-len(kinds) // int(per))
    for i in range(count):
        mine = kinds[i::count]
        random.Random(i).shuffle(mine)
        print(i, " ".join(mine))


def save(run, task):
    if task not in load(WORK / "in" / run / "about.json"):
        sys.exit(f"no task {task}")
    text = sys.stdin.read().strip()
    if not text:
        sys.exit("empty")
    (WORK / "out" / run / f"{task}.txt").write_text(text + "\n")
    print("saved", task)


def right(q):
    t = q["truth"]
    return (t["list"] if "list" in t else t["is"] if "is" in t else "it has ended, there is no value any more (that it isn't known is right too)" if "ended" in t
            else "two people disagree: " + " / ".join(t["disputed"]) + " (both have to be there; what was told before, with its day, may be there, too)" if "disputed" in t else "nobody ever told this, so only that it isn't known is right")


def judge(tag, seed, *runs):
    items = []
    for run in runs:
        about = load(WORK / "in" / run / "about.json")
        items += [(run, p.stem, about[p.stem], p.read_text().strip()) for p in sorted((WORK / "out" / run).glob("*.txt"))]
    random.Random(int(seed)).shuffle(items)
    folder = WORK / "g" / tag
    folder.mkdir(parents=True)
    key = {}
    for b in range(0, len(items), PER_BATCH):
        page = []
        for i, (run, task, q, answer) in enumerate(items[b:b + PER_BATCH], b):
            key[f"{i:03d}"] = [run, task]
            told = "".join(f"\n  - {t['date']}: {t['text']}" + (f" (holds until {t['until']})" if t["until"] else "") for t in q["told"])
            day = f"asked on {q['today']}" + (f" about {q['about']}" if q["about"] else "")
            page.append(f"### {i:03d}\nQuestion ({day}): {q['question']}\nRight: {right(q)}\nTold:{told or ' nothing'}\nAnswer: {answer}\n")
        (folder / f"{b // PER_BATCH}.txt").write_text("\n".join(page))
    (folder / "key.json").write_text(json.dumps(key))
    print(len(items), "items in batches 0 to", (len(items) - 1) // PER_BATCH)


def batch(tag, b):
    print((WORK / "g" / tag / f"{int(b)}.txt").read_text())


def label(tag, grader, b):
    batch, good = re.findall(r"(?m)^### (\d{3})$", (WORK / "g" / tag / f"{int(b)}.txt").read_text()), []
    for line in filter(str.strip, sys.stdin):
        n, what = line.split()
        if n not in batch or what not in LABELS:
            sys.exit(f"not understood, or not in batch {b}, nothing saved: {line}")
        good.append(f"{n} {what}\n")
    if missing := set(batch) - {line[:3] for line in good}:
        sys.exit(f"nothing saved, without a label: {sorted(missing)}")
    (WORK / "labels").mkdir(exist_ok=True)
    with open(WORK / "labels" / f"{tag}_{grader}.txt", "a") as f:
        f.writelines(good)
    print("saved", len(good), "lines")


def labels(tag, grader):
    return dict(line.split() for line in open(WORK / "labels" / f"{tag}_{grader}.txt"))


def score(tag, *graders):
    key = load(WORK / "g" / tag / "key.json")
    given = [labels(tag, g) for g in graders]
    print("without a label:", [sorted(set(key) - set(g)) for g in given])
    for run in sorted({r for r, _ in key.values()}):
        about, kinds = load(WORK / "in" / run / "about.json"), collections.defaultdict(list)
        for n, (r, task) in key.items():
            if r == run:
                kinds[about[task]["group"]].append([g.get(n) for g in given])
        told = [x for k, v in kinds.items() if k != "untold" for x in v]
        print(run, "told:", *(f"{sum(x[i] == 'right' for x in told)} of {len(told)}" for i in range(len(graders))),
              *(collections.Counter(x[i] for x in told) for i in range(len(graders))))
        for k, v in sorted(kinds.items()):
            print(f"  {k:14}", *(f"{sum(x[i] == 'right' for x in v)} of {len(v)}" for i in range(len(graders))), collections.Counter(x[0] for x in v if x[0] != "right"))


def dispute(tag, a, b, new):
    """The items that two graders judged differently, as a tag of its own."""
    a, b, items = labels(tag, a), labels(tag, b), {}
    for page in sorted((WORK / "g" / tag).glob("*.txt")):
        items |= {i[4:7]: i for i in re.split(r"(?m)^(?=### \d{3}$)", page.read_text()) if i}
    key = load(WORK / "g" / tag / "key.json")
    differ = [n for n in sorted(key) if a.get(n) != b.get(n)]
    folder = WORK / "g" / new
    folder.mkdir(parents=True)
    for i in range(0, len(differ), PER_BATCH):
        (folder / f"{i // PER_BATCH}.txt").write_text("\n".join(items[n] for n in differ[i:i + PER_BATCH]))
    (folder / "key.json").write_text(json.dumps({n: key[n] for n in differ}))
    print(len(differ), "items in batches 0 to", (len(differ) - 1) // PER_BATCH)


def settle(tag, a, b, new):
    one, two, last = labels(tag, a), labels(tag, b), labels(new, "third")
    lines = [f"{n} {one[n] if one[n] == two[n] else last[n]}\n" for n in sorted(load(WORK / "g" / tag / "key.json"))]
    (WORK / "labels" / f"{tag}_final.txt").write_text("".join(lines))


def holds(q):
    """What was told that is right for the question, and what was right at another time."""
    t, good, old = q["truth"], [], []
    values = [t["is"]] if "is" in t else t.get("disputed", [None])
    for x in q["told"]:
        over = x["until"] and x["day"] <= q["of"] and x["value"] not in values
        (good if x["value"] in values and x["day"] <= q["of"] else [] if over or x["day"] > q["of"] else old).append(x)
    return good, old


def since(q, good):
    """The tellings since when it is as it is now, without a break."""
    now = [x for x in q["told"] if x["day"] <= q["of"] and (x in good or not x["until"])]
    broken = max((i for i, x in enumerate(now) if x not in good), default=-1)
    return now[broken + 1:]


def says(text, telling, q):
    text = text.replace("\n", " ")
    return telling["text"].rstrip(".") in text or (q["group"] == "instructions" and telling["value"] and telling["value"].rstrip(".") in text)


def causes(tag, grader):
    key, given = load(WORK / "g" / tag / "key.json"), labels(tag, grader)
    for run in sorted({r for r, _ in key.values()}):
        about, live = load(WORK / "in" / run / "about.json"), load(WORK / "live" / run / "live.json")
        (store,) = live["stores"].values()
        rows = database(store["from"]).execute("SELECT ref, text, valid_from, valid_to, retired_at, recorded_at FROM memories").fetchall()
        texts, together, lost, out = collections.defaultdict(list), collections.defaultdict(collections.Counter), collections.defaultdict(collections.Counter), []
        mixed = set()
        for line in open(WORK / "live" / run / "texts.jsonl"):
            task, tool, args, text = json.loads(line)
            texts[task].append((tool, args, text))
        for n, (r, task) in sorted(key.items(), key=lambda x: x[1]):
            if r != run:
                continue
            q, verdict = about[task], given[n]
            good, old = holds(q)
            end = T0 + (q["of"] + 1) * DAY - 1
            lines = [line for *_, text in texts[task] for line in text.splitlines()]
            memory, spoken = [line for line in lines if line.startswith("- m-")], [line for line in lines if not line.startswith("- m-")]
            unmarked = [re.sub(r"\[over since [^]]*\]", "", line) for line in spoken]
            kept = [x for x in rows if any(says(x[1], t, q) for t in good)]
            held = [x for x in kept if x[2] <= end and (x[3] is None or x[3] > end) and (x[4] is None or x[4] > end)]
            stale = [x for x in rows if any(says(x[1], t, q) for t in old) and x[2] <= end and (x[3] is None or x[3] > end) and (x[4] is None or x[4] > end)]
            days = {t["day"] for t in since(q, good)}
            learned = [x for x in kept if (x[5] - T0) // DAY in days]
            first_day = held and stale and max(x[2] for x in held) < max(x[2] for x in stale)
            came = {(k, w): any(says(line, t, q) for line in where for t in what)
                    for k, w, where, what in (("right", "memory", memory, good), ("right", "excerpt", spoken, good), ("old", "memory", memory, old), ("old", "excerpt", unmarked, old))}
            right_came, old_came = came["right", "memory"] or came["right", "excerpt"], came["old", "memory"] or came["old", "excerpt"]
            if not {"untold", "list"} & set(q["truth"]):
                name = {(1, 1): "right and old", (1, 0): "only right", (0, 1): "only old", (0, 0): "neither"}[right_came, old_came]
                together[name + (" (old one only in an excerpt)" if old_came and not came["old", "memory"] else "")][verdict] += 1
                mixed |= {task} if right_came and old_came else set()
            if verdict == "right":
                continue
            last = texts[task][-1][2].rstrip().splitlines()[-1] if texts[task] else ""
            cause = ("made up" if "untold" in q["truth"] else "several facts: read it" if "list" in q["truth"] else "one side of a dispute is missing" if q["group"] == "disputed"
                     else "ended by mistake" if learned and not held else "never learned" if not held else "told again, but kept under its first day" if first_day
                     else "there, but memory says that nothing answers" if not right_came and last.startswith("NO MEMORY") else "there, but another one in front" if not right_came
                     else "old and right came, left open" if old_came and verdict == "both" else "old and right came, old believed" if old_came else "misread")
            lost[cause][q["group"]] += 1
            out.append({"run": run, "task": task, "label": verdict, "cause": cause, "stale": [x[0] for x in stale], "held": [x[0] for x in held], "kept": [x[0] for x in kept],
                        "recalls": [[tool, args, text.rstrip().splitlines()[-1][:160]] for tool, args, text in texts[task]], "right": right(q), "question": q["question"], "about": q["about"],
                        "group": q["group"], "answer": (WORK / "out" / run / f"{task}.txt").read_text().strip(), "good": [t["text"] for t in good], "old": [t["text"] for t in old]})
        (WORK / "g" / tag / f"together-{run}.json").write_text(json.dumps([about[t] for t in sorted(mixed)], indent=1))
        print(run)
        for name, counts in (("What came back", together), ("Lost", lost)):
            print(" ", name)
            for k, v in sorted(counts.items(), key=lambda x: -sum(x[1].values())):
                print(f"    {k:48}{sum(v.values()):4}", dict(v.most_common()))
        (WORK / "g" / tag / f"lost-{run}.json").write_text(json.dumps(out, indent=1))


if __name__ == "__main__":
    todo = {f.__name__: f for f in (setup, said, tasks, save, judge, batch, label, dispute, settle, score, causes)}
    if len(sys.argv) < 3 or sys.argv[1] not in todo:
        sys.exit(__doc__)
    todo[sys.argv[1]](*sys.argv[2:])
