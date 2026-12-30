#!/usr/bin/env python3
"""Teach a verifier that a memory about the right thing can still lack the answer.

    contrast.py --base <verifier> --out <dir>

`answerability/memories.txt` holds statements with questions that they answer and questions that they only seem to
answer. Each of the latter comes with its answer: a sentence to add, the same statement with the answer in it, or an
optional part of the statement. So the same question meets a memory that answers it and almost the same memory that doesn't. Neither the subject
nor the wording of the question tells the two apart, only whether the answer is there.

The questions of `open_data.py` give more of the same from news. Everything else that the verifier does (kinds of query, two
memories with each other, comparisons of events) is kept with some of the pairs of `start.py`. Where a pair has no label, the answer of
the verifier that training starts from is the one to learn. The word vectors stay as they are. `answerability/dev.txt`, `banks-dev.txt`, `phrases-dev.txt`
and `intent-dev.txt` are only used to measure, and no persona or benchmark file is read.
"""

from __future__ import annotations

import argparse
import json
import random
import re
import sys
import time
import zlib
from pathlib import Path

import torch
import torch.nn.functional as F
from transformers import AutoTokenizer, get_cosine_schedule_with_warmup

import answerability as task
import open_data
import train as base
from distill import as_stored, keep, phrases, save
from public_data import CACHE, SENTENCES
from thinned import load, words

sys.path.insert(0, str(Path(__file__).parent.parent / "train-slots"))
import fit as slots  # noqa: E402

ABSENT, SUPPORTS = task.ABSENT, task.SUPPORTS
# The answer to learn is the one of the verifier that training starts from.
OWN = -1
# Questions about a time to come. The date of a past event, which Recall shows with it, does not answer them.
NEXT = re.compile(r"^when (is|are|will|does|do|can|must|may|should|would)\b", re.I)


# An optional part of a statement. The first one answers the first open question, and so on.
PART = re.compile(r"<([^<>]*)>")
# An added sentence that begins with one of these can also follow a semicolon.
JOINS = set("It They The There This That On In At For From Since Before After Last Two Three".split())


def memories(path: Path):
    """Groups of statements about the same people: `statement | answered; … | open; …`. An open question is
    `question => sentence to add`, `question =>> statement with the answer in it`, or just the question if the statement
    has an optional `<part>` for it. Gives `(statement, answered, [(open, answer, whether it replaces the statement)])`."""
    yield from memories_in(path.read_text())


def english_memories(langs):
    """Without the statements that come too close to a sealed question across languages, if the verifier is for several."""
    return task.HERE / ("memories.txt" if langs == ["en"] else "memories-multi.txt")


def memories_in(text: str):
    for block in text.split("\n\n"):
        group = []
        for line in block.splitlines():
            if line and not line.startswith("#"):
                text, yes, no = line.split(" | ")
                if parts := PART.findall(text):
                    asked = [(q, part, False) for q, part in zip(no.split("; "), parts, strict=True)]
                else:
                    found = [re.split(r" =>(>?) ", q) for q in re.split(r"(?<=[^\w\s]); (?=[^a-z])", no)]
                    asked = [(q, answer, bool(whole)) for q, whole, answer in found]
                group.append((text, yes.split("; "), asked))
        if group:
            yield group


def across(path: Path, langs):
    """The groups of a file that has each of them in several languages, a line for every statement and language:
    `en | statement | …`. Gives them by the languages of the question and of the memory. The answers go with the memory."""
    by = {}
    for block in path.read_text().split("\n\n"):
        lines = [l.split(" | ", 1) for l in block.splitlines() if l and not l.startswith("#")]
        of = {lang: next(memories_in("\n".join(l for k, l in lines if k == lang)), []) for lang in langs}
        for asked, stored in ((a, b) for a in langs for b in langs):
            pair = [
                (text, yes, [(q, answer, whole) for (q, _, _), (_, answer, whole) in zip(no, own, strict=True)])
                for (_, yes, no), (text, _, own) in zip(of[asked], of[stored], strict=True)
            ]
            if pair:
                by.setdefault((asked, stored), []).append(pair)
    return by


def examples(langs, copies: float, rng: random.Random):
    """The pairs of all statements in `langs`. Fewer copies of those across languages, and fewest of what a machine translated."""
    n = lambda share: max(1, round(copies * share))
    out = contrasted(list(memories(english_memories(langs))), n(1), rng)
    out += mentions(task.HERE / "mentions.txt", langs, n(3), rng)
    for name, share in (("reworded.txt", 3), ("reworded-auto.txt", 2)):  # A machine translated the second one.
        out += reworded(task.HERE / name, langs, n(share), rng)
    if langs != ["en"]:
        for name, within, apart in (("memories-across.txt", 1, 0.6), ("memories-auto.txt", 0.4, 0.2)):
            for (asked, stored), groups in across(task.HERE / name, langs).items():
                if (asked, stored) != ("en", "en"):  # These are among those above.
                    out += contrasted(groups, n(within if asked == stored else apart), rng, asked, stored)
    return out


# Spanish and Portuguese join a preposition and the article after it.
JOINED = [
    (re.compile(rf"\b({a}) ({b}) ", re.I), c)
    for a, b, c in (
        ("de", "el", "del"), ("a", "el", "al"),
        ("de", "o", "do"), ("de", "a", "da"), ("de", "os", "dos"), ("de", "as", "das"),
        ("em", "o", "no"), ("em", "a", "na"), ("em", "os", "nos"), ("em", "as", "nas"),
        ("a", "o", "ao"), ("a", "a", "à"), ("a", "os", "aos"), ("a", "as", "às"),
        ("por", "o", "pelo"), ("por", "a", "pela"), ("por", "os", "pelos"), ("por", "as", "pelas"),
    )
]  # fmt: skip


def cases(model, tok):
    """The people and teams of `people.py`, with how much the model likes each note as an answer to each question."""
    out = [json.loads(line) for line in (CACHE / "people.jsonl").read_text().splitlines()]
    asks = [case["en"]["yes"] + [q for q, _ in case["en"]["no"]] for case in out]
    pairs = [(q, note, 0) for case, ask in zip(out, asks) if len(case["p"]) > 1 for note in case["en"]["notes"] for q in ask]
    likes = iter(task.predict(model, task.encode(tok, pairs), tok.pad_token_id).softmax(-1)[:, SUPPORTS].tolist())
    for case, ask in zip(out, asks):
        case["likes"] = [[next(likes) for _ in ask] for _ in case["p"]] if len(case["p"]) > 1 else [[0.5] * len(ask)]
    return out


def people(cases, langs, rng: random.Random, words: bool = False):
    """Questions about people and teams with a few notes each. A question without an answer comes with one of the
    notes that the model before this training likes best, and with its answer added to that note. An answered one comes with the note
    that answers and mostly also with another one. With `words`, search words also come with notes about something else altogether."""
    apart = [(a, b) for a in langs for b in langs if a != b]
    first = sorted({name.split()[0] for name in task.NAMES})
    named = re.compile(r"\b(" + "|".join(first) + r")\b(?: [A-ZÀ-Ý][\w'’]+)?")
    alone = {l: [n for c in cases if len(c["p"]) == 1 for n in c[l]["notes"] if len(set(named.findall(n))) == 1] for l in langs}
    notes_of = {l: [n for c in cases for n in c[l]["notes"]] for l in langs}
    stems = lambda text: {w[:5] for w in re.findall(r"\w{4,}", text.lower())}
    out, (around, lists) = [], frames()
    end = lambda text: text + ("" if text[-1] in ".!?" else ".")
    for case in (case for case in cases for _ in range(case["times"])):
        p, count, n = case["p"], len(case["p"]), len(case["en"]["yes"])
        asked, stored = rng.choice(apart) if apart and rng.random() < 0.4 else [rng.choice([langs[0], *langs])] * 2
        ask, notes, no = case[asked]["yes"] + [q for q, _ in case[asked]["no"]], case[stored]["notes"], case[stored]["no"]
        rows = []
        for k in rng.sample(range(len(ask)), min(len(ask), 9 if count > 1 else 6)):
            if words and ask[k][-1] not in ".?!":
                rows += [(ask[k], n, ABSENT) for n in rng.sample(notes_of[stored], 2) if not stems(n) & stems(ask[k])]
            # A larger model judged some of the cases: only its clear verdicts count.
            has = [i for i in range(count) if p[i][k] >= (0.5 if k < n else 0.9)]
            lacks = [i for i in range(count) if p[i][k] < (0.02 if k < n else 0.1)]
            lacks.sort(key=lambda i: -case["likes"][i][k] * rng.random())
            if has:
                rows.append((ask[k], notes[rng.choice(has)], SUPPORTS))
            elif k >= n and len(lacks) == count:
                with_answer = end(notes[lacks[0]]) + " " + no[k - n][1]
                rows += [(ask[k], notes[lacks[0]], ABSENT), (ask[k], with_answer, SUPPORTS)]
                others = [j for j in range(n, len(ask)) if j != k and p[lacks[0]][j] < 0.1]
                if others and rng.random() < 0.5:
                    rows.append((ask[rng.choice(others)], with_answer, ABSENT))
                lacks = lacks[1:]
            if lacks and rng.random() < 0.6:
                rows.append((ask[k], notes[lacks[0]], ABSENT))
            elif count == 1 and rng.random() < 0.4 and len(set(named.findall(ask[k]))) == 1:  # a note about something else, with the same name
                other = rng.choice(alone[stored])
                who = named.search(other)
                if other != notes[0]:
                    rows.append((named.sub(lambda _: who[1] if rng.random() < 0.7 else who[0], ask[k]), other, ABSENT))
        for q, text, label in rows:
            if (q[-1] == "?" or not words) and rng.random() < 0.2:
                q = framed(q, rng.choice(around[asked]), lists, rng)
            q = q[: -1 if q[-1] == "?" and rng.random() < 0.12 else None]
            out.append((q, text if task.WHEN.match(q) and not NEXT.match(q) else as_stored(text, rng), label))
    return out


# From here on a label is a chance that the memory answers, in thousandths, and not a class.
CHANCE = 1000


def judged(path: Path, times: int, rng: random.Random):
    """Notes about one subject with questions, where a larger model said how likely each note answers each question. A question comes with the note
    that answers it best and with another one that the verifier likes too, now and then with both in one or with a note in front of the question."""
    out, (around, lists) = [], frames()
    for case in (json.loads(line) for line in path.read_text().splitlines()):
        langs = list(case["said"])
        for _ in range(times):
            asked, stored = rng.sample(langs, 2) if len(langs) > 1 and rng.random() < 0.4 else [rng.choice([langs[0], *langs])] * 2
            notes, asks = case["said"][stored]["notes"], case["said"][asked]["asked"]
            for k, q in enumerate(asks):
                if max(row[k] for row in case["p"]) < 0.5 and rng.random() < 0.4:  # Most questions have no answer; a third of the pairs should have one.
                    continue
                p, likes = [row[k] for row in case["p"]], [row[k] for row in case["likes"]]
                best = max(range(len(notes)), key=lambda i: (p[i] > 0.5, p[i] + likes[i] * rng.random()))
                rows = [(notes[best], p[best])]
                others = [i for i in range(len(notes)) if i != best]
                if others and rng.random() < 0.6:
                    i = max(others, key=lambda i: (likes[i] + 0.01) * rng.random())
                    rows.append((notes[i], p[i]))
                    if rng.random() < 0.2:
                        two = rng.sample([best, i], 2)
                        rows.append((" ".join(notes[j] if notes[j][-1] in ".!?" else notes[j] + "." for j in two), max(p[best], p[i])))
                if rng.random() < 0.12:
                    q = framed(q, rng.choice(around[asked]), lists, rng)
                q = q[: -1 if q[-1] == "?" and rng.random() < 0.1 else None]
                for text, chance in rows:
                    out.append((q, text if task.WHEN.match(q) and not NEXT.match(q) else as_stored(text, rng), CHANCE + round(1000 * chance)))
                if rng.random() < 0.1 and p[best] < 0.5:  # what the question says itself is no answer to it
                    out.append((f"{notes[best]} {q}", notes[best], CHANCE + round(1000 * p[best])))
    return out


def leave_out(parts, listed: Path):
    """Without the pairs that say the same as a listed line (`file:line` in `answerability/`, from `overlap.py --drop`), whatever names they have. Lines
    aren't deleted from the files, since others point to them by their position. Gives how many pairs went from each part."""
    texts, where = set(), {}
    for place in listed.read_text().split():
        name, number = place.rsplit(":", 1)
        where.setdefault(name.split("answerability/")[-1], []).append(int(number) - 1)
    for name, numbers in where.items():
        lines = (task.HERE / name).read_text().split("\n")
        for line in (lines[i] for i in numbers):
            strings = re.findall(r'"((?:[^"\\]|\\.)*)"', line) if name.endswith("jsonl") else re.split(r" \| |; | =>>? ", line)
            texts |= {re.sub(r"^[-?!=+] | @[\d,]+$", "", json.loads(f'"{t}"') if name.endswith("jsonl") else t).strip() for t in strings}
    if (CACHE / "people.jsonl").exists():  # The same in other languages.
        for case in map(json.loads, (CACHE / "people.jsonl").read_text().splitlines()):
            said = {lang: case[lang]["notes"] + case[lang]["yes"] + [q for q, _ in case[lang]["no"]] for lang in case if lang not in ("p", "times")}
            texts |= {other[i] for i, text in enumerate(said["en"]) if text in texts for other in said.values()}
    starts, bare = {}, lambda word: word.strip(".,;:?!¿¡\"'()“”")
    for text in texts:
        if len(text.split()) < 4:
            continue
        fixed = [part.strip(" .?¿!") for part in re.split(r"\{\w\}|[<>]", text.lower())]
        longest = [bare(w) for w in max(fixed, key=len).split()]
        longest = longest[0 if fixed[0] and longest[0] == bare(fixed[0].split()[0]) else 1 :]  # after a gap the first word may be the end of one
        if sum(len(part.split()) for part in fixed) >= 4 and len(longest) >= 3:
            starts.setdefault(tuple(longest[:3]), []).append(re.compile(".{0,40}?".join(re.escape(part) for part in fixed if part)))

    def close(text):
        text = text.lower()
        words = [bare(w) for w in text.split()]
        return any(rx.search(text) for i in range(len(words) - 2) for rx in starts.get(tuple(words[i : i + 3]), ()))

    known, lost = {}, {}
    for name, rows in parts.items():
        for text in {t for q, text, _ in rows for t in (q, text)} - known.keys():
            known[text] = close(text)
        parts[name] = [r for r in rows if not known[r[0]] and not known[r[1]]]
        lost[name] = len(rows) - len(parts[name])
    return lost


def documents(path: Path, count: int, rng: random.Random):
    """Long questions that people wrote about documents (`documents.py`): with the sentences that answer them, with these without the answer, and with
    others of the document, also some that have no word of the question. Otherwise the shared words alone would tell the answered ones."""
    out, (around, lists) = [], frames()
    cases = [json.loads(line) for line in path.read_text().splitlines()]
    for case in rng.sample(cases, min(count, len(cases))):
        lang = "en"
        if "en" in case:  # Translated: the question often in another language than the document.
            lang = rng.choice(list(case))
            case = case[rng.choice(list(case))] | {"q": case[lang]["q"]}
        rows = [(case["yes"], SUPPORTS)] if "yes" in case else []
        rows += [(case["cut"], ABSENT)] if "cut" in case else []
        pools = [pool for pool in (case.get("near"), case["close"], case["any"]) if pool]
        for _ in range(min(rng.choice((1, 1, 2)), len(pools))):
            text = rng.choice(rng.choice(pools))
            if rng.random() < 0.35:
                more = rng.choice(rng.choice(pools))
                text = text if more == text or len(text + more) > 420 else f"{text} {more}"
            rows.append((text, ABSENT))
        if "yes" in case and pools and rng.random() < 0.2:
            more = rng.choice(rng.choice(pools))
            if len(case["yes"] + more) < 420:
                rows[0] = (" ".join(rng.sample([case["yes"], more], 2)), SUPPORTS)
        q = framed(case["q"], rng.choice(around[lang]), lists, rng) if rng.random() < 0.1 else case["q"]
        q = q[: -1 if q[-1] == "?" and rng.random() < 0.1 else None]
        for text, label in rows:
            out.append((q, text if task.WHEN.match(q) and not NEXT.match(q) else as_stored(text, rng), label))
    return out


# Words that begin with a capital letter in one language and are no names.
DATES = set("Monday Tuesday Wednesday Thursday Friday Saturday Sunday January February March April May June July August September October November December".split())
ACCORDING = {"en": "According to {X}, ", "es": "Según {X}, ", "pt": "Segundo {X}, "}


def named_in(path: Path):
    """The names of each kind, and the blocks: `(kind, values by language, {lang: (statements, questions)})`."""
    names, blocks = {}, []
    for block in path.read_text().split("\n\n"):
        lines = [line for line in block.splitlines() if not line.startswith("#")]
        if " | " in lines[0]:
            names = {kind: of.split("; ") for kind, of in (line.split(" | ") for line in lines)}
            continue
        said = {lang: rest for lang, *rest in (line.split(" | ") for line in lines[1:])}
        values = [dict(zip(("en", "es", "pt"), v.split(" = "), strict=True)) for v in said.pop("V")[0].split("; ")]
        blocks.append((lines[0], values, {lang: [part.split("; ") for part in parts] for lang, parts in said.items()}))
    return names, blocks


def another(name: str, names, rng: random.Random):
    """Another name, now and then one that looks alike or that nobody has."""
    r = rng.random()
    if r < 0.15:
        made = "".join(rng.choice("b br c d dr f g gr h k l m n p r s st t tr v z".split()) + rng.choice("a e i o u ai ei ou".split()) for _ in range(rng.choice((2, 2, 3)))) + rng.choice(["", "n", "r", "s", "l"])
        return made if name[0].islower() else made.capitalize()
    alike = [n for n in names if n != name and n[:2] == name[:2]] if r < 0.4 else []
    return rng.choice(alike or [n for n in names if n != name])


def named(path: Path, langs, count: int, rng: random.Random):
    """What is said about one person, project, server or customer answers no question about another one, whatever they are called."""
    names, blocks = named_in(path)
    of_kind = {kind: [b for b in blocks if b[0] == kind] for kind in names}
    out = []
    while len(out) < count:
        kind, values, said = block = rng.choice(blocks)
        asked = rng.choice(langs)
        stored = asked if rng.random() < 0.65 else rng.choice(langs)
        x = rng.choice(names[kind])
        x, y = (another(x, names[kind], rng), x) if rng.random() < 0.1 else (x, another(x, names[kind], rng))

        def say(name, value, block=block):
            text = rng.choice(block[2][stored][0]).replace("{V}", value[stored])
            for apart, joined in JOINED if stored != "en" else ():
                text = apart.sub(lambda g: (joined[0].upper() if g[1][0].isupper() else joined[0]) + joined[1:] + " ", text)
            text = text.replace("{X}", name)
            return text if text.startswith(name) else text[0].upper() + text[1:]

        v, w = rng.sample(values, 2)
        q = rng.choice(said[asked][1]).replace("{X}", x)[: -1 if rng.random() < 0.12 else None]
        right, other = say(x, v), say(y, w)
        out += [(q, right, SUPPORTS), (q, other, ABSENT)]
        about = rng.choice([b for b in of_kind[kind] if b is not block] or [block])
        r = rng.random()
        if r < 0.3:
            out.append((q, ACCORDING[stored].replace("{X}", x) + (other if other.startswith(y) else other[0].lower() + other[1:]), ABSENT))
        elif about is not block and r < 0.7:
            more = say(x, rng.choice(about[1]), about)
            out.append((q, more if r < 0.5 else " ".join(rng.sample([other, more], 2)), ABSENT))
        elif r > 0.85:
            out.append((q, " ".join(rng.sample([right, other], 2)), SUPPORTS))
    return [(q, as_stored(text, rng), label) for q, text, label in out]


def renamed(rows, names, count: int, rng: random.Random):
    """Answered questions with a name in them that the memory has too: with another name in the memory it answers no more, with the same
    other name in both it still does."""
    out = []
    for q, text, label in rng.sample(rows, len(rows)):
        if len(out) >= count:
            break
        shared = [w for w in re.findall(r"(?<=\w )[A-ZÀ-Ý][\w’-]+", q) if w not in DATES and re.search(rf"\b{w}\b", text)]
        if label != SUPPORTS or not shared:
            continue
        old = rng.choice(shared)
        name = re.compile(rf"\b{re.escape(old)}\b(?: [A-ZÀ-Ý][\w’]+)?")
        new, other = (another(old, names, rng) for _ in range(2))
        out += [(q, name.sub(new, text), ABSENT), (name.sub(other, q), name.sub(other, text), SUPPORTS)]
    return out


def mentions(path: Path, langs, copies: int, rng: random.Random):
    """A thing named in full in the question and in short in the memory, which still answers, and memories about another
    thing of the kind or with the other statement, which don't. Half of the pairs are answered. In several languages, some of the
    questions are in another one than the memory."""
    out = []
    for block in path.read_text().split("\n\n"):
        of = {}
        for line in block.splitlines():
            if line and not line.startswith("#"):
                lang, names, *parts = line.split(" | ")
                of.setdefault(lang, []).append((names.split("; "), [(parts[k], parts[k + 1].split("; ")) for k in (0, 2)]))
        here = [l for l in of if l in langs]
        for lang, i in [(l, i) for l in here for i in range(len(of[l])) for _ in range(copies)]:
            stored = lang if len(here) < 2 or rng.random() < 0.75 else rng.choice([l for l in here if l != lang])
            n, m = (name if rng.random() < 0.5 else name.split()[0] for name in rng.sample(task.NAMES, 2))

            def said(text, l, thing):
                text = text.replace("{X}", of[l][i][0][thing])
                if l != "en":
                    for apart, joined in JOINED:
                        text = apart.sub(lambda g: (joined[0].upper() if g[1][0].isupper() else joined[0]) + joined[1:] + " ", text)
                text = text.replace("{N}", n).replace("{M}", m)
                return re.sub(r"\w", lambda g: g[0].upper(), text, count=1)

            full, short, other = range(3)
            for k in (0, 1):
                asked = of[lang][i][1][k][1]
                q, named = rng.choice(asked), rng.choice([q for q in asked if "{X}" in q])
                right, wrong = of[stored][i][1][k][0], of[stored][i][1][1 - k][0]
                out += [
                    (said(q, lang, full), said(right, stored, short), SUPPORTS),
                    (said(q, lang, full), said(wrong, stored, short), ABSENT),
                    (said(q, lang, full), said(right, stored, full), SUPPORTS)
                    if rng.random() < 0.5
                    else (said(q, lang, short), said(right, stored, full), SUPPORTS),
                    (said(named, lang, full), said(right, stored, other), ABSENT),
                ]
    return out


def reworded(path: Path, langs, copies: int, rng: random.Random):
    """Questions that use other words than the memory that answers them, each also with a memory about the same that doesn't. In several
    languages, half of the questions are in another one than the memory."""
    out = []
    for block in path.read_text().split("\n\n"):
        of = {}
        for line in block.splitlines():
            if line and not line.startswith("#"):
                lang, right, asked, wrong = line.split(" | ")
                of.setdefault(lang, []).append((right, asked.split("; "), wrong))
        here = [l for l in of if l in langs]
        for lang, i in [(l, i) for l in here for i in range(len(of[l])) for _ in range(copies)]:
            stored = lang if len(here) < 2 or rng.random() < 0.5 else rng.choice([l for l in here if l != lang])
            n, m = (name if rng.random() < 0.5 else name.split()[0] for name in rng.sample(task.NAMES, 2))
            right, _, wrong = of[stored][i]
            for q in of[lang][i][1]:
                out += [tuple(s.replace("{N}", n).replace("{M}", m) for s in (q, text)) + (label,) for text, label in ((right, SUPPORTS), (wrong, ABSENT))]
    return out


def told(text: str, no, rng: random.Random):
    """A statement with some of its answers, and which ones these are."""
    if PART.search(text):
        has = rng.sample(range(len(no)), rng.randint(0, len(no)))
        for k, (_, part, _) in enumerate(no):
            text = text.replace(f"<{part}>", part if k in has else "", 1)
        return text, has
    has = rng.sample(range(len(no)), min(rng.choice([0, 1, 1, 2, 2, 3]), len(no)))
    whole = [k for k in has if no[k][2]][:1]
    has = whole + [k for k in has if not no[k][2]]
    text = no[whole[0]][1] if whole else text
    for k in has[len(whole) :]:
        more = no[k][1]
        if text[-1] == "." and more.split()[0] in JOINS and rng.random() < 0.35:
            text = f"{text[:-1]}; {more[0].lower()}{more[1:]}"
        else:
            text = f"{text}{'' if text[-1] in '.!?' else '.'} {more}"
    return text, has


def frames():
    """What people put around a question without changing its answer, by language, and the lists that fill the gaps in it."""
    by, lists = {}, {"W": [name.split()[0] for name in task.NAMES]}
    for line in (task.HERE / "frames.txt").read_text().splitlines():
        if line and not line.startswith("#"):
            first, *rest = line.split(" | ")
            if first.startswith("= "):
                lists[first[2:]] = rest
            else:
                by.setdefault(first, []).append(rest[0])
    return by, lists


def framed(q: str, frame: str, lists, rng: random.Random):
    """The question in its frame. After a comma it goes on with a small letter, unless a name comes first."""
    for gap, values in lists.items():
        frame = frame.replace(f"{{{gap}}}", rng.choice(values))
    inside = q if ", {q}" not in frame or q[0] == "{" else re.sub(r"\w", lambda m: m[0].lower(), q, count=1)
    text = frame.replace("{q?}", q.rstrip("?")).replace("{q}", inside)
    return re.sub(r"(?:^|(?<=[.?] ))\w", lambda m: m[0].upper(), text)


def referred(text: str, lang: str, rng: random.Random):
    """People name someone once and go on with "she", or in Spanish and Portuguese with the verb alone."""
    first, dot, rest = text.partition(". ")
    if not dot or "{N}" not in first or "{M}" in first:
        return text
    if lang != "en":
        return first + dot + re.sub(r"^\{N\} (?![yeo] )(\w)", lambda m: m[1].upper(), rest)
    who, whose = rng.choice([("She", "Her"), ("He", "His")])
    return first + dot + re.sub(r"^\{N\}('s)? (?!and |or )", lambda m: (whose if m[1] else who) + " ", rest)


def contrasted(groups, copies: int, rng: random.Random, lang: str = "en", stored: str = "en"):
    """Questions with memories that have the answers to some of them, and with other memories about the same people.

    Each open question should come about as often with a memory that answers it as with its near miss. Otherwise the
    verifier learns the answer from the kind of question."""
    out, (around, lists) = [], frames()
    # Answers inside the sentence are harder to learn than added ones, so those statements are used twice as often.
    inside = lambda group: any(PART.search(text) or any(whole for *_, whole in no) for text, _, no in group)
    groups = [g for g in groups for _ in range(2 if inside(g) else 1)]
    for group in groups * copies:
        n, m = (name if rng.random() < 0.5 else name.split()[0] for name in rng.sample(task.NAMES, 2))
        fill = lambda s: s.replace("{N}", n).replace("{M}", m)
        texts, known = [], []
        for text, _, no in group:
            text, has = told(text, no, rng)
            if rng.random() < 0.5:
                text = referred(text, stored, rng)
            known.append(has)
            texts.append(fill(text))
        if rng.random() < 0.4:  # Questions often use only the first name.
            n, m = n.split()[0], m.split()[0]
        for i, (_, yes, no) in enumerate(group):
            others = texts[:i] + texts[i + 1 :]
            text = texts[i]
            if others and rng.random() < 0.2:
                text = " ".join(rng.sample([text, rng.choice(others)], 2))
            still_open = [q for k, (q, _, _) in enumerate(no) if k not in known[i]]
            asked = [(q, SUPPORTS) for q in rng.sample(yes, min(2, len(yes))) + [no[k][0] for k in known[i][:3]]]
            asked += [(q, ABSENT) for q in rng.sample(still_open, min(max(1, len(known[i])), 3, len(still_open)))]
            if rng.random() < 0.3:  # Two questions in one. A memory that answers either is worth returning.
                two = rng.sample(asked, 2)
                asked.append((task.joined(lang, *(q for q, _ in two)), max(label for _, label in two)))
            for q, label in asked:
                if q[-1] == "?" and rng.random() < 0.2:
                    q = framed(q, rng.choice(around[lang]), lists, rng)
                q = fill(q)[: -1 if rng.random() < 0.12 else None]
                # Recall shows the date of an event. It answers when something happened, and no label here says so.
                past = task.WHEN.match(q) and not NEXT.match(q)
                shown = (lambda s: s) if past else (lambda s: as_stored(s, rng))
                out.append((q, shown(text), label))
                if past and text[0] != "[" and rng.random() < 0.2:
                    out.append((q, task.dated(text, rng), OWN))
                if others and rng.random() < 0.45:
                    other = rng.choice(others)
                    if other not in text:
                        out.append((q, shown(other), ABSENT))
    return out


def passages(rows, count: int, rng: random.Random):
    """Questions with one to three sentences: those with the answer, and the ones without it that come closest."""
    stop = set("and are did does for from had has have her his how its many much not that the their was were what when where which who why with".split())
    words = lambda s: set(re.findall(r"\w{3,}", s.lower())) - stop

    def around(sentences, k):
        a = b = k
        for _ in range(rng.choice([0, 0, 1, 1, 2])):
            x = rng.choice([x for x in (a - 1, b + 1) if 0 <= x < len(sentences)] or [k])
            if len(" ".join(sentences[min(a, x) : max(b, x) + 1])) > 330:
                break
            a, b = min(a, x), max(b, x)
        return " ".join(sentences[a : b + 1])

    out = []
    for r in rng.sample(rows, min(count, len(rows))):
        q, sentences = r["question"].strip(), [s for s in SENTENCES.split(r["context"]) if s]
        own = r.get("own", q)  # The question in the language of the text.
        fit = [k for k, s in enumerate(sentences) if 25 <= len(s) <= 330]
        closest = lambda ks: max(ks, key=lambda k: len(words(own) & words(sentences[k])) + rng.random() / 2)
        if not r["answers"]["text"]:
            if fit:
                out.append((q, around(sentences, closest(fit)), ABSENT))
            continue
        answer = r["answers"]["text"][0]
        found = task.sentence_at(r["context"], r["answers"]["answer_start"][0])
        at = next((k for k in fit if found and sentences[k] == found[1]), None)
        if at is None:
            continue
        out.append((q, around(sentences, at), SUPPORTS))
        without = [k for k in fit if answer.lower() not in sentences[k].lower()]
        if without and rng.random() < 0.5:
            text = around(sentences, closest(without))
            if answer.lower() not in text.lower():
                out.append((q, text, ABSENT))
    return out


def sentences(rows, count: int, rng: random.Random):
    """Single sentences with the questions that they answer and those that another sentence of the paragraph answers."""
    paragraphs, out = {}, []
    for r in rows:
        if r["answers"]["text"]:
            paragraphs.setdefault(r["context"], []).append((r["question"].strip(), r["answers"]["text"][0], r["answers"]["answer_start"][0]))
    for context, asked in rng.sample(sorted(paragraphs.items()), len(paragraphs)):
        inside = {}
        for q, answer, start in asked:
            found = task.sentence_at(context, start)
            if found and 25 <= len(found[1]) <= 250:
                inside.setdefault(found[1], []).append((q, answer))
        if len(inside) < 2:
            continue
        for text, own in inside.items():
            others = [q for t, qs in inside.items() if t != text for q, answer in qs if answer.lower() not in text.lower()]
            n = min(len(own), len(others), 2)
            out += [(q, text, SUPPORTS) for q, _ in rng.sample(own, n)] + [(q, text, ABSENT) for q in rng.sample(others, n)]
        if len(out) >= count:
            break
    return out


def kept(langs, items, public, scale: float, rng: random.Random):
    """What the verifier does besides telling whether a memory answers a question. Where there is a label, it counts."""
    n = lambda k: int(k * scale)
    events, kinds = task.comparisons(langs, task.NAMES, n(60), rng)
    asked = task.intents(langs, items, public, kinds, rng)
    out = rng.sample(asked, min(len(asked), n(48000))) + events + phrases(langs, items, n(15000), rng)
    out += base.generate_synthetic_memory_pairs(rng, n(30000)) + base.generate_entity_bank_qa_calibration(rng, n(12000))
    out += task.nli(open_data.entailment("en"), n(24000), rng)
    if langs != ["en"]:
        out += base.generate_multilingual_memory_pairs(rng, n(30000))
        for lang in [*langs[1:], *open_data.others()]:
            out += task.nli(open_data.entailment(lang), n(12000 if lang in langs else 3000), rng)
    related = slots.pairs(slots.subjects(Path(slots.__file__).with_name("slots.txt")))
    alike = rng.sample(related, min(len(related), n(24000)))
    for rows in public:
        alike += task.statement_pairs(rows, n(16000) // len(public), rng)
    rows = out + [(r[0], r[1], OWN) for r in alike]
    return [r for r in rows if r[0].strip() and r[1].strip()]


def banks(path: Path):
    """`= name`, `+ statement`, then `? question | numbers of the statements that answer it` or `! question` without one."""
    for block in path.read_text().split("\n= ")[1:]:
        name, *lines = block.splitlines()
        texts = [l[2:] for l in lines if l.startswith("+ ")]
        asked = []
        for l in lines:
            if l.startswith("? "):
                q, right = l[2:].split(" | ")
                asked.append((q, {int(k) - 1 for k in right.split(",")}))
            elif l.startswith("! "):
                asked.append((l[2:], set()))
        yield name, (texts, asked)


def bank_checks(multi: bool):
    """The banks in English, and those that are there in more languages by whether question and memory share theirs."""
    english = dict(banks(task.HERE / "banks-dev.txt"))
    out = {"banks": list(english.values())}
    if multi:
        of = {}
        for name, bank in banks(task.HERE / "banks-dev-across.txt"):
            name, lang = name.split(" | ")
            of.setdefault(name, {"en": english[name]})[lang] = bank
        out["banks es, pt"] = [bank for by in of.values() for lang, bank in by.items() if lang != "en"]
        out["banks across"] = [(by[a][0], by[b][1]) for by in of.values() for a in by for b in by if a != b]
    return out


def ask_banks(name: str, model, tok, sets):
    """Every question with every statement about its person, as Recall asks them."""
    rows = [(q, text, 0) for texts, asked in sets for q, _ in asked for text in texts]
    p = task.predict(model, task.encode(tok, rows), tok.pad_token_id).softmax(-1)
    takes = iter(((p[:, 1] >= 0.25) & (p[:, 1] >= p[:, 3])).tolist())
    out = dict.fromkeys(("answered", "absent", "declined", "answerable"), 0)
    for texts, asked in sets:
        for _, right in asked:
            got = {k for k in range(len(texts)) if next(takes)}
            out["answerable" if right else "absent"] += 1
            out["declined"] += bool(right and not got & right)
            out["answered"] += bool(got and not right)
    print(f"  {name:12}", out, flush=True)
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--lang", default="en,es,pt", help="en trains on English only")
    ap.add_argument("--copies", type=float, default=2, help="times each statement is used, with other names and answers")
    ap.add_argument("--questions", type=int, default=3000, help="questions of `open_data.py`, shared by the languages")
    ap.add_argument("--across", type=float, default=0.5, help="public questions across languages, as a share of those within one")
    ap.add_argument("--kept", type=float, default=0.08, help="how much of the training for the other tasks to repeat")
    ap.add_argument("--people", action="store_true", help="also train on the people and teams of `people.py`")
    ap.add_argument("--phrases", type=int, default=0, help="more pairs of search words and what is said about them or something else")
    ap.add_argument("--judged", type=Path, help="notes and questions with the verdicts of a larger model")
    ap.add_argument("--without", type=Path, help="a list of lines (`file:line`) that say the same as a sealed set")
    ap.add_argument("--documents", type=Path, nargs="+", default=[], help="long questions about documents, from `documents.py`")
    ap.add_argument("--long", type=int, default=30000, help="how many of these questions to use")
    ap.add_argument("--times", type=int, default=6, help="times each of these is used")
    ap.add_argument("--share", type=float, default=1, help="how much to take of the memories, statements and people")
    ap.add_argument("--epochs", type=int, default=1)
    ap.add_argument("--lr", type=float, default=8e-5)
    ap.add_argument("--names", type=int, default=0, help="pairs in which only the name decides, made from `answerability/named.txt`, and as many from the other parts")
    ap.add_argument("--batch-size", type=int, default=48)
    ap.add_argument("--seed", type=int, default=11)
    ap.add_argument("--checkpoint", type=Path, help="where to keep the state of the run; it goes on from there if the file exists")
    args = ap.parse_args()
    langs = args.lang.split(",")
    multi = langs != ["en"]
    rng = random.Random(args.seed)
    torch.manual_seed(args.seed)
    torch.set_flush_denormal(True)
    tok = AutoTokenizer.from_pretrained(args.base)
    model = load(args.base, attn_implementation="eager")
    for module in model.modules():
        if isinstance(module, torch.nn.Dropout):
            module.p = 0.0

    dev = [i for i in task.read_items(task.HERE / "dev.txt") if i[0] in langs]
    checks = {l: task.handwritten([i for i in dev if i[0] == l], task.DEV_NAMES, 1, random.Random(1)) for l in langs}
    checks["phrases"] = phrases(langs, dev, 900, random.Random(4), "phrases-dev.txt")
    checks["mentions"] = mentions(task.HERE / "mentions-dev.txt", langs, 2, random.Random(5))
    checks["named"] = named(task.HERE / "named-dev.txt", langs, 900, random.Random(6))
    checks["reworded"] = reworded(task.HERE / "reworded-dev.txt", langs, 2, random.Random(5))
    pool = base.generate_disjoint_supersedes_eval(random.Random(1041)) + (base.generate_disjoint_multilingual_eval(random.Random(2041)) if multi else [])

    def evaluate():
        out = {k: task.report(k, model, tok, rows) for k, rows in checks.items()}
        out |= {k: ask_banks(k, model, tok, sets) for k, sets in bank_checks(multi).items()}
        out["two memories"] = task.relations("two memories", model, tok, pool)
        out["intent"] = task.kinds(model, tok, list(task.intent_dev(langs)))
        return out

    print("before:")
    report = {"args": {k: str(v) if isinstance(v, (Path, list)) else v for k, v in vars(args).items()}, "before": evaluate()}
    items = [i for l in langs for i in task.read_items(task.HERE / f"{l}.txt")]
    public = {l: open_data.questions(l) for l in langs}
    share = args.questions // len(langs)
    parts = {
        "memories": examples(langs, args.copies, rng),
        "questions": [r for l in langs for r in passages(public[l], share, rng) + sentences(public[l], share, rng)],
        "statements": task.handwritten(items, task.NAMES, 2, rng),
        "of a kind": task.siblings(langs, task.NAMES, {l: [q for i in items if i[0] == l for q in i[3]] for l in langs}, 4, rng),
        "kept": kept(langs, items, list(public.values()), args.kept, rng),
    }
    if args.phrases:
        parts["phrases"] = phrases(langs, items, args.phrases, rng)
    if args.people:
        parts["people"] = people(cases(model, tok), langs, rng, words=args.phrases > 0)
    if multi:
        other = [(a, b) for a in langs for b in langs if a != b]
        for asked, stored in other:
            rows = task.asked_in(public[stored], public[asked])
            n = int(args.questions * args.across) // len(other)
            parts["questions"] += passages(rows, n, rng) + sentences(rows, n, rng)
        parts["statements"] += [r for group in task.translated(items).values() for r in task.handwritten(group, task.NAMES, 1, rng)]
        parts["of a kind"] += task.siblings_across(task.NAMES, 4, rng)
    if args.names:
        parts["named"] = named(task.HERE / "named.txt", langs, args.names, rng)
        people_named = named_in(task.HERE / "named.txt")[0]["person"]
        parts["renamed"] = renamed(parts["memories"] + parts.get("people", []), people_named, args.names, rng)
    for k in ("memories", "statements", "people") if args.share < 1 else ():
        if k in parts:
            parts[k] = rng.sample(parts[k], round(len(parts[k]) * args.share))
    if args.documents:
        parts["documents"] = [r for path in args.documents for r in documents(path, args.long, rng)]
    if args.judged:
        parts["judged"] = judged(args.judged, args.times, rng)
        likely = sum(r[2] >= CHANCE + 500 for r in parts["judged"])
        print(f"  judged: {len(parts['judged'])} pairs, {likely} answered")
    if args.without:
        print("  left out:", leave_out(parts, args.without))
    for k, part in parts.items():
        print(f"  {k}: {len(part)} pairs, " + ", ".join(f"{sum(r[2] == c for r in part)} {name}" for c, name in ((1, "answered"), (0, "open"), (OWN, "as before"))), flush=True)
    rows = [r for part in parts.values() for r in part]
    encoded = task.encode(tok, rows, 192)
    label = torch.tensor([r[2] for r in rows])
    own = (label == OWN).nonzero()[:, 0].tolist()
    chance = ((label - CHANCE) / 1000).clamp(min=0) * 0.9625
    goal = torch.full((len(rows), len(base.LABELS)), 0.0075).scatter_(1, label.clamp(0, len(base.LABELS) - 1)[:, None], 0.97)
    soft = label >= CHANCE
    goal[soft] = 0.0075
    goal[soft, ABSENT] += 0.9625 - chance[soft]
    goal[soft, SUPPORTS] += chance[soft]
    goal[own] = task.predict(model, [encoded[i] for i in own], tok.pad_token_id).softmax(-1)

    words(model).requires_grad_(False)
    params = [p for p in model.parameters() if p.requires_grad]
    opt = torch.optim.AdamW(params, lr=args.lr, weight_decay=0.01)
    steps = args.epochs * ((len(rows) + args.batch_size - 1) // args.batch_size)
    sched = get_cosine_schedule_with_warmup(opt, steps // 20, steps)
    print(f"{len(rows)} pairs, {steps} steps", flush=True)
    t0, seen, total, each = time.time(), 0, 0.0, steps // args.epochs
    run = [args.lr, args.batch_size, args.epochs, zlib.crc32(repr(rows).encode())]
    if args.checkpoint and args.checkpoint.exists():
        saved = torch.load(args.checkpoint, weights_only=False)
        if saved["run"] != run:
            raise SystemExit(f"{args.checkpoint} is from another run")
        for part, name in ((model, "model"), (opt, "optimizer"), (sched, "schedule")):
            part.load_state_dict(saved[name])
        seen = saved["seen"]
        rng.setstate(saved["order"])
        print(f"going on after step {seen}", flush=True)

    def state(order):
        return {"model": model.state_dict(), "optimizer": opt.state_dict(), "schedule": sched.state_dict(), "seen": seen, "order": order, "run": run}

    for epoch in range(seen // each, args.epochs):
        model.train()
        order = rng.getstate()
        for idx in task.batches(encoded, args.batch_size, rng)[seen - epoch * each :]:
            with torch.autocast("cpu", torch.bfloat16):
                logits = model(**task.pad(encoded, idx, tok.pad_token_id)).logits.float()
            loss = F.kl_div(logits.log_softmax(-1), goal[idx], reduction="batchmean")
            loss.backward()
            torch.nn.utils.clip_grad_norm_(params, 1.0)
            opt.step()
            opt.zero_grad()
            sched.step()
            seen, total = seen + 1, total + loss.item()
            if seen % 250 == 0:
                print(f"  step {seen}/{steps} loss {total / 250:.4f} {time.time() - t0:.0f}s", flush=True)
                total = 0.0
                if args.checkpoint and seen % each:
                    keep(args.checkpoint, state(order))
        print(f"after epoch {epoch + 1} ({time.time() - t0:.0f}s):")
        report["after"] = evaluate()
        save(model, Path(args.base), Path(args.out), report)
        if args.checkpoint:
            keep(args.checkpoint, state(rng.getstate()))


if __name__ == "__main__":
    main()
