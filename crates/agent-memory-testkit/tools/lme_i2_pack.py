"""Reader-context packing with extracted facts (improvement cycle I2), on top of lme_i1_pack.

The context leads with ONE history item holding the dated extracted facts the engine retrieved for
the question, then the I1 packing (the 2 best sessions whole plus rounds) fills what is left of the
same token cap. The official reader template is unchanged: the facts are a retrieved history item
like any other (`### Session 1:`, `Session Date: <question date>`, `Session Content:` and a JSON
list of turns), a single assistant turn whose content is

    Notes from earlier conversations with the user (date: note):
    - 2023-05-20: The user bought a bike.
    - ...

in date order (ties by retrieval rank). A fact is the engine's extracted memory: its text, and the
date it carries (`valid_from`: the event date when the model gave one, else the session's date).
Facts are taken in retrieval order while the item fits `facts_cap` tokens (about 4 characters per
token, as the rest of the tooling counts).

`pack(C, MB, T, q, ranked, facts, spec, facts_cap)` returns (items, info) like `lme_i1_pack.pack`;
`info["included"]` are the user turns whose text is in the context and `info["fact_turns"]` the
user turns that an included fact cites as evidence.
"""
import datetime
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import lme_i1_pack as P  # noqa: E402

HEADER = "Notes from earlier conversations with the user (date: note):"
FACTS_KEY = (datetime.datetime.min, -1, -1)


def day(ms):
    return datetime.datetime.fromtimestamp(ms / 1000, datetime.timezone.utc).strftime("%Y-%m-%d")


def fact_line(f):
    return f"- {day(f['valid_from'])}: {f['text']}"


def facts_item(C, T, q, facts, cap_tokens):
    """The history item of the facts that fit `cap_tokens`, and the facts in it (best first)."""
    if cap_tokens <= 0:
        return None, []
    budget = cap_tokens * C.CHARS_PER_TOKEN
    chosen, seen = [], set()
    for f in facts:
        if f.get("valid_from") is None:
            continue
        key = (day(f["valid_from"]), f["text"])
        if key in seen:
            continue
        trial = chosen + [f]
        content = HEADER + "\n" + "\n".join(fact_line(x) for x in sorted(trial, key=lambda x: (x["valid_from"], x["rank"])))
        if len(T.session_block(1, q["question_date"], [{"role": "assistant", "content": content}])) > budget:
            continue
        seen.add(key)
        chosen = trial
    if not chosen:
        return None, []
    chosen.sort(key=lambda x: (x["valid_from"], x["rank"]))
    content = HEADER + "\n" + "\n".join(fact_line(x) for x in chosen)
    return (FACTS_KEY, q["question_date"], [{"role": "assistant", "content": content}]), chosen


def pack(C, MB, T, q, ranked, facts, spec, facts_cap):
    p = P.parse(spec)
    item, chosen = facts_item(C, T, q, facts, facts_cap)
    used = 0
    if item:
        used = -(-len(T.session_block(1, item[1], item[2])) // C.CHARS_PER_TOKEN)
    p2 = dict(p, cap=p["cap"] - used)
    items, info = P.pack(C, MB, T, q, ranked, p2) if p2["cap"] > 0 else ([], {"rounds": 0, "cut": 0, "sessions": 0, "included": [], "skipped_ranks": [], "order": []})
    if item:
        items = items + [item]
    info = dict(info, facts=len(chosen), facts_tokens=used, fact_turns=sorted({t for f in chosen for t in f["turns"]}), fact_texts=[x["text"] for x in chosen])
    return items, info
