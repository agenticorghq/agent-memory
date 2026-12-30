"""Questions that were asked before, as a replay of the persona benchmark.

    asked_before.py same|unknown|reply|unmarked answerability/ways-dev.txt > set.json   # every search of a file of banks, asked before
    asked_before.py messages answerability/asked-before.txt [first|second] > set.json   # single exchanges, in four languages
    asked_before.py count report.json                                                  # what a run made of a set

`same`: word for word and without a reply. `unknown`: the reply says that the assistant doesn't know. `reply`: only the reply has
the answer. `unmarked`: without a question mark, with "tell me" or "please look up", and half of them with such a reply.
How to run a set: README.md. The number of banks goes to stderr.
"""
import collections, json, sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

START = datetime(2027, 3, 1, tzinfo=timezone.utc)
UNKNOWN = ["I don't know that, sorry.", "I couldn't find anything about it in memory.", "You haven't told me yet.", "No idea, maybe ask someone who was there."]
MARKED = ["%s", "Do you know this? %s", "%s Thanks!"]
UNMARKED = ["%s", "tell me %s", "please look up %s"]
NOTES = ["The user works from home on Wednesdays.", "Hanneke is the user's sister and lives in Delft.", "The compost is collected every second Friday.",
         "The team writes its minutes in the shared folder.", "The user prefers short answers.", "The lease of the workshop runs until June.",
         "Rafiq repairs the coffee machine.", "The dentist moved to the second floor."]


class Bank:
    def __init__(self):
        self.steps, self.gold = [], []

    def step(self, day, minutes, session, id, method, input):
        at = START + timedelta(days=day, minutes=minutes)
        self.steps.append({"at_ms": int(at.timestamp() * 1000), "session": session, "id": id, "method": method, "input": input})
        return at

    def remember(self, i, text):
        self.step(i % 15, i, f"work-{i % 15}", f"m{i}", "Remember", {"text": text, "kind": "fact"})

    def exchange(self, i, said, reply):
        messages = [{"role": "user", "text": said}] + ([{"role": "assistant", "text": reply}] if reply else [])
        event = {"at": (START + timedelta(days=20, minutes=10 * i)).strftime("%Y-%m-%dT%H:%M:%SZ"), "episode": {"messages": messages}}
        self.step(20, 10 * i, f"talk-{i}", f"c{i}", "Capture", {"events": [event]})

    def ask(self, i, query, category, known, group=None, text=None):
        id = f"{category.replace(' ', '-')}-{i}"
        self.step(21, 0, "search", id, "Recall", {"query": query})
        self.gold.append({"id": id, "category": category, "kind": "answerable" if known else "absent", "groups": [[group]] if group else [],
                          "forbidden": [], "required_text": [text] if text else [], "forbidden_text": []})

    def replay(self):
        return {"steps": sorted(self.steps, key=lambda s: s["at_ms"]), "gold": self.gold}


def banks(path):
    for block in ("\n" + Path(path).read_text()).split("\n= ")[1:]:
        lines = block.splitlines()[1:]
        known = [l[2:].split(" | ") for l in lines if l.startswith("? ")]
        yield ([l[2:] for l in lines if l.startswith("+ ")],
               [(q, int(r.split(",")[0]) - 1) for q, r in known] + [(l[2:], None) for l in lines if l.startswith("! ")])


def again(how, path):
    for texts, searches in banks(path):
        searches = [s for s in searches if how in ("same", "unmarked") or (s[1] is None) == (how == "unknown")]
        told = {r for _, r in searches} if how == "reply" else set()
        bank = Bank()
        for i, text in enumerate(texts):
            if i not in told:
                bank.remember(i, text)
        for i, (query, r) in enumerate(searches):
            words = not query.endswith("?")
            if how == "same" or (how == "unmarked" and words):
                said = query
            elif how == "unmarked":
                said = UNMARKED[i % 3] % (query[0].lower() + query[1:].rstrip("?"))
            else:
                said = f"Can you look up {query}?" if words else MARKED[i % 3] % query
            unknown = how == "unknown" or (how == "unmarked" and i % 2)
            bank.exchange(i, said, UNKNOWN[i % 4] if unknown else texts[r] if how == "reply" else None)
        for i, (query, r) in enumerate(searches):
            category = ("known " if r is not None else "absent ") + ("questions" if query.endswith("?") else "keywords")
            in_reply = how == "reply"
            bank.ask(i, query, category, r is not None, None if r is None or in_reply else f"m{r}", texts[r][:50].replace('"', "'") if in_reply else None)
        yield bank.replay()


def messages(path, half=None):
    for block in ("\n" + Path(path).read_text()).split("\n= ")[1:]:
        name, *lines = block.splitlines()
        rows = [l.split(";") for l in lines if l and not l.startswith("#")]
        if half not in (None, name):
            continue
        # A bank has either questions without an answer in a message, or messages that tell the answer to such questions.
        asks, tells = [r for r in rows if r[0] != "tell"], [r for r in rows if r[0] == "tell"]
        for part in [asks[i::3] for i in range(3)] + [tells[i::2] for i in range(2)]:
            bank = Bank()
            for i, text in enumerate(NOTES):
                bank.remember(i, text)
            for i, (_, said, reply, _, _) in enumerate(part):
                bank.exchange(i, said, reply)
            for i, (kind, _, _, query, text) in enumerate(part):
                bank.ask(i, query, {"absent": "absent", "reply": "known by a reply", "tell": "known by a message"}[kind], kind != "absent", text=text or None)
            yield bank.replay()


def count(path):
    seen = collections.defaultdict(collections.Counter)
    for run in json.loads(Path(path).read_text())["runs"]:
        for case in run["cases"]:
            seen[case["category"]].update(all=1, declined=case["answer_status"] == "abstain")
    for category, n in sorted(seen.items()):
        what = f"{n['declined']} declined" if category.startswith("known") else f"{n['all'] - n['declined']} answered"
        print(f"{category}: {what} of {n['all']}")


if __name__ == "__main__":
    how, *rest = sys.argv[1:]
    if how == "count":
        count(*rest)
    else:
        out = list(messages(*rest) if how == "messages" else again(how, *rest))
        json.dump(out, sys.stdout, ensure_ascii=False)
        print(len(out), "banks", file=sys.stderr)
