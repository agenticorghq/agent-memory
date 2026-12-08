"""Reader-context annotations of round 25 (quality plan steps 1 and 2), on top of `lme_i3_pack`.

Step 1, relative dates (`rel`): every history item's date line also says how long before the
question it is, so the reader does not do date arithmetic:

    Session Date: 2023/05/14 (Sun) 00:00 (16 days before the current date)

Step 2, newest marks (`marks`): extracted facts that state the same claim (same subject and
predicate, case folded) are marked, the one with the latest date `(newest of N notes on this)` and
the others `(older; a newer note on this follows)`, so a knowledge-update reader takes the current
value. A fact item stays one assistant turn `Note: <fact text> <mark>`.

The official reader template is unchanged; only the history items' date lines and the fact notes
carry the annotations. `strip_date` and `strip_mark` undo them exactly, so the I3 dry-run checks run
on the annotated prompts (`lme_i3_batches`, MODE flags `rel` and `marks`).

`python3 lme_i4_pack.py` runs the self-test (no dataset needed).
"""
import datetime as dt

NOTE = "Note: "
NEWEST = " (newest of {} notes on this)"
OLDER = " (older; a newer note on this follows)"
REL_TAIL = " before the current date)"


def _parse(s):
    """'2023/05/20 (Sat) 02:21' -> naive datetime (the dataset's format, read as UTC)."""
    return dt.datetime.strptime(s[:10] + " " + s[-5:], "%Y/%m/%d %H:%M")


def age_phrase(date, question_date):
    """How long before the question an item is, in whole days."""
    days = (_parse(question_date).date() - _parse(date).date()).days
    if days == 0:
        return " (the same day as the current date)"
    if days == 1:
        return " (1 day" + REL_TAIL
    if days > 1:
        return " (%d days%s" % (days, REL_TAIL)
    return " (%d days after the current date)" % -days


def rel_date(date, question_date):
    return date + age_phrase(date, question_date)


def strip_date(line, question_date):
    """The dataset's date of an annotated date line; ValueError when the annotation is not the right one."""
    date = line[:22]
    if line != rel_date(date, question_date):
        raise ValueError("date annotation %r does not match %r" % (line, question_date))
    return date


def claim_key(fact):
    t = fact.get("triple")
    if not t or len(t) != 3 or not t[0] or not t[1]:
        return None
    return (" ".join(t[0].replace("_", " ").lower().split()), t[1].upper())


def fact_marks(facts):
    """{fact text: mark} for the facts that share a claim with another fact."""
    groups = {}
    for f in facts:
        k = claim_key(f)
        if k is not None and f.get("valid_from") is not None:
            groups.setdefault(k, []).append(f)
    out = {}
    for fs in groups.values():
        texts = {f["text"] for f in fs}
        if len(texts) < 2:
            continue
        newest = max(fs, key=lambda f: (f["valid_from"], f["rank"] * -1))
        for f in fs:
            out[f["text"]] = NEWEST.format(len(texts)) if f["text"] == newest["text"] else OLDER
    return out


def strip_mark(text):
    """The fact text of a marked note (unmarked text unchanged)."""
    if text.endswith(OLDER):
        return text[: -len(OLDER)]
    if text.endswith(" notes on this)") and " (newest of " in text:
        return text[: text.rindex(" (newest of ")]
    return text


def annotate(items, question_date, facts, rel=False, marks=False):
    """items: [(sort_key, date, entry)] as `lme_i3_pack.pack` returns them. Returns new items; the
    order keys are unchanged, so the history is in the same order."""
    mk = fact_marks(facts) if marks else {}
    out = []
    for key, date, entry in items:
        if mk and len(entry) == 1 and entry[0].get("role") == "assistant" and entry[0].get("content", "").startswith(NOTE):
            text = entry[0]["content"][len(NOTE):]
            if text in mk:
                entry = [{"role": "assistant", "content": NOTE + text + mk[text]}]
        out.append((key, rel_date(date, question_date) if rel else date, entry))
    return out


def _selftest():
    q = "2023/05/30 (Tue) 23:40"
    assert rel_date("2023/05/14 (Sun) 00:00", q) == "2023/05/14 (Sun) 00:00 (16 days before the current date)"
    assert rel_date("2023/05/29 (Mon) 10:00", q).endswith("(1 day before the current date)")
    assert rel_date("2023/05/30 (Tue) 08:00", q).endswith("(the same day as the current date)")
    assert rel_date("2023/06/02 (Fri) 08:00", q).endswith("(3 days after the current date)")
    for d in ("2023/05/14 (Sun) 00:00", "2023/05/30 (Tue) 08:00", "2023/06/02 (Fri) 08:00"):
        assert strip_date(rel_date(d, q), q) == d
    try:
        strip_date("2023/05/14 (Sun) 00:00 (15 days before the current date)", q)
        raise AssertionError("a wrong annotation passed")
    except ValueError:
        pass
    day = 86_400_000
    facts = [
        {"rank": 1, "text": "The user lives in Denver.", "valid_from": 10 * day, "triple": ["User", "LIVES_IN", "Denver"]},
        {"rank": 2, "text": "The user moved to Austin.", "valid_from": 40 * day, "triple": ["user", "lives_in", "Austin"]},
        {"rank": 3, "text": "The user has a cat named Mochi.", "valid_from": 5 * day, "triple": ["User", "HAS_PET", "Mochi"]},
        {"rank": 4, "text": "The user likes jazz.", "valid_from": 5 * day, "triple": None},
    ]
    m = fact_marks(facts)
    assert m == {"The user lives in Denver.": OLDER, "The user moved to Austin.": " (newest of 2 notes on this)"}, m
    for t in m:
        assert strip_mark(t + m[t]) == t
    assert strip_mark("The user likes jazz.") == "The user likes jazz."
    items = [((1,), "2023/05/14 (Sun) 00:00", [{"role": "assistant", "content": NOTE + "The user lives in Denver."}]),
             ((2,), "2023/05/20 (Sat) 09:00", [{"role": "user", "content": "hi"}, {"role": "assistant", "content": "hello"}])]
    a = annotate(items, q, facts, rel=True, marks=True)
    assert a[0][2][0]["content"] == NOTE + "The user lives in Denver." + OLDER
    assert a[1][2] == items[1][2] and a[1][1].endswith("(10 days before the current date)")
    assert annotate(items, q, facts) == items
    print("lme_i4_pack self-test passed")


if __name__ == "__main__":
    _selftest()
