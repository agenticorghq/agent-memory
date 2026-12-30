#!/usr/bin/env python3
"""Memory banks that each test one thing (JSON, since set 6): preferences, people with the same kinds of facts, and messages that repeat a memory.
In the groups `*_open` (set 8) most searches have no answer.

    groups.py --check groups.json   the format only, says nothing about whether the answers are right
    groups.py groups.json > groups-set.json   the dated writes, searches and expected results, like layout.py

The bank is searched as over MCP: only a query, and the server's own limits. A bank of the group `messages` gives two histories with the
same searches: with its captured messages (`group_messages`) and without them (`group_messages_left_out`), to show what the messages do.
"""

import json
import re
import sys
from collections import Counter
from datetime import datetime, timedelta, timezone
from pathlib import Path

START = datetime(2027, 3, 1, tzinfo=timezone.utc)
SEARCH_DAY = 24
KINDS = "fact preference lesson event observation".split()
# Searches without an answer. `near`: the person said something else on the subject (`people`: others have that kind of fact), `other`: only somebody else
# said it, `detail`: the fact is there without the detail that is asked for, `stranger`: nobody in the bank, `nothing`: a subject that isn't there at all.
ABSENT = {"near", "other", "detail", "stranger", "nothing"}
# group: the smallest and the largest number of memories, and how many searches of each sort (as questions, as keywords)
GROUPS = {
    "preferences": (18, 18, {"known": (8, 2), "changed": (2, 0), "near": (4, 1), "nothing": (1, 0)}),
    "people": (26, 30, {"known": (11, 3), "changed": (2, 0), "near": (4, 1), "stranger": (2, 0), "nothing": (1, 0)}),
    "preferences_open": (20, 24, {"known": (7, 2), "changed": (1, 0), "near": (6, 2), "other": (5, 1), "nothing": (3, 1)}),
    "people_open": (28, 34, {"known": (8, 3), "changed": (1, 0), "near": (7, 2), "detail": (5, 1), "stranger": (3, 1), "nothing": (2, 1)}),
    "messages": (24, 24, {"conflict": (5, 1), "known": (2, 1), "changed": (3, 0)}),
}


def check(bank):
    """What is wrong with the format of a bank."""
    bad = []

    def need(ok, message):
        if not ok:
            bad.append(message)

    text = lambda v: isinstance(v, str) and v.strip() != ""
    need(set(bank) == {"group", "agent", "memories", "messages", "searches"} and bank.get("group") in GROUPS, "fields: group, agent, memories, messages, searches")
    if bad:
        return bad
    memories, messages, searches = bank["memories"], bank["messages"], bank["searches"]
    low, high, sorts = GROUPS[bank["group"]]
    need(low <= len(memories) <= high, f"memories: {low} to {high}, not {len(memories)}")
    need(all(set(m) == {"text", "kind", "about", "tags", "day"} and text(m["text"]) for m in memories), "memories: {text, kind, about, tags, day}")
    need(all(set(m) == {"text", "day", "repeats"} and text(m["text"]) for m in messages), "messages: {text, day, repeats}")
    need(all(set(s) == {"query", "style", "sort", "answer", "outdated", "near"} and text(s["query"]) for s in searches), "searches: {query, style, sort, answer, outdated, near}")
    if bad:
        return bad

    place = lambda p: type(p) is int and 0 <= p < len(memories)
    for i, m in enumerate(memories):
        need(m["kind"] in KINDS, f"memory {i}: kind {m['kind']}")
        need(len(m["about"]) <= 3 and all(a in m["text"] for a in m["about"]), f"memory {i}: about: at most 3, spelled as in the text")
        need(len(m["tags"]) <= 4 and all(re.fullmatch(r"[a-z0-9]+(-[a-z0-9]+)*", t) for t in m["tags"]), f"memory {i}: tags: at most 4, short and lowercase ASCII")
        need(len(m["text"].encode()) <= 2000, f"memory {i}: at most 2,000 bytes")
    days = [m["day"] for m in memories]
    need(all(type(d) is int and 0 <= d <= 20 for d in days) and days == sorted(days), "day: 0 to 20, never lower than the one before")
    need(len({m["text"] for m in memories}) == len(memories), "memories: repeated")

    given = Counter((s["sort"], s["style"]) for s in searches)
    wanted = Counter({(sort, style): n for sort, counts in sorts.items() for style, n in zip(("question", "keywords"), counts)})
    need(given == wanted, f"searches: needs {dict(wanted)}, has {dict(given)}")
    need(len({s["query"] for s in searches}) == len(searches), "searches: repeated")
    for i, s in enumerate(searches):
        size = 0 if s["sort"] in ABSENT else 2 if s["sort"] == "conflict" else 1
        need(isinstance(s["answer"], list) and len(set(s["answer"])) == len(s["answer"]) == size and all(map(place, s["answer"])), f"search {i}: answer: {size} positions")
        if bad:
            return bad
        changed = s["sort"] == "changed"
        need((s["outdated"] is not None) == changed, f"search {i}: outdated: only for `changed`")
        need(not changed or place(s["outdated"]) and s["outdated"] < s["answer"][0], f"search {i}: outdated: an earlier memory")
        need((s["near"] is not None) == (s["sort"] in ABSENT - {"nothing"}), f"search {i}: near: for every search without an answer except `nothing`, and only there")
        need(s["near"] is None or place(s["near"]), f"search {i}: near: a position in the list")
    used = Counter(p for s in searches for p in s["answer"])
    need(all(n == 1 for n in used.values()), f"searches: a memory answers more than one: {[p for p, n in used.items() if n > 1]}")
    if bank["group"] == "messages":
        check_messages(memories, messages, searches, place, need)
    else:
        need(not messages, "messages: only in the group `messages`")
    return bad


def check_messages(memories, messages, searches, place, need):
    if not (len(messages) == 12 and all(place(m["repeats"]) and type(m["day"]) is int for m in messages)):
        return need(False, "messages: 12, each with a day and the position that it repeats")
    repeats = {m["repeats"]: m["day"] for m in messages}
    need(len(repeats) == 12, "messages: two repeat the same memory")
    earlier = 0
    for i, s in enumerate(searches):
        told = [p for p in (s["answer"] if s["sort"] != "changed" else [s["outdated"]]) if p in repeats]
        need(len(told) == 1, f"search {i}: one message repeats the memory that is right, one of the two, or the outdated one")
        if len(told) != 1:
            continue
        day, note = repeats[told[0]], memories[told[0]]["day"]
        need(note <= day <= note + 3, f"search {i}: the message is on the day of its memory or up to 3 days later")
        need(s["sort"] != "changed" or day < memories[s["answer"][0]]["day"], f"search {i}: the message comes before the change")
        need(s["sort"] != "conflict" or abs(s["answer"][0] - s["answer"][1]) > 1, f"search {i}: the two memories stand next to each other")
        earlier += s["sort"] == "conflict" and told[0] == min(s["answer"])
    need(earlier == 3, f"messages: 3 of the 6 conflicts repeat the earlier memory, not {earlier}")


def lay_out(bank, with_messages=True):
    steps, gold = [], []
    group = bank["group"]

    def step(day, session, id, method, **input):
        at = START + timedelta(days=day)
        steps.append({"at_ms": int(at.timestamp() * 1000), "session": session, "id": id, "method": method, "input": input})

    # On a day, people write first and the agent takes notes from it.
    for i, m in enumerate(bank["messages"] if with_messages else []):
        step(m["day"], f"chat-{m['day']}", f"said{i}", "Capture", events=[{"episode": {"messages": [{"role": "user", "text": m["text"]}]}}])
    for i, m in enumerate(bank["memories"]):
        step(m["day"], f"work-{m['day']}", f"m{i}", "Remember", text=m["text"], kind=m["kind"], **{k: m[k] for k in ("about", "tags") if m[k]})
    for i, s in enumerate(bank["searches"]):
        id = f"{s['sort']}-{s['style']}-{i}"
        step(SEARCH_DAY, "search", id, "Recall", query=s["query"])
        kind = "conflict" if s["sort"] == "conflict" else "absent" if s["sort"] in ABSENT else "answerable"
        gold.append({"id": id, "category": f"group_{group}" + ("" if with_messages else "_left_out"), "kind": kind,
                     "groups": [[f"m{p}"] for p in s["answer"]], "forbidden": [], "required_text": [], "forbidden_text": []})
    steps.sort(key=lambda s: s["at_ms"])  # stable: the order within a day is the one above
    return {"steps": steps, "gold": gold}


def main():
    only_check = "--check" in sys.argv
    paths = [a for a in sys.argv[1:] if a != "--check"]
    banks = [b for path in paths for b in json.loads(Path(path).read_text(encoding="utf-8"))]
    problems = [f"{i} ({b.get('agent')}): {p}" for i, b in enumerate(banks) for p in check(b)]
    if problems or not banks:
        sys.exit("\n".join(problems) or __doc__)
    if only_check:
        return print(f"format ok: {len(banks)} banks")
    laid_out = [lay_out(b, told) for b in banks for told in ((True, False) if b["messages"] else (True,))]
    json.dump(laid_out, sys.stdout, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
