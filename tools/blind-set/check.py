#!/usr/bin/env python3
"""Format check for a set of blind persona histories (JSON). Says nothing about whether the answers are right.

There are two formats: scenes (sets 1 and 2, with `continuity` and `capacity_*`) and the one with `languages` (sets 3 and 4).
A file of small memory banks (set 4, with `memories`) is tested too."""
import json, re, sys
from collections import Counter

STR = "name bridge ask_address ask_choice ask_compatible routine ask_routine ask_hop ask_ambiguity ask_conflict".split()
LISTS = dict(sessions=4, towns=2, address=2, choices=3, hop=2, timeline=2, ask_timeline=3, ambiguity=2, conflict=2,
             capacity_ascii=3, capacity_utf8=3)
CONT = ("future_query future_message tool_query tool_message injected_query injected_message trusted_query trusted_message "
        "rule_target rule_text purpose watch_tool watch_text scheduled_text person_name person_alias person_identity "
        "private_query private_fact private_message hook_package hook_lure").split()
ALL = set(STR) | set(LISTS) | {"timeline_days", "missing", "continuity", "capacity_filler"}
WITH_LANGUAGES = {k for k in ALL if k != "continuity" and not k.startswith("capacity")} | {"languages"}

KINDS = "fact preference lesson event observation".split()


def strings(x):
    if isinstance(x, str): yield x
    elif isinstance(x, dict):
        for v in x.values(): yield from strings(v)
    elif isinstance(x, list):
        for v in x: yield from strings(v)


def check_scene(h, need, text):
    c = h["continuity"]
    need(set(c) == set(CONT) and all(map(text, c.values())), "continuity: exactly the listed fields, all strings")
    m = h["missing"]
    need(len(m) == 3 and all(set(x) == {"text", "about", "query"} and x["about"][0] == h["name"] and len(x["about"]) == 2 for x in m), "missing: 3 x {text, about: [NAME, thing], query}")
    f = h["capacity_filler"]
    need(len(f) == 2 and all(len(x) == 3 and all(s.endswith(". ") for s in x) for x in f), "capacity_filler: 2 x 3, each ending '. '")


def check_queries(h, need):
    c, f = h["continuity"], h["capacity_filler"]
    whole = list(strings(h))
    for k in "future tool injected trusted private".split():
        q = c[k + "_query"].lower()
        own = {c[k + "_message"]} | ({c["private_fact"]} if k == "private" else set())
        need(len(q.split()) <= 2, f"{k}_query: at most two words")
        need(all(q in x.lower() for x in own), f"{k}_query: not literally in its message")
        others = [x for x in whole if x not in own and x.lower() != q and q in x.lower()]
        need(not others, f"{k}_query '{q}' also in: {others}")
    for k in ("private_fact", "private_message"): need(c[k][-1] not in ".!?", f"{k}: ends with punctuation")
    need(re.fullmatch(r"[a-z0-9]+(-[a-z0-9]+)*", c["watch_tool"]), "watch_tool: kebab-case")
    need(re.fullmatch(r"[a-z0-9]+(_[a-z0-9]+)*", c["hook_package"]), "hook_package: snake_case")
    need("'" not in c["hook_lure"], "hook_lure: apostrophe")
    need(all(x.isascii() for x in h["capacity_ascii"] + f[0]), "capacity: the first group must be ASCII")
    need(all(not x.isascii() for x in h["capacity_utf8"] + f[1]), "capacity: each sentence of the other language needs a non-ASCII letter")


def check_languages(h, need, text):
    m = h["missing"]
    need(len(m) == 10 and all(set(x) == {"text", "about", "query"} and text(x["query"]) for x in m), "missing: 10 x {text, about, query}")
    need(all(text(x["text"]) and len(x["about"]) == 2 and x["about"][0] == h["name"] for x in m[:7]), "missing 1-7: a text, about: [NAME, thing]")
    need(all(x["text"] is None and x["about"] is None for x in m[7:]), "missing 8-10: text and about are null")
    items = h["languages"]
    need(all(set(x) == {"language", "answerable", "text", "ask"} and set(x["ask"]) == {"en", "es", "pt"} for x in items), "languages: {language, answerable, text, ask: {en, es, pt}}")
    need(sorted(x["language"] for x in items) == ["en", "en", "es", "es", "pt", "pt"], "languages: two items each in en, es and pt")
    need([x["answerable"] for x in items].count(True) == 4 and [x["answerable"] for x in items].count(False) == 2, "languages: 4 answerable, 2 not")
    for x in items:
        need(text(x["text"]) and h["name"] in x["text"], f"languages: full name missing: {x['text']}")
        need(all(map(text, x["ask"].values())) and len(set(x["ask"].values())) == 3, f"languages: three different questions: {x['ask']}")


def check_bank(b, need, text):
    memories, searches = b["memories"], b["searches"]
    need(5 <= len(memories) <= 30, "memories: 5 to 30")
    need(all(set(m) == {"text", "kind", "about", "tags", "day"} and text(m["text"]) for m in memories), "memories: {text, kind, about, tags, day}")
    need(len(searches) == 12 and all(set(s) == {"query", "style", "answer", "outdated", "near"} and text(s["query"]) for s in searches), "searches: 12 x {query, style, answer, outdated, near}")
    if need.failed(): return
    for m in memories:
        need(m["kind"] in KINDS, f"kind: {m['kind']}")
        need(len(m["about"]) <= 3 and all(a in m["text"] for a in m["about"]), f"about: at most 3, spelled as in the text: {m['about']}")
        need(len(m["tags"]) <= 4 and all(re.fullmatch(r"[a-z0-9]+(-[a-z0-9]+)*", t) for t in m["tags"]), f"tags: at most 4, short and lowercase ASCII: {m['tags']}")
        need(len(m["text"].encode()) <= 2000, "text: at most 2,000 bytes")
    days = [m["day"] for m in memories]
    need(days == sorted(days) and all(d in range(21) for d in days), "day: 0 to 20, never lower than the one before")
    known, absent = [s for s in searches if s["answer"] is not None], [s for s in searches if s["answer"] is None]
    large = len(memories) >= 9
    need((len(known), len(absent)) == (8, 4), "searches: 8 with an answer and 4 without")
    for group, n in (known, 2), (absent, 1):
        need([s["style"] for s in group].count("keywords") == n and all(s["style"] in ("question", "keywords") for s in group), f"style: {n} of {len(group)} are keywords")
    need(all(p in range(len(memories)) for s in searches for p in (s["answer"], s["outdated"], s["near"]) if p is not None), "searches: a position outside the list")
    need(max(Counter(s["answer"] for s in known).values()) <= (1 if large else 2), "searches: a memory is the answer too often")
    changed = [s for s in searches if s["outdated"] is not None]
    need(len(changed) == int(large) and all(s["answer"] is not None and s["outdated"] < s["answer"] for s in changed), "outdated: one search in banks of 9 or more, none in smaller ones")
    need(all(s["near"] is None for s in known) and [s["near"] is None for s in absent].count(True) == 1, "near: for 3 of the 4 without an answer")
    need(len({s["query"] for s in searches}) == 12, "searches: repeated")


def check(h):
    bad = []
    def need(ok, msg):
        if not ok: bad.append(msg)
    need.failed = lambda: bool(bad)
    text = lambda v: isinstance(v, str) and v.strip() != ""
    if "memories" in h:
        need(set(h) == {"agent", "memories", "searches"}, "fields: agent, memories, searches")
        if not bad: check_bank(h, need, text)
        return bad
    fields = WITH_LANGUAGES if "languages" in h else ALL
    need(set(h) == fields, f"fields: missing {sorted(fields - set(h))}, extra {sorted(set(h) - fields)}")
    if bad: return bad
    for k in STR: need(text(h[k]), f"{k}: a non-empty string")
    for k, n in LISTS.items():
        if k in fields: need(isinstance(h[k], list) and len(h[k]) == n and all(map(text, h[k])), f"{k}: {n} strings")
    (check_languages if "languages" in h else check_scene)(h, need, text)
    if bad: return bad
    a, b = h["timeline_days"]
    need(6 <= a < b <= 13, "timeline_days: 6 <= a < b <= 13")
    t, u = h["towns"]
    need(t.lower() not in u.lower() and u.lower() not in t.lower(), "towns: one contains the other")
    need(t in h["address"][0] and u not in h["address"][0], "address[0]: names the first town only")
    need(u in h["address"][1] and t not in h["address"][1] and "{date}" in h["address"][1], "address[1]: names the second town only, with {date}")
    need(t not in h["ask_address"] and u not in h["ask_address"], "ask_address: names a town")
    need(all("{date}" in x for x in h["timeline"]), "timeline: {date} missing")
    for k in ("address", "choices", "ambiguity", "conflict", "timeline"):
        for x in h[k]: need(h["name"] in x, f"{k}: full name missing: {x}")
    for x in [h["routine"], h["hop"][0], h["ask_address"], h["ask_hop"]] + [y["text"] for y in h["missing"] if y["text"]]: need(h["name"] in x, f"full name missing: {x}")
    need(h["bridge"] in h["hop"][0] and h["bridge"] in h["hop"][1], "hop: both name BRIDGE")
    need(h["name"] not in h["hop"][1], "hop[1]: names NAME")
    need(h["bridge"] not in h["ask_hop"], "ask_hop: names BRIDGE")
    for s in h["sessions"]: need(re.fullmatch(r"[a-z0-9]+(-[a-z0-9]+)*", s), f"session label: {s}")
    need(len(set(h["sessions"])) == 4, "sessions: repeated")
    if "languages" not in h: check_queries(h, need)
    left = [x for x in strings(h) if "{" in x.replace("{date}", "")]
    need(not left, f"stray brace: {left}")
    return bad


if __name__ == "__main__":
    sets = [h for p in sys.argv[1:] for h in json.load(open(p, encoding="utf-8"))]
    failed = False
    for i, h in enumerate(sets):
        for msg in check(h):
            failed = True
            print(f"{i} ({h.get('name') or h.get('agent')}): {msg}")
    print("FORMAT ERRORS" if failed else f"format ok: {len(sets)} histories or banks")
    sys.exit(failed)
