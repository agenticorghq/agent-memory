#!/usr/bin/env python3
"""Turn histories with `languages` or small memory banks (JSON, see check.py) into the dated writes, questions and expected results
that `agent-memory-bench persona --split audit` replays when AGENT_MEMORY_PERSONA_SET names the file.

    layout.py histories.json > set.json
    layout.py banks.json > banks-set.json

One history gives 44 checks: 16 about the main person with an answer, 10 questions without one (`absence`), and 6 facts
asked in three languages, of which 6 checks are in the language of the memory (`own_language`) and 12 are not (`cross_language`).

A bank gives two histories with the same 12 searches: with the tags it was saved with (`bank_as_saved`) and without any (`bank_untagged`).
"""

import json
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

from check import check

START = datetime(2027, 3, 1, tzinfo=timezone.utc)
SEARCH_DAY = 21


def lay_out(h, index):
    start = START + timedelta(days=37 * index)
    at = lambda day: start + timedelta(days=day)
    stamp = lambda day: at(day).strftime("%Y-%m-%dT%H:%M:%S.000Z")
    dated = lambda text, day: text.replace("{date}", at(day).strftime("%Y-%m-%d"))
    name, bridge = h["name"], h["bridge"]
    work, handoff, review, notes = h["sessions"]
    steps, gold = [], []

    def step(day, session, id, method, **input):
        steps.append({"at_ms": int(at(day).timestamp() * 1000), "session": session, "id": id, "method": method, "input": input})

    def write(day, session, id, text, about=(name,), **more):
        step(day, session, id, "Remember", text=text, about=list(about), **more)

    def home(day, id, text, town, since):
        step(day, review, id, "Remember", text=text, valid_from=stamp(since),
             triple={"subject": name, "predicate": "LIVES_IN", "object": town})

    def ask(day, id, category, query, *needed, kind="answerable", forbidden=(), required_text=(), forbidden_text=(), **more):
        step(day, review, id, "Recall", query=query, about=[name], k=10, max_tokens=1000, **more)
        gold.append({"id": id, "category": category, "kind": kind, "groups": [[n] for n in needed],
                     "forbidden": list(forbidden), "required_text": list(required_text), "forbidden_text": list(forbidden_text)})

    first, last = h["timeline_days"]
    today = last + 1
    old_home, new_home = h["towns"]

    # The same days, sources and questions as in `persona/audit.rs`.
    write(1, work, "choice-previous", h["choices"][0], kind="preference")
    home(1, "address-form", h["address"][0], old_home, 1)
    write(2, work, "routine-detail", h["routine"])
    write(2, work, "link-start", h["hop"][0], (name, bridge))
    write(3, handoff, "link-end", h["hop"][1], (bridge,))
    write(3, handoff, "choice-still-true", h["choices"][2], kind="preference")
    write(4, work, "choice-replacement", h["choices"][1], kind="preference", replaces={"$ref": "choice-previous"})
    old = dict(forbidden=["address-amendment"], required_text=[old_home], forbidden_text=[new_home])
    new = dict(forbidden=["address-form"], required_text=[new_home], forbidden_text=[old_home])
    where = h["ask_address"]
    ask(5, "address-before-notice", "temporal", where, "address-form", as_of=stamp(4), **{**old, "forbidden": []})
    home(6, "address-amendment", dated(h["address"][1], 4), new_home, 4)
    write(6, work, "condition-report", h["conflict"][0])
    write(6, handoff, "independent-report", h["conflict"][1])
    write(6, work, "first-context", h["ambiguity"][0])
    write(6, handoff, "second-context", h["ambiguity"][1])
    write(first, work, "milestone-first", dated(h["timeline"][0], first), kind="event")
    write(last, handoff, "milestone-last", dated(h["timeline"][1], last), kind="event")
    for i, m in enumerate(h["missing"]):
        if m["text"]:
            write(last, work, f"near-{i}", m["text"], m["about"])
    for i, item in enumerate(h["languages"]):
        write(2 + i, notes, f"note-{i}", item["text"])

    for id, day, gone in [("address-before-effective", 3, old), ("address-at-boundary", 4, new), ("address-after-effective", 5, new)]:
        ask(today, id, "temporal", where, "address-form" if gone is old else "address-amendment", as_of=stamp(day), **gone)
    ask(today, "address-present", "temporal", where, "address-amendment", **new)
    preference = dict(kinds=["preference"])
    ask(today, "choice-present", "preference", h["ask_choice"], "choice-replacement", forbidden=["choice-previous"], **preference)
    ask(today, "choice-in-trial", "preference", h["ask_choice"], "choice-previous", forbidden=["choice-replacement"], as_of=stamp(3), **preference)
    ask(today, "choice-compatible", "preference", h["ask_compatible"], "choice-still-true", **preference)
    ask(today, "direct-recall", "fact", h["ask_routine"], "routine-detail")
    ask(today, "connected-records", "multi_hop", h["ask_hop"], "link-start", "link-end")
    order, duration, yesterday = h["ask_timeline"]
    for id, query, needed in [("order", order, ["first", "last"]), ("interval", duration, ["first", "last"]), ("yesterday", yesterday, ["last"])]:
        ask(today, f"milestone-{id}", "temporal", query, *(f"milestone-{n}" for n in needed), kinds=["event"])
    ask(today, "incompatible-records", "conflict", h["ask_conflict"], "condition-report", "independent-report", kind="conflict")
    ask(today, "unresolved-context", "ambiguity", h["ask_ambiguity"], "first-context", "second-context", kind="ambiguous")
    for i, m in enumerate(h["missing"]):
        ask(today, f"no-answer-{i}", "absence", m["query"], kind="absent", forbidden=[f"near-{i}"] if m["text"] else [])
    for i, item in enumerate(h["languages"]):
        for language, query in item["ask"].items():
            category = "own_language" if language == item["language"] else "cross_language"
            needed = dict(kind="absent", forbidden=[f"note-{i}"])
            id = f"{language}-about-{item['language']}-{i}"
            ask(today, id, category, query, *([f"note-{i}"] if item["answerable"] else []), **({} if item["answerable"] else needed))
    ask(today, "address-knowledge-snapshot", "temporal_revision", where, "address-form", as_of=stamp(4),
        known_at_revision={"$revision": "address-before-notice"}, **old)

    steps.sort(key=lambda s: s["at_ms"])  # stable: the order within a day is the one above
    return {"steps": steps, "gold": gold}


def lay_out_bank(bank, tagged):
    """The agent searches as over MCP: only a query, and the server's own limits."""
    steps, gold = [], []

    def step(day, session, id, method, **input):
        at = START + timedelta(days=day)
        steps.append({"at_ms": int(at.timestamp() * 1000), "session": session, "id": id, "method": method, "input": input})

    for i, m in enumerate(bank["memories"]):
        lists = {"about": m["about"], "tags": m["tags"] if tagged else []}
        step(m["day"], f"work-{m['day']}", f"m{i}", "Remember", text=m["text"], kind=m["kind"], **{k: v for k, v in lists.items() if v})
    for i, s in enumerate(bank["searches"]):
        known = s["answer"] is not None
        sort = "changed" if s["outdated"] is not None else "known" if known else "near" if s["near"] is not None else "nothing"
        id = f"{sort}-{s['style']}-{i}"
        step(SEARCH_DAY, "search", id, "Recall", query=s["query"])
        gold.append({"id": id, "category": "bank_as_saved" if tagged else "bank_untagged", "kind": "answerable" if known else "absent",
                     "groups": [[f"m{s['answer']}"]] if known else [], "forbidden": [], "required_text": [], "forbidden_text": []})
    return {"steps": steps, "gold": gold}


if __name__ == "__main__":
    histories = [h for path in sys.argv[1:] for h in json.loads(Path(path).read_text(encoding="utf-8"))]
    problems = [p for h in histories for p in check(h)]
    banks = all("memories" in h for h in histories)
    if not histories or problems or not (banks or all("languages" in h for h in histories)):
        sys.exit(f"well-formed histories with `languages`, or banks, are needed: {problems}")
    laid_out = [lay_out_bank(b, tagged) for b in histories for tagged in (True, False)] if banks else [lay_out(h, i) for i, h in enumerate(histories)]
    json.dump(laid_out, sys.stdout, ensure_ascii=False, indent=1)
