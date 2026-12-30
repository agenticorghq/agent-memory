"""Right answers on LongMemEval, BEAM and Memora: prompts for a reader, blind batches for a grader, scores.

No model is called here. Agents of a coding tool read and grade with `show`, `save` and `label` (reader.md, grader.md).
How it was used and what came out: crates/agent-memory-testkit/external-results/right-answers/README.md.

  prompts lme <run> <rankings_hybrid_turn.jsonl> <ids file> [<packing>]   packing: see lme_i1_pack.py, D3c:12000 by default,
                                        or `plain`: the messages as a recall returns them, without dates and replies,
                                        or `dated`: the same with the day of each message before it,
                                        or `text`: the text of the recall itself, from the per_question.jsonl next to the rankings
  prompts beam <run> <folder of 100K-<n>.json> <way of asking, from 0> <first-last chat>
  prompts memora <run> <folder with the answers> <way of asking>
  dated <run> <new run> <folder of stores> <name of a store>   a trial: the same prompts with the day before each memory. `100K-{}` or `*{}*`
  again <run> <large run>               the agent of <run> may ask once more (reader-again.md) and then gets the memories of <large run>
  whole                                 the BEAM chats and their questions, for a reader without a memory
  rules lme|beam|memora                 the test's own rules for its grader, for the file RULES of grader.md
  tasks <run> <per reader>              which prompts go to which reader: kinds mixed, those of one chat or person spread over the readers
  more <run> <task> <page>              the second recall of `again`, and notes that it was asked for
  show <run> <task> <page> | show whole <chat> <page or q>
  save <run> <task> < answer | save whole <chat> < answers
  judge <tag> <seed> <per batch> <run>...
  label <tag> <grader> < lines
  score <tag> <grader> [<file with one task per line, to count only those>]   saves the points of all, never of only some

Folders come from the environment: RA_WORK (prompts, answers, grades), LME (a copy of spikes/lme-baseline with its data),
BEAM_DATA (chats/100K of the repository of BEAM), BEAM_CODE (its folder src, for prompts.py), MEMORA (the repository of Memora).
Needs scipy for BEAM's order of events. <ids file>: one id per line or with commas between; more columns after a tab are ignored.
BEAM is CC BY-SA: its texts and prompts are read from there and never copied into this repository.
"""

import collections
import json
import os
import pathlib
import random
import re
import sys

sys.dont_write_bytecode = True
PAGE = 27_000  # characters: a coding tool cuts longer output
env = lambda name: pathlib.Path(os.environ[name])
WORK = env("RA_WORK")
load = lambda path: json.loads(pathlib.Path(path).read_text())


def between(text, start, end='"""'):
    at = text.index(start) + len(start)
    return text[at:text.index(end, at)]


def write(run, task, text, about):
    folder = WORK / "in" / run
    folder.mkdir(parents=True, exist_ok=True)
    (folder / f"{task}.txt").write_text(text)
    about[task]["run"] = run


def finish(run, about, contexts):
    (WORK / "in" / run / "about.json").write_text(json.dumps(about))
    (WORK / "in" / run / "recalled.json").write_text(json.dumps(dict(zip(about, contexts))))
    sizes = sorted(len(c) // 4 for c in contexts)
    print(run, len(sizes), "prompts, tokens of context: median", sizes[len(sizes) // 2], "mean", sum(sizes) // len(sizes), "largest", sizes[-1])


# --- LongMemEval ---------------------------------------------------------------------------------------------------

def lme():
    root = pathlib.Path(__file__).resolve().parents[3]
    sys.path[:0] = [str(root / "crates/agent-memory-testkit/tools"), str(env("LME") / "py")]
    import common, lme_i1_pack, make_batches, templates
    return common, make_batches, templates, lme_i1_pack


def prompts_lme(run, ranking, ids, spec="D3c:12000"):
    C, MB, T, P = lme()
    all_questions = {q["question_id"]: q for q in C.load_json(C.RAW / C.FILES["s"][0])}
    ranked = {r["question_id"]: r["ranked"] for r in map(json.loads, open(ranking))}
    about, contexts = {}, []
    if spec == "text":
        texts = {r["question_id"]: next(c["result"]["text"] for c in r["conditions"] if c["condition"] == "hybrid") for r in map(json.loads, open(pathlib.Path(ranking).with_name("per_question.jsonl")))}
    for i, name in enumerate(sorted(re.findall(r"(?:^|(?<=,))[\w-]+", pathlib.Path(ids).read_text(), re.M))):
        q = all_questions[name]
        if spec == "text":
            text, info = texts[name], {"included": ranked[name]}
        elif spec in ("plain", "dated"):
            said = {c: (day[:10].replace("/", "-") + ": " if spec == "dated" else "") + x[n - 1]["content"]
                    for s, x, day in zip(q["haystack_session_ids"], q["haystack_sessions"], q["haystack_dates"]) for n, c in C.official_turn_ids(s, x)}
            info = {"included": ranked[name]}
            text = "\n".join(f"- {said[c]}" for c in ranked[name])
        else:
            items, info = P.pack(C, MB, T, q, ranked[name], P.parse(spec))
            text = MB.history(items)
        gold = {c for s, x in zip(q["haystack_session_ids"], q["haystack_sessions"]) for _, c in C.official_turn_ids(s, x) if "answer" in c}
        about[f"{i:03d}"] = {"test": "lme", "id": name, "kind": q["question_type"], "absent": C.is_abs(name),
                             "complete": gold <= set(info["included"]) if gold and not C.is_abs(name) else None}
        contexts.append(text)
        write(run, f"{i:03d}", T.reader_prompt(text, q["question_date"], q["question"]), about)
    finish(run, about, contexts)


# --- BEAM ----------------------------------------------------------------------------------------------------------

def beam_questions(chat):
    asked = load(env("BEAM_DATA") / str(chat) / "probing_questions/probing_questions.json")
    return [(kind, q) for kind in sorted(asked) for q in asked[kind]]


def prompts_beam(run, folder, way, chats):
    template = between((env("BEAM_CODE") / "prompts.py").read_text(), 'answer_generation_for_rag = """')
    first, last = map(int, chats.split("-"))
    about, contexts = {}, []
    for chat in range(first, last + 1):
        answers = {a["question"]: a["found"][int(way)] for a in load(pathlib.Path(folder) / f"100K-{chat}.json")["answers"]}
        for i, (kind, q) in enumerate(beam_questions(chat)):
            text = answers[q["question"]]["text"]  # a KeyError here: the answers are from a bench before 30 December 2026
            about[f"{chat:02d}{i:02d}"] = {"test": "beam", "kind": kind, "whose": chat}
            contexts.append(text)
            write(run, f"{chat:02d}{i:02d}", template.replace("<context>", text).replace("<question>", q["question"]), about)
    finish(run, about, contexts)


def whole():
    folder = WORK / "in" / "whole"
    folder.mkdir(parents=True, exist_ok=True)
    about = {}
    for path in sorted(env("BEAM_DATA").iterdir(), key=lambda p: int(p.name)):
        chat, said = int(path.name), []

        def walk(x):
            if isinstance(x, dict) and "role" in x and "content" in x:
                said.append((f"[{x['time_anchor']}] " if x.get("time_anchor") else "") + f"{x['role']}: {x['content']}")
            else:
                for v in x.values() if isinstance(x, dict) else x if isinstance(x, list) else []:
                    walk(v)
        walk(load(path / "chat.json"))
        questions = beam_questions(chat)
        about |= {f"{chat:02d}{i:02d}": {"test": "beam", "kind": k, "whose": chat} for i, (k, _) in enumerate(questions)}
        (folder / f"{chat:02d}.chat").write_text("\n\n".join(said))
        (folder / f"{chat:02d}.questions").write_text("\n".join(f"Q{chat:02d}{i:02d}: {q['question']}" for i, (_, q) in enumerate(questions)))
    (folder / "about.json").write_text(json.dumps(about))


# --- Memora --------------------------------------------------------------------------------------------------------

def memora_questions():
    for i, folder in enumerate(sorted((env("MEMORA") / "data/weekly").iterdir())):
        asked = load(next(folder.glob("evaluation_questions_*.json")))["questions"]
        for j, (task, q) in enumerate((t, q) for t in sorted(asked) for q in asked[t]):
            yield f"{i:02d}{j:02d}", folder.name, task, q


def prompts_memora(run, folder, way):
    code = (env("MEMORA") / "evals/agent_eval/memory_to_answer.py").read_text()
    template = between(code, 'system_prompt = f"""') + "\n\n" + between(code, 'user_prompt = f"""')
    answers, about, contexts = {}, {}, []
    for task, person, kind, q in memora_questions():
        if person not in answers:
            answers[person] = {a["question"]: a["found"][int(way)] for a in load(next(pathlib.Path(folder).glob(f"*{person}*.json")))["answers"]}
        text = answers[person][q["question"]]["text"]
        about[task] = {"test": "memora", "kind": kind, "whose": person}
        contexts.append(text)
        write(run, task, template.replace("{question}", q["question"]).replace("{memory_text}", text), about)
    finish(run, about, contexts)


def dated(run, new, stores, store):
    """What if the text said when each memory was told? The day is read from the stores, for lines that have none."""
    import datetime
    import sqlite3
    about, days, contexts, lines, unknown = load(WORK / "in" / run / "about.json"), {}, [], 0, 0
    for task, a in about.items():
        if a["whose"] not in days:
            days[a["whose"]] = found = {}
            for path in pathlib.Path(stores).glob(store.format(a["whose"]) + "/agents/**/*.db"):
                try:
                    for ref, at in sqlite3.connect(f"file:{path}?mode=ro", uri=True).execute("select ref, valid_from from memories"):
                        found[ref] = datetime.datetime.fromtimestamp(at / 1000, datetime.timezone.utc).strftime("%Y-%m-%d")
                except sqlite3.OperationalError:
                    pass  # not a store of memories

        def day(m, known=days[a["whose"]]):
            nonlocal lines, unknown
            lines, unknown = lines + 1, unknown + (m[1] not in known)
            return f"- {m[1]} {known[m[1]]}: " if m[1] in known else m[0]
        contexts.append(re.sub(r"^- (m-\w+) (?=\S)(?![A-Z][a-z]{2} \d\d?(?:, \d{4})?: )", day, (WORK / "in" / run / f"{task}.txt").read_text(), flags=re.M))
        write(new, task, contexts[-1], about)
    finish(new, about, contexts)
    print(lines, "memories,", unknown, "without a known day")


# --- For the agents that read and grade ----------------------------------------------------------------------------

def tasks(run, per):
    about = load(WORK / "in" / run / "about.json")
    groups = collections.defaultdict(list)
    for t, a in sorted(about.items()):
        groups[a.get("whose", t)].append(t)
    # Never two questions of one chat or person for the same reader: agents reuse what they read for the first one
    count = max([-(-len(about) // int(per)), *map(len, groups.values())])
    readers = [[] for _ in range(count)]
    for g in groups.values():
        random.Random(g[0]).shuffle(g)  # else reader n gets question n of every chat, all of one kind
    for i, t in enumerate(t for g in groups.values() for t in g):
        readers[i % count].append(t)
    for i, r in enumerate(readers):
        print(i, " ".join(r))


def show(run, task, page):
    if run == "whole" and page == "q":
        print((WORK / f"in/whole/{task}.questions").read_text())
        return
    text = (WORK / "in" / run / (f"{task}.chat" if run == "whole" else f"{task}.txt")).read_text()
    pages, page = -(-len(text) // PAGE), int(page)
    print(f"[task {task} page {page} of {pages}]\n{text[(page - 1) * PAGE:page * PAGE]}\n[end of page {page} of {pages}]")


def again(run, large):
    (WORK / "in" / run / "again.json").write_text(json.dumps(load(WORK / "in" / large / "recalled.json")))


def more(run, task, page):
    asked = WORK / "asked" / run
    asked.mkdir(parents=True, exist_ok=True)
    (asked / task).touch()
    text, page = load(WORK / "in" / run / "again.json")[task], int(page)
    pages = -(-len(text) // PAGE)
    if not text:
        return print("[nothing came back]")
    print(f"[second recall for task {task}, page {page} of {pages}]\n{text[(page - 1) * PAGE:page * PAGE]}\n[end of page {page} of {pages}]")


def save(run, task):
    text, folder = sys.stdin.read().strip(), WORK / "out" / run
    folder.mkdir(parents=True, exist_ok=True)
    known = load(WORK / "in" / run / "about.json")
    if run == "whole":
        parts = {m[1]: m[2].strip() for m in re.finditer(r"^=== Q(\d{4}) ===\n(.*?)(?=^=== Q\d{4} ===|\Z)", text, re.S | re.M)}
        parts = {t: a for t, a in parts.items() if t in known and t[:2] == task and a}
    else:
        parts = {task: text} if task in known and text else {}
    for t, a in parts.items():
        (folder / f"{t}.txt").write_text(a)
    print("saved", len(parts) if run == "whole" else task if parts else "nothing: wrong task or empty answer")


def judge(tag, seed, per, *runs):
    items, memora = [], {t: q for t, _, _, q in memora_questions()} if "MEMORA" in os.environ else {}
    for run in runs:
        about = load(WORK / "in" / run / "about.json")
        for path in sorted((WORK / "out" / run).glob("*.txt")):
            items.append((run, path.stem, about[path.stem], path.read_text().strip()))
    if any(a["test"] == "lme" for _, _, a, _ in items):
        C, _, T, _ = lme()
        lme_all = {q["question_id"]: q for q in C.load_json(C.RAW / C.FILES["s"][0])}
    random.Random(int(seed)).shuffle(items)
    folder = WORK / "g" / tag
    folder.mkdir(parents=True)
    key, batch, size, count = {}, 0, 0, 0
    for i, (run, task, a, answer) in enumerate(items):
        n, k = f"{i:03d}", {"run": run, "task": task, **a}
        if a["test"] == "lme":
            q = lme_all[a["id"]]
            body = T.judge_prompt(q["question_type"], q["question"], q["answer"], answer, a["absent"]) + "\n"
            k |= {"values": 1, "scale": "yes no"}
        else:
            lines = answer.split("\n")
            if a["test"] == "beam":
                criteria, k["scale"] = beam_questions(a["whose"])[int(task[2:])][1]["rubric"], "0 0.5 1"
            else:
                checks = memora[task]["evaluation"]["evaluation_questions"]
                criteria, k["scale"] = [c["evaluation_question"] for c in checks], "yes no"
                k["expected"] = [[c["evaluation_type"], c["expected_answer"].lower()] for c in checks]
            k["values"] = len(criteria)
            if a["kind"] == "event_ordering":
                k["at"], k["all"] = [j for j, l in enumerate(lines) if l.strip()], len(lines)
                answer = "\n".join(f"[line {x + 1}] {lines[j]}" for x, j in enumerate(k["at"]))
            body = f"RESPONSE TO EVALUATE:\n<<<\n{answer}\n>>>\nEach on its own:\n" + "\n".join(f"({x + 1}) {c}" for x, c in enumerate(criteria)) + "\n"
        text = f"===== ITEM {n} =====\n{body}Expected: \"{n}\" and {k['values']} of: {k['scale']}\n"
        if "at" in k:
            text += f"This is an ORDER item. Also expected: \"{n} order\" and {len(k['at'])} entries, one for each line\n"
        if count and (size + len(text) > PAGE or count >= int(per)):
            batch, size, count = batch + 1, 0, 0
        with open(folder / f"batch_{batch}.txt", "a") as out:
            out.write(text + "\n")
        size, count, key[n] = size + len(text), count + 1, k
    (folder / "key.json").write_text(json.dumps(key))
    print(len(items), "items in batches 0 to", batch)


def rules(test):
    if test == "lme":
        print("Each item is one complete prompt of the test with its own rule, and asks whether the model response is correct. Answer yes or no for each item, by the rule in that item alone.")
    elif test == "beam":
        print(between((env("BEAM_CODE") / "prompts.py").read_text(), 'unified_llm_judge_base_prompt = """', "## OUTPUT FORMAT").strip())
    else:
        said = between((env("MEMORA") / "evals/agent_eval/memory_to_answer.py").read_text(), 'system_prompt = """You are an expert evaluator')
        print("You are an expert evaluator" + re.sub(r"You must provide your answer in the following JSON format:\n\{.*?\n\}\n\n", "", said, flags=re.S))
        print("\nEach check is one EVALUATION QUESTION about the AI RESPONSE TO EVALUATE. Answer yes or no.")


def label(tag, grader):
    key, saved = load(WORK / "g" / tag / "key.json"), 0
    (WORK / "labels").mkdir(exist_ok=True)
    with open(WORK / "labels" / f"{tag}_{grader}.txt", "a") as out:
        for line in filter(str.strip, sys.stdin):
            n, *values = line.lower().split()
            k, order = key.get(n), values[:1] == ["order"]
            values = values[order:]
            if k and order and "at" in k:
                right = len(values) == len(k["at"]) and all(v == "-" or v.isdigit() and 1 <= int(v) <= k["values"] for v in values)
                want = f"{len(k['at'])} entries, each the number of a criterion or -"
            elif k and not order:
                values = [v[:-2] if v in ("0.0", "1.0") else v for v in values]
                right = len(values) == k["values"] and all(v in k["scale"].split() for v in values)
                want = f"{k['values']} of: {k['scale']}"
            else:
                right, want = False, "the number of an item first"
            if right:
                out.write(" ".join([n, "order" if order else "values", *values]) + "\n")
                saved += 1
            else:
                print("REJECTED, send it again:", line.strip()[:60], "| expected", want)
    print("saved", saved, "lines")


# --- Scores --------------------------------------------------------------------------------------------------------

def order_score(k, entries):
    """BEAM's `tau_norm` (compute_metrics.py): the answer is cut at line breaks, and lines without a match share the last rank."""
    from scipy.stats import kendalltau
    wanted, at, used, given = [("event", i) for i in range(1, k["values"] + 1)], dict(zip(k["at"], entries)), set(), []
    for line in range(k["all"]):
        entry = at.get(line, "-")
        if entry != "-" and int(entry) not in used:
            used.add(int(entry))
            given.append(("event", int(entry)))
        else:
            given.append(("line", line if line in at else "empty"))
    union = list(dict.fromkeys(wanted + given))
    rank = lambda items: [{x: i for i, x in enumerate(items)}.get(u, len(union)) for u in union]
    tau = kendalltau(rank(wanted), rank(given), variant="b")[0]
    return (tau + 1) / 2 if tau == tau else 0.0


def fama(expected, values):
    """Memora's formula (memory_to_answer.py)."""
    there = [v == e for (kind, e), v in zip(expected, values) if kind == "memory_presence"]
    gone = [v == e for (kind, e), v in zip(expected, values) if kind != "memory_presence"]
    share = sum(there) / len(there) if there else 0.0
    absent = sum(gone) / len(gone) if gone else 1.0
    return max(0.0, share - len(gone) / max(1, len(there) + len(gone)) * (1 - absent))


def score(tag, grader, only=None):
    key, values, order = load(WORK / "g" / tag / "key.json"), {}, {}
    for line in open(WORK / "labels" / f"{tag}_{grader}.txt"):
        n, what, *v = line.split()
        (values if what == "values" else order)[n] = v
    missing = [n for n, k in key.items() if n not in values or "at" in k and n not in order]
    only = set(pathlib.Path(only).read_text().split()) if only else None
    half = collections.Counter()  # BEAM: mean grade of at least 0.5, as HEAMS counts
    result, kinds = collections.defaultdict(dict), collections.defaultdict(lambda: collections.defaultdict(list))
    for n, k in key.items():
        if n in missing or only and k["task"] not in only:
            continue
        v = values[n]
        if k["test"] == "memora":
            points = fama(k["expected"], v)
        elif k["test"] == "lme":
            points = float(v[0] == "yes")
        else:
            points = sum(map(float, v)) / len(v)
            half[k["run"]] += points >= 0.5
            points = order_score(k, order[n]) if "at" in k else points
        result[k["run"]][k["task"]] = points
        kinds[k["run"]][k["kind"]].append(points)
    print(tag, grader, "missing", missing)
    for run in sorted(result):
        per_kind = {k: 100 * sum(v) / len(v) for k, v in sorted(kinds[run].items())}
        each = list(result[run].values())
        print(f"{run}: {len(each)} questions, mean of the kinds {sum(per_kind.values()) / len(per_kind):.1f}, mean of the questions {100 * sum(each) / len(each):.1f}"
              + (f", graded 0.5 or more {100 * half[run] / len(each):.1f} %" if run in half else ""))
        print("  ", {k: round(v) for k, v in per_kind.items()})
    if not only:
        (WORK / f"score_{tag}_{grader}.json").write_text(json.dumps(result))


COMMANDS = {"prompts lme": prompts_lme, "prompts beam": prompts_beam, "prompts memora": prompts_memora, "dated": dated, "whole": whole, "rules": rules, "tasks": tasks,
            "again": again, "more": more, "show": show, "save": save, "judge": judge, "label": label, "score": score}

if __name__ == "__main__":
    args = sys.argv[1:]
    name = " ".join(args[:2]) if args[:1] == ["prompts"] else (args or [""])[0]
    if name not in COMMANDS:
        sys.exit(__doc__)
    COMMANDS[name](*args[len(name.split()):])
