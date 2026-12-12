"""Round 49: a dated-event timeline appended to a packed reader context.

The reader misses of rounds 46-48 have the evidence in context; the reader gets the dates or the
count wrong. Messages name their events relative to the day they were said ("on July 17th", "last
Thursday", "two weeks ago", "2/5"). This tool resolves each such mention to a calendar date, using
the date of the session the message is in, and lists the mentions oldest first after the history,
so the reader reads event dates and their order instead of working them out:

    Dated events mentioned in the chats above (each date worked out from the message's session date; oldest first):
    - 2023/07/17 (Mon): "I attended a charity golf tournament on July 17th" (said 2023/11/29)

Only user messages are read. A sentence goes in when it holds a date expression; when there are more
than MAX_LINES, the ones sharing the most content words with the question are kept, then the list is
sorted by date. A resolved date is marked "about" when the expression is vague ("a few weeks ago").

usage: lme_timeline.py IN.jsonl OUT.jsonl     (prompts as made by lme_i1_batches / lme_i1_pack)
       lme_timeline.py --selftest
"""
import datetime as dt
import json
import re
import sys

MAX_LINES = 30
MAX_SENT = 260
HEADER = ("Calendar of dated mentions (an index into the chats above, not a summary): each line is a "
          "user message that names a date, with that date worked out from the message's session date, "
          "oldest first. Most events in the chats name no date and are not listed here, so answer from "
          "the chats themselves and use this only to place events in time:")

MONTHS = {m: i + 1 for i, m in enumerate(
    ["january", "february", "march", "april", "may", "june", "july", "august", "september",
     "october", "november", "december"])}
MONTHS.update({m[:3]: v for m, v in list(MONTHS.items())})
MONTHS["sept"] = 9
DAYS = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"]
NUM = {"a": 1, "an": 1, "one": 1, "two": 2, "three": 3, "four": 4, "five": 5, "six": 6, "seven": 7,
       "eight": 8, "nine": 9, "ten": 10, "a couple of": 2, "a couple": 2, "couple of": 2,
       "a few": 3, "few": 3, "several": 3}
FUTURE = re.compile(r"\b(will|going to|planning|plan to|next|upcoming|coming up|scheduled|"
                    r"looking forward|this coming)\b", re.I)
STOP = set("""a an the i my me we our you your to of in on at for and or but is was were be been am are
do did does have has had how what when where which who why many much it this that these those with
from about by as so if not no any some all can could would should will just than then there their
they them he she his her its into over after before since ever last first""".split())

MON_RE = "(" + "|".join(sorted(MONTHS, key=len, reverse=True)) + r")\.?"
ORD = r"(\d{1,2})(?:st|nd|rd|th)?"
PATS = [
    # March 3rd, March 3rd 2023, Mar 3
    ("md", re.compile(r"\b" + MON_RE + r"\s+" + ORD + r"\b(?:,?\s*(\d{4}))?", re.I)),
    # 3rd of March, 3 March
    ("dm", re.compile(r"\b" + ORD + r"\s+(?:of\s+)?" + MON_RE + r"\b(?:,?\s*(\d{4}))?", re.I)),
    # 2/5, 2/5/2023
    ("num", re.compile(r"(?<![\d/$.])(\d{1,2})/(\d{1,2})(?:/(\d{2,4}))?(?![\d/%])")),
    ("yday", re.compile(r"\b(yesterday|last night)\b", re.I)),
    ("today", re.compile(r"\b(today|this morning|tonight|earlier today)\b", re.I)),
    ("lastwd", re.compile(r"\blast\s+(" + "|".join(DAYS) + r")\b", re.I)),
    ("onwd", re.compile(r"\b(?:on|this past|past|this)\s+(" + "|".join(DAYS) + r")\b", re.I)),
    ("ago", re.compile(r"\b(\d+|a couple of|a couple|couple of|a few|few|several|an|a|one|two|three|"
                       r"four|five|six|seven|eight|nine|ten)\s+(day|week|month|year)s?\s+ago\b", re.I)),
    ("lastunit", re.compile(r"\b(last|this past)\s+(week|weekend|month)\b", re.I)),
    ("lastmon", re.compile(r"\b(?:last|in|this past|back in|earlier in|early|late|mid-?)\s+" + MON_RE +
                           r"\b(?!\s+\d)", re.I)),
]


def parse_session_date(s):
    return dt.datetime.strptime(s[:10], "%Y/%m/%d").date()


def fmt(d):
    return d.strftime("%Y/%m/%d (%a)")


def _md(month, day, year, sd, future):
    try:
        if year:
            return dt.date(int(year), month, day)
        d = dt.date(sd.year, month, day)
    except ValueError:
        return None
    # no year: the nearest such date on the side the sentence's tense points to
    if d > sd and not (future and (d - sd).days <= 200):
        d = d.replace(year=d.year - 1)
    elif d < sd and future and (sd - d).days > 160:
        d = d.replace(year=d.year + 1)
    return d


def resolve(kind, m, sd, future):
    """(date, approximate, label) for one match, or None."""
    g = m.groups()
    if kind == "md":
        return _md(MONTHS[g[0].lower().rstrip(".")], int(g[1]), g[2], sd, future), False, None
    if kind == "dm":
        return _md(MONTHS[g[1].lower().rstrip(".")], int(g[0]), g[2], sd, future), False, None
    if kind == "num":
        mo, da = int(g[0]), int(g[1])
        if not (1 <= mo <= 12 and 1 <= da <= 31):
            return None
        y = g[2]
        if y and len(y) == 2:
            y = "20" + y
        return _md(mo, da, y, sd, future), False, None
    if kind == "yday":
        return sd - dt.timedelta(days=1), False, None
    if kind == "today":
        return sd, False, None
    if kind in ("lastwd", "onwd"):
        wd = DAYS.index(g[0].lower())
        back = (sd.weekday() - wd) % 7
        if kind == "onwd" and future:
            fwd = (wd - sd.weekday()) % 7 or 7
            return sd + dt.timedelta(days=fwd), False, None
        if back == 0:
            back = 7
        return sd - dt.timedelta(days=back), False, None
    if kind == "ago":
        n = NUM.get(g[0].lower(), None) if not g[0].isdigit() else int(g[0])
        if not n or n > 30:
            return None
        unit = g[1].lower()
        days = {"day": 1, "week": 7, "month": 30, "year": 365}[unit] * n
        approx = unit != "day" or g[0].lower() in ("a few", "few", "several")
        return sd - dt.timedelta(days=days), approx, None
    if kind == "lastunit":
        unit = g[1].lower()
        if unit == "week":
            return sd - dt.timedelta(days=7), True, None
        if unit == "weekend":
            back = (sd.weekday() - 5) % 7 or 7
            return sd - dt.timedelta(days=back), False, "weekend of"
        if unit == "month":
            first = sd.replace(day=1) - dt.timedelta(days=1)
            return first.replace(day=1), False, "month"
    if kind == "lastmon":
        mo = MONTHS[g[0].lower().rstrip(".")]
        if g[0].lower() == "may" and not re.match(r"(last|in|back in|earlier in)\s", m.group(0), re.I):
            return None
        y = sd.year if mo <= sd.month or future else sd.year - 1
        return dt.date(y, mo, 1), False, "month"
    return None


SENT_RE = re.compile(r"(?<!\bSt\.)(?<!\bMr\.)(?<!\bMs\.)(?<!\bDr\.)(?<!\bMrs\.)(?<=[.!?])\s+|\n+")


def words(s):
    return {w for w in re.findall(r"[a-z0-9']+", s.lower()) if w not in STOP and len(w) > 2}


def mentions(text, session_date):
    """[(date, approx, label, sentence)] for one user message."""
    out = []
    sd = parse_session_date(session_date)
    for sent in SENT_RE.split(text):
        sent = sent.strip()
        if not sent or "|" in sent or sent.lower().startswith("assistant:"):
            continue
        future = bool(FUTURE.search(sent))
        spans, found = [], []
        for kind, pat in PATS:
            for m in pat.finditer(sent):
                if any(a < m.end() and m.start() < b for a, b in spans):
                    continue
                r = resolve(kind, m, sd, future)
                if r and r[0]:
                    spans.append((m.start(), m.end()))
                    found.append(r)
        for d, approx, label in found:
            s = sent if len(sent) <= MAX_SENT else sent[:MAX_SENT - 3].rstrip() + "..."
            out.append((d, approx, label, s))
    return out


SESSION_RE = re.compile(r"### Session \d+:\nSession Date: ([^\n]+)\nSession Content:\n\n(.*?)\n\n(?=### Session|\n?\nCurrent Date:)", re.S)


def timeline(prompt, question):
    q = words(question)
    rows = []
    seen = set()
    for date, content in SESSION_RE.findall(prompt):
        try:
            turns = json.loads(content)
        except json.JSONDecodeError:
            continue
        for t in turns:
            if t.get("role") != "user":
                continue
            for d, approx, label, s in mentions(t["content"], date):
                key = (d, s)
                if key in seen:
                    continue
                seen.add(key)
                rows.append((len(q & words(s)), d, approx, label, s, date[:10]))
    if not rows:
        return ""
    rows.sort(key=lambda r: -r[0])
    rows = sorted(rows[:MAX_LINES], key=lambda r: (r[1], r[5]))
    merged = []
    for r in rows:
        p = merged[-1] if merged else None
        if p and p[0][1] == r[1] and len(words(p[0][4]) & words(r[4])) >= 3:
            p[1] += 1
        else:
            merged.append([r, 1])
    lines = [HEADER]
    for (_, d, approx, label, s, said), times in merged:
        if label == "month":
            when = d.strftime("%Y/%m (%B)")
        elif label == "weekend of":
            when = "weekend of " + fmt(d)
        else:
            when = ("about " if approx else "") + fmt(d)
        again = "; mentioned %d times" % times if times > 1 else ""
        lines.append('- %s: "%s" (said %s%s)' % (when, s.replace('"', "'"), said, again))
    return "\n".join(lines)


def add(prompt, question):
    tl = timeline(prompt, question)
    if not tl:
        return prompt
    i = prompt.rindex("\n\nCurrent Date:")
    return prompt[:i] + "\n\n" + tl + "\n" + prompt[i:]


def _selftest():
    sd = "2023/11/29 (Wed) 03:31"
    got = {fmt(d) + ("~" if a else "") for d, a, _, _ in mentions(
        "I attended a charity golf tournament on July 17th. I ran last Thursday! "
        "I got them on 2/5. Two weeks ago I went hiking. I'm planning a trip on December 3rd.", sd)}
    want = {"2023/07/17 (Mon)", "2023/11/23 (Thu)", "2023/02/05 (Sun)", "2023/11/15 (Wed)~",
            "2023/12/03 (Sun)"}
    assert got == want, got
    assert not mentions("I may go there. I spent $5/6 days.", sd)
    p = ("History Chats:\n\n\n### Session 1:\nSession Date: 2023/11/29 (Wed) 03:31\nSession Content:\n\n"
         + json.dumps([{"role": "user", "content": "I ran the Run for the Cure on October 15th."}])
         + "\n\n\nCurrent Date: 2023/11/30 (Thu) 00:00\nQuestion: q?\nAnswer (step by step):")
    out = add(p, "When did I run the Run for the Cure?")
    assert '- 2023/10/15 (Sun): "I ran the Run for the Cure on October 15th." (said 2023/11/29)' in out, out
    assert out.endswith("Question: q?\nAnswer (step by step):")
    print("selftest ok")


def main():
    if sys.argv[1:] == ["--selftest"]:
        return _selftest()
    src, dst = sys.argv[1:3]
    n = changed = 0
    with open(src) as f, open(dst, "w") as g:
        for line in f:
            r = json.loads(line)
            q = r["prompt"].rsplit("Question: ", 1)[1].rsplit("\nAnswer (step by step):", 1)[0]
            p = add(r["prompt"], q)
            changed += p != r["prompt"]
            n += 1
            r["prompt"] = p
            g.write(json.dumps(r) + "\n")
    print("%d prompts, %d with a timeline" % (n, changed))


if __name__ == "__main__":
    main()
