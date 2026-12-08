"""Reader-context packing with the extracted facts in timeline position (improvement cycle I3, fix F2).

I2 put the facts in ONE history item at the top (`lme_i2_pack`: "Notes from earlier conversations ..."),
dated by the question date, apart from the sessions' own dates. Here each fact is its own history item,
dated by the date it carries (`valid_from`: the event date, else the session's date), and the items are
placed in date order among the packed sessions, so the reader meets "2023/05/14 (Sun) 00:00: The user
bought a bike" between the sessions of the 13th and the 15th. The official reader template is unchanged:
a fact item is a retrieved history item like any other (`### Session N:`, `Session Date: <date>`,
`Session Content:` and a JSON list of turns), a single assistant turn

    Note: <the fact's text>

with the date format of the dataset's own session dates (`YYYY/MM/DD (Dow) HH:MM`, UTC). History items
are numbered after sorting, as the official builder does.

Facts are taken in retrieval order while their blocks fit `facts_cap` tokens (about 4 characters per
token, as the rest of the tooling counts); the I1 packing (2 whole sessions plus rounds) fills the rest
of the same cap. `mode="day"` is the ablation that groups the facts of one day into one item
(`- <fact>` lines): fewer headers, one item per day.

`pack(C, MB, T, q, ranked, facts, spec, facts_cap, mode)` returns (items, info) like `lme_i2_pack.pack`;
`info["included"]` are the user turns whose text is in the context and `info["fact_turns"]` the user
turns that an included fact cites as evidence; `info["fact_items"]` is the facts as (date, text) in
the order of the history.
"""
import datetime
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import lme_i1_pack as P  # noqa: E402

NOTE = "Note: "
FACT_TIER = 10 ** 6   # a fact sorts after the sessions of the same minute


def stamp(ms):
    """A fact's time in the dataset's session-date format (UTC)."""
    d = datetime.datetime.fromtimestamp(ms / 1000, datetime.timezone.utc).replace(tzinfo=None)
    return d.strftime("%Y/%m/%d (%a) %H:%M"), d


def day_key(ms):
    return stamp(ms)[0][:10].replace("/", "-")


def entry_of(text):
    return [{"role": "assistant", "content": NOTE + text}]


def day_entry(texts):
    return [{"role": "assistant", "content": "Notes:\n" + "\n".join("- " + t for t in texts)}]


def fact_items(C, T, q, facts, cap_tokens, mode="items"):
    """History items of the facts that fit `cap_tokens`: [(sort_key, date, entry)], the facts chosen."""
    if cap_tokens <= 0:
        return [], []
    budget = cap_tokens * C.CHARS_PER_TOKEN
    chosen, seen, used = [], set(), 0
    if mode == "items":
        for f in facts:
            if f.get("valid_from") is None:
                continue
            date, _ = stamp(f["valid_from"])
            key = (date[:10], f["text"])
            if key in seen:
                continue
            size = len(T.session_block(99, date, entry_of(f["text"])))
            if used + size > budget:
                continue
            seen.add(key)
            chosen.append(f)
            used += size
        items = []
        for f in chosen:
            date, d = stamp(f["valid_from"])
            items.append(((d, FACT_TIER + f["rank"], 0), date, entry_of(f["text"])))
        return items, chosen
    # mode "day": one item per fact day, its lines in retrieval order; a fact is added while the day's
    # item still fits.
    chosen, taken = [], {}
    for f in facts:
        if f.get("valid_from") is None:
            continue
        k = day_key(f["valid_from"])
        if (k, f["text"]) in seen:
            continue
        trial = taken.get(k, []) + [f]
        size = lambda fs: len(T.session_block(99, stamp_of_day(k), day_entry([x["text"] for x in fs])))
        grow = size(trial) - (size(taken[k]) if k in taken else 0)
        if used + grow > budget:
            continue
        seen.add((k, f["text"]))
        used += grow
        taken[k] = trial
        chosen.append(f)
    items = []
    for k, fs in taken.items():
        d = datetime.datetime.strptime(k, "%Y-%m-%d")
        items.append(((d, FACT_TIER, 0), stamp_of_day(k), day_entry([x["text"] for x in fs])))
    return items, chosen


def stamp_of_day(k):
    d = datetime.datetime.strptime(k, "%Y-%m-%d")
    return d.strftime("%Y/%m/%d (%a) %H:%M")


def pack(C, MB, T, q, ranked, facts, spec, facts_cap, mode="items"):
    p = P.parse(spec)
    f_items, chosen = fact_items(C, T, q, facts, facts_cap, mode)
    used = -(-sum(len(T.session_block(99, d, e)) for _, d, e in f_items) // C.CHARS_PER_TOKEN)
    p2 = dict(p, cap=p["cap"] - used)
    empty = {"rounds": 0, "cut": 0, "sessions": 0, "included": [], "skipped_ranks": [], "order": []}
    items, info = P.pack(C, MB, T, q, ranked, p2) if p2["cap"] > 0 else ([], empty)
    items = items + f_items
    info = dict(info, facts=len(chosen), facts_tokens=used, fact_turns=sorted({t for f in chosen for t in f["turns"]}),
                fact_texts=[x["text"] for x in chosen],
                fact_items=[(d, e[0]["content"]) for _, d, e in sorted(f_items, key=lambda x: x[0])])
    return items, info
