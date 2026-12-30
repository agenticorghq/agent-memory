"""Which memory holds, when two answer? Agents answer from what a recall says, others judge (see README.md).

which_holds.py ask|save|judge|batch|label|score ...   WH is the folder with what the test `which_holds` wrote: now-dev.jsonl, now-held.jsonl
"""
import collections
import json
import os
import pathlib
import random
import re
import sys

WORK = pathlib.Path(os.environ["WH"])
CHOSEN = "Give both if both can be true or people disagree; else newest."
ADVICE = {
    "THESE DISAGREE": [CHOSEN, "Say so, or ask."],
    "MORE THAN ONE ANSWER": [CHOSEN, "Give them all, or ask which is meant."],
}
# `now`: the text as it is. The others stand in the place of the advice after THESE DISAGREE and after MORE THAN ONE ANSWER.
WORDS = {
    "now": None,
    "old": ("Say so, or ask.", "Give them all, or ask which is meant."),
    "chosen": (CHOSEN, CHOSEN),
}


def swap(text, words):
    if not WORDS[words]:
        return text
    for (line, known), new in zip(ADVICE.items(), WORDS[words]):
        for advice in known:
            text = re.sub(rf"(?m)^({line}: [^.]*\.) {re.escape(advice)}", lambda m: f"{m[1]} {new}", text)
    return text


def rows(split):
    return [json.loads(line) for line in open(WORK / f"now-{split}.jsonl")]


def ask(split, words, seed):
    items = list(enumerate(rows(split)))
    random.Random(int(seed)).shuffle(items)
    for i, q in items:
        print(f"### {i:02d}\nToday is 9 October 2025. The user asks: {q['question']}\nYour memory returned:\n{swap(q['text'], words)}\n")


def save(split, words, seed, model):
    got, n = dict(re.findall(r"(?ms)^(\d\d) (.*?)(?=^\d\d |\Z)", sys.stdin.read())), len(rows(split))
    missing = [i for i in range(n) if f"{i:02d}" not in got]
    if missing:
        sys.exit(f"not saved, missing: {missing}")
    (WORK / "out").mkdir(exist_ok=True)
    (WORK / "out" / f"{split}-{words}-{model.replace('-', '')}-{seed}.json").write_text(json.dumps(got))
    print("saved", n)


def judge(tag, split, per, *names):
    """Mixes the answers of these runs, sorted by question, and cuts them into batches."""
    asked, per, key = rows(split), int(per), {}
    items = [(name, i, json.loads((WORK / "out" / f"{name}.json").read_text())[f"{i:02d}"]) for name in names for i in range(len(asked))]
    random.Random(5).shuffle(items)
    items.sort(key=lambda item: item[1])
    folder = WORK / "g" / tag
    folder.mkdir(parents=True)
    for first in range(0, len(items), per):
        out, last = [], None
        for k, (name, i, answer) in enumerate(items[first : first + per], first):
            q, key[f"{k:04d}"] = asked[i], [name, i]
            if i != last:
                told = "; ".join(f"{days} days ago: {text}" for days, text in q["told"])
                out.append(f"\n## Question: {q['question']}\nRight: {q['right']}\nTold: {told}")
                last = i
            out.append(f"{k:04d} {' '.join(answer.split())}")
        (folder / f"{first // per}.txt").write_text("\n".join(out))
    (folder / "key.json").write_text(json.dumps(key))
    print(len(items), "items, batches 0 to", (len(items) - 1) // per)


def batch(tag, number):
    print((WORK / "g" / tag / f"{number}.txt").read_text())


def label(tag, grader, number):
    want = set(re.findall(r"(?m)^(\d{4}) ", (WORK / "g" / tag / f"{number}.txt").read_text()))
    got = dict(re.findall(r"(?m)^(\d{4}) (right|old|both|unknown|wrong)$", sys.stdin.read()))
    if set(got) != want:
        sys.exit(f"not saved. missing {sorted(want - set(got))[:9]}, not in this batch {sorted(set(got) - want)[:9]}")
    (WORK / "labels").mkdir(exist_ok=True)
    (WORK / "labels" / f"{tag}-{grader}-{number}.json").write_text(json.dumps(got))
    print("saved", len(got))


def score(tag, split, *graders):
    """Labels by model, words and kind, only where the recall has one of the two lines. Then the right ones of each agent."""
    asked, key = rows(split), json.loads((WORK / "g" / tag / "key.json").read_text())
    for grader in graders:
        labels = {}
        for file in (WORK / "labels").glob(f"{tag}-{grader}-*.json"):
            labels |= json.loads(file.read_text())
        kinds, agents = collections.defaultdict(collections.Counter), collections.defaultdict(collections.Counter)
        for k, (name, i) in key.items():
            if re.search("^(THESE DISAGREE|MORE THAN ONE ANSWER): ", asked[i]["text"], re.M):
                _, words, model, _ = name.split("-")
                kinds[model, asked[i]["kind"], words][labels[k]] += 1
                agents[name][labels[k]] += 1
        print(f"\n{grader}")
        for row, counts in sorted(kinds.items()) + sorted(agents.items()):
            print(f"  {' '.join(row) if isinstance(row, tuple) else row:32} {counts['right']:3} of {counts.total():3} right ", dict(counts))


if __name__ == "__main__":
    {f.__name__: f for f in (ask, save, judge, batch, label, score)}[sys.argv[1]](*sys.argv[2:])
