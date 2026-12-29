"""The examples that tell "about the right thing" from "states what was asked", and how to measure a verifier.

A verifier easily answers `supports` for a memory that names everything in the question but not the detail asked
for: "N asked the landlord for permission" for "Did the landlord agree?". These pairs are about that:

  * `answerability/{en,es,pt}.txt`: written by hand. One statement, questions that it answers and
    questions that only presuppose it. Many come in pairs, where a second statement does answer.
  * Public questions with their texts (`open_data.py`), in other languages by machine translation. The answer is cut out of its
    sentence, so the same sentence no longer answers. Another question about the same cut sentence
    stays answerable, so a hole in the text is no clue. The same sets give near misses: the sentence
    of the paragraph that is closest to the question and does not answer it.
  * The same statement about something else: `answerability/siblings.txt`, another person in the
    handwritten items, and another name in the public ones.
  * All of this again with the question in another language than the statement: translated statements
    (`answerability/across.txt`, `siblings-across.txt`) and the public questions in another language than their texts.
    Without pairs that do answer, a change of language becomes a sign of "no answer".

Others teach what kind of request a query is, in any language: a bare label, a question, a comparison of dates or a
request to browse (which a plain statement also is). Recall asks for it with the pair (query, "[intent]"), and the first
four classes stand for the kinds (`answerability/intent.txt`).

`start.py`, `contrast.py` and `distill.py` train with them. `answerability/dev.txt` and `intent-dev.txt` are only used to
measure, and no persona or benchmark file is read.
"""

from __future__ import annotations

import datetime as dt
import random
import re
from collections import defaultdict
from pathlib import Path

import torch

import open_data
import train as base
from public_data import SENTENCES

HERE = Path(__file__).parent / "answerability"
ABSENT, SUPPORTS = 0, 1
INTENT = "[intent]"
KINDS = ["browse", "label", "question", "comparison"]  # classes 0 to 3; the order of `QueryIntent`
NAMES = """Ingrid Solberg|Paulo Teixeira|Yara Haddad|Tom Whitlock|Beatriz Lozano|Kwame Asante|Lena Fischer|Marek Dvořák|
Sofia Marchetti|Arjun Pillai|Chloé Garnier|Tadeusz Wrona|Rosa Quintana|Emeka Obi|Hanae Mori|Luis Cordero|Greta Lindqvist|
Joana Pires|Callum Reid|Nadia Benali|Viktor Petrov|Thandi Nkosi|Andrés Molina|Zofia Kowal|Rui Carvalho|Ellen Baxter|
Farid Rahimi|Camila Duarte|Jonas Weber|Mei Tanaka|Olga Sidorova|Diego Fuentes|Aoife Brennan|Ibrahim Sesay|Renata Alves""".replace("\n", "").split("|")
DEV_NAMES = ["Petra Lindholm", "Goran Ilić", "Lucía Barrios", "Otis Freeman", "Marta Figueiredo", "Sven Aalto"]


def read_items(path: Path):
    """`[lang |] statement | answered; … | presupposed; …`"""
    for line in path.read_text().splitlines():
        parts = [p.strip() for p in line.split(" | ")]
        lang = parts.pop(0) if len(parts) == 4 else path.stem
        text, yes, no = parts
        yield lang, text, [q.strip() for q in yes.split(";")], [q.strip() for q in no.split(";")]


def dated(text: str, rng: random.Random, today: dt.date | None = None, ago: int | None = None) -> str:
    """The form in which Recall shows an event to the verifier (`decision/verify.rs`)."""
    ago = rng.choice([0, 1, 2, 3, 5, 9, 16, 40]) if ago is None else ago
    today = today or dt.date(2033, 1, 1) + dt.timedelta(days=rng.randrange(1000))
    rel = {0: "today", 1: "yesterday"}.get(ago, f"{ago} days ago")
    return f"[Event {rel} ({today - dt.timedelta(days=ago)}) | Today {today}] {text}"


# A question with two parts. A memory that answers one of them is worth returning.
AND = {"en": ", and ", "es": ", y ", "pt": ", e "}


def joined(lang: str, a: str, b: str) -> str:
    b = b.lstrip("¿")
    return a.rstrip("?") + AND[lang] + (b if b[0] == "{" else b[0].lower() + b[1:])


WHEN = re.compile(r"^(when|what (day|date|year)|which day|since when|how long ago|cuándo|¿cuándo|¿desde cuándo|¿qué día|quando|desde quando|em que dia|que dia)", re.I)


def handwritten(items, names, copies: int, rng: random.Random):
    rows, by = [], defaultdict(list)
    for lang, text, _, _ in items:
        by[lang].append(text)
    for lang, text, yes, no in items:
        texts = by[lang]  # Of one language: a statement in another one must not be a sign of "no answer".
        for _ in range(copies):
            n, m = rng.sample(names, 2)
            fill = lambda s: s.replace("{N}", n).replace("{M}", m)
            for q, y in [(q, SUPPORTS) for q in yes] + [(q, ABSENT) for q in no]:
                body = fill(text)
                # A dated event does say when, so only questions about other things keep their label.
                if rng.random() < 0.12 and not WHEN.match(q):
                    body = dated(body, rng)
                q = fill(q)
                if rng.random() < 0.15:
                    q = q.rstrip("?")
                rows.append((q, body, y))
            two = [(rng.choice(yes), rng.choice(no)), (rng.choice(no), rng.choice(yes)), rng.choices(no, k=2)]
            k, q, other = rng.randrange(3), rng.choice(yes), rng.choice(texts)
            if two[k][0] != two[k][1]:
                parts = fill(joined(lang, *two[k]))
                rows.append((parts, fill(text), ABSENT if k == 2 else SUPPORTS))
                rows += [(parts, fill(other), ABSENT)] * (other != text)
            if other != text:
                rows.append((fill(q), fill(other), ABSENT))
            if "{N}" in q and "{N}" in text:
                k = rng.choice([k for k in names if k not in (n, m)])
                rows.append((fill(q), text.replace("{N}", k).replace("{M}", m), ABSENT))
    return rows


def siblings(langs, names, others, copies: int, rng: random.Random):
    """A question about one thing with a statement about it, and with the same one about another thing.
    Some questions have a second part, from `others`."""
    rows = []
    for line in (HERE / "siblings.txt").read_text().splitlines():
        lang, *parts = line.split(" | ")
        if lang not in langs:
            continue
        things, values, statements, questions = (p.split("; ") for p in parts)
        for _ in range(copies * 4):
            n, m = rng.sample(names, 2)
            (x, y), (v, w) = rng.sample(things, 2), rng.sample(values, 2)

            def fill(s, thing, value=""):
                s = s.replace("{X}", thing).replace("{V}", value).replace("{N}", n).replace("{M}", m)
                return s[0].upper() + s[1:] if s[0].isalpha() else s

            for q in rng.sample(questions, 2):
                s = rng.choice(statements)
                q = q if rng.random() < 0.75 else joined(lang, q, rng.choice(others[lang]))
                q = fill(q, x)[: -1 if rng.random() < 0.15 else None]
                rows += [(q, fill(s, x, v), SUPPORTS), (q, fill(s, y, w), ABSENT)]
    return rows


def translated(items):
    """The handwritten items with the statement in another language than its questions, by the two languages."""
    of, by = defaultdict(list), defaultdict(list)
    for item in items:
        of[item[0]].append(item)
    for line in (HERE / "across.txt").read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            source, to, text = line.split(" | ")
            lang, n = source.split()
            if lang in of and to in of:
                by[lang, to].append((lang, text, *of[lang][int(n) - 1][2:]))
    return by


def siblings_across(names, copies: int, rng: random.Random):
    """As `siblings`, with a question in one language and the statement in another."""
    rows, order = [], ["en", "es", "pt"]
    text = "\n".join(l for l in (HERE / "siblings-across.txt").read_text().splitlines() if not l.startswith("#"))
    for block in text.strip().split("\n\n"):
        parts = {k: v for k, v in (line.split(" | ", 1) for line in block.splitlines())}
        things, values = ([t.split(" = ") for t in parts[k].split("; ")] for k in "XV")
        said, asked = ({l: parts[l].split(" | ")[i].split("; ") for l in order} for i in (0, 1))
        for _ in range(copies * 8):
            (x, y), (v, w), (a, b) = rng.sample(things, 2), rng.sample(values, 2), rng.sample(range(3), 2)
            n, m = rng.sample(names, 2)

            def fill(s, lang, thing, value=None):
                s = s.replace("{X}", thing[lang]).replace("{V}", value[lang] if value else "").replace("{N}", n).replace("{M}", m)
                return re.sub(r"\w", lambda c: c[0].upper(), s, count=1)

            s = rng.choice(said[order[b]])
            q = fill(rng.choice(asked[order[a]]), a, x)[: -1 if rng.random() < 0.15 else None]
            rows += [(q, fill(s, b, x, v), SUPPORTS), (q, fill(s, b, y, w), ABSENT)]
    return rows


def asked_in(rows, others):
    """The rows that `others`, a translation with the same ids, has too, with the question from there."""
    question = {r["id"]: r["question"] for r in others}
    return [r | {"question": question[r["id"]], "own": r["question"]} for r in rows if r["id"] in question]


def across_languages(text: str, question: str):
    """The public questions with the text in one language and the question in another."""
    return asked_in(open_data.questions(text), open_data.questions(question))


def comparisons(langs, names, copies: int, rng: random.Random):
    """Which of two events came first: each event says its part, both together say it all (`compare` in
    `decision/verify.rs`). With one of the two and another event, the question stays open.
    Also returns the kinds of these queries, next to those of questions about one of the events."""
    phrases, by, rows, asked = intent_phrases(langs), defaultdict(list), [], []
    for line in (HERE / "events.txt").read_text().splitlines():
        lang, *event = line.split(" | ")
        if lang in langs:
            by[lang].append(event)
    for lang, events in by.items():
        for i in range(copies * len(events)):
            a, b, c = rng.sample(events, 3)
            n, (x, y) = rng.choice(names), (rng.choice(e[1].split("; ")) for e in (a, b))
            fill = lambda s: s.replace("{A}", x).replace("{B}", y).replace("{N}", n)
            q = fill(rng.choice(phrases[lang, "compare-noun"]))
            today = dt.date(2033, 1, 1) + dt.timedelta(days=rng.randrange(1000))
            days = sorted(rng.sample(range(45), 2), reverse=True)
            both = lambda *pair: " ".join(dated(fill(e[0]), rng, today, d) for e, d in zip(rng.sample(pair, 2), days))
            rows += [(q, both(a, b), SUPPORTS), (q, both(a, c), ABSENT), (q, dated(fill(a[0]), rng, today, days[0]), SUPPORTS)]
            if i % 3 == 0:
                asked.append((q, "comparison"))
            asked.append((fill(rng.choice(phrases[lang, "about-one"])), "question"))
    return rows, asked


def sentence_at(context: str, start: int):
    pos = 0
    for part in SENTENCES.split(context):
        at = context.find(part, pos)
        if at <= start < at + len(part):
            return at, part
        pos = at + len(part)
    return None


def cut(sentence: str, at: int, answer: str) -> str:
    out = sentence[:at] + sentence[at + len(answer) :]
    return re.sub(r"\s+([,.;:)])", r"\1", re.sub(r"\s{2,}", " ", re.sub(r"\(\s*\)", "", out))).strip()


def cut_answers(rows, limit: int, rng: random.Random, more: float = 0.5):
    """Pairs of a question with its sentence, with and without the answer in it. `more` is the share that also
    has the sentence before it: a memory can have more than one, with "she" or "it" in the second."""
    by_sentence = defaultdict(list)
    for r in rows:
        if not r["answers"]["text"]:
            continue
        answer, start = r["answers"]["text"][0], r["answers"]["answer_start"][0]
        found = sentence_at(r["context"], start)
        if not found:
            continue
        at, s = found
        if 30 <= len(s) <= 300 and s.count(answer) == 1 and s[start - at :].startswith(answer) and len(answer) < 0.5 * len(s):
            before = SENTENCES.split(r["context"][:at].strip())[-1]
            by_sentence[s].append((r["question"].strip(), start - at, answer, before))
    out = []
    # Another question about the same sentence only when every sentence has had one.
    keys = [(turn, rng.random(), s) for s, qs in by_sentence.items() for turn in range(len(rng.shuffle(qs) or qs))]
    for turn, _, s in sorted(keys):
        qs = by_sentence[s]
        q, at, answer, before = qs[turn]
        short = cut(s, at, answer)
        lead = more and rng.random() < more and 0 < len(before) <= 200 and answer.lower() not in before.lower()
        lead = before + " " if lead else ""
        out += [(q, lead + s, SUPPORTS), (q, lead + short, ABSENT)]
        others = [o for o in qs if o[2] in short and o[2] != answer and o[2] not in answer and answer not in o[2]]
        if others:
            out.append((rng.choice(others)[0], lead + short, SUPPORTS))
        if len(out) >= limit:
            break
    return out


def renamed(rows, limit: int, rng: random.Random):
    """The answering sentence, about something else: a name that it shares with the question is replaced by
    another one. In half of the pairs the question gets the new name too, and then it is answered."""
    out, spare = [], None
    for r in rng.sample(rows, min(len(rows), limit * 6)):
        found = r["answers"]["text"] and sentence_at(r["context"], r["answers"]["answer_start"][0])
        if not found or not 30 <= len(found[1]) <= 300:
            continue
        q, s = r["question"].strip(), found[1]
        in_question = q.split()[1:]
        names = [w for w in re.findall(r"\w{4,}", s) if w[0].isupper() and w in in_question and w not in r["answers"]["text"][0]]
        if not names:
            continue
        name = max(names, key=len)
        if spare and spare not in s + q:
            both = len(out) % 2
            out.append((q.replace(name, spare) if both else q, s.replace(name, spare), SUPPORTS if both else ABSENT))
        spare = name
        if len(out) >= limit:
            break
    return out


def closest(question: str, sentences):
    """The sentence that shares the most words with the question, in any script."""
    words = lambda s: set(re.findall(r"\w{3,}", s.lower()))
    asked = words(question)
    return max(sentences, key=lambda s: len(asked & words(s)), default="")[:300]


def near_misses(rows, limit: int, rng: random.Random):
    """Half: the sentence of the paragraph that shares the most words with the question, without the answer
    in it. Questions without an answer, where a source has them, come first. Half: sentences that do answer."""
    rows = rng.sample(rows, min(len(rows), limit * 4))
    rows.sort(key=lambda r: bool(r["answers"]["text"]))
    no, yes = [], []
    for r in rows:
        q, texts = r["question"].strip(), r["answers"]["text"]
        if not texts:
            if len(no) < limit // 4:
                no.append((q, closest(r.get("own", q), SENTENCES.split(r["context"])), ABSENT))
            continue
        found = sentence_at(r["context"], r["answers"]["answer_start"][0])
        if not found or not 30 <= len(found[1]) <= 300:
            continue
        if len(yes) < limit // 2:
            yes.append((q, found[1], SUPPORTS))
        elif len(no) < limit // 2:
            rest = [s for s in SENTENCES.split(r["context"]) if len(s) >= 30 and s != found[1] and texts[0].lower() not in s.lower()]
            if rest:
                no.append((q, closest(r.get("own", q), rest), ABSENT))
    return no + yes


def statement_pairs(rows, limit: int, rng: random.Random):
    """Pairs of statements in every language of the sources, without a label: neighbours in a text, and a
    sentence next to itself with another detail in it. The starting checkpoint says what they are."""
    out, spare = [], "1990"
    for r in rng.sample(rows, min(len(rows), limit * 2)):
        found = r["answers"]["text"] and sentence_at(r["context"], r["answers"]["answer_start"][0])
        if not found or not 30 <= len(found[1]) <= 220:
            continue
        s, answer = found[1], r["answers"]["text"][0]
        if len(answer) < 40 and answer in s and answer != spare:
            pair = [s, s.replace(answer, spare)]
            rng.shuffle(pair)
            out.append((*pair, ABSENT))
            spare = answer
        after = r["context"][found[0] + len(s) :].strip()
        if after:
            out.append((s, SENTENCES.split(after)[0][:220], ABSENT))
        if len(out) >= limit:
            break
    return out


def nli(rows, count: int, rng: random.Random):
    """A statement that follows from a text is supported by it, one that can't be true with it contradicts it. As many of each kind."""
    by = {0: [], 1: [], 2: []}
    for r in rows:
        text, said = " ".join(r["premise"].split())[:360], " ".join(r["hypothesis"].split())[:240]
        if min(len(text), len(said)) >= 12:
            by[r["label"]].append((said, text) if r["label"] == 0 else (text, said))
    classes = {0: SUPPORTS, 1: ABSENT, 2: base.LABEL2ID["contradicts"]}
    return [(*pair, classes[k]) for k, pairs in by.items() for pair in rng.sample(pairs, min(len(pairs), count // 3))]


def intent_phrases(langs):
    by = {}
    for line in (HERE / "intent.txt").read_text().splitlines():
        if line and not line.startswith("#"):
            lang, kind, text = line.split(" | ", 2)
            by[lang, kind] = [t.strip() for t in text.split("; ")]
    return {k: v for k, v in by.items() if k[0] in langs or len(langs) > 1}


def intents(langs, items, public, asked, rng: random.Random):
    """Queries with their kind. People leave out marks and capitals, so half of these do too."""
    by, rows = intent_phrases(langs), list(asked)
    for (lang, kind), values in by.items():
        if kind in ("label", "question", "statement", "request"):
            of = lambda v: "browse" if kind not in KINDS else "marked" if v.endswith("?") else kind
            rows += [(v, of(v)) for v in values for _ in range(6)]
        elif kind == "browse":
            topics = by[lang, "topic"]
            rows += [(f.replace("{T}", t), "browse") for f in values for t in rng.sample(topics, min(7, len(topics)))]
        elif kind == "about-one":
            for f in values:
                for event in rng.sample(by[lang, "noun"], 8):
                    rows.append((f.replace("{A}", event).replace("{N}", rng.choice(NAMES)), "question"))
        elif kind.startswith("compare"):
            events = by[lang, "noun" if kind == "compare-noun" else "event"]
            for f in values:
                for _ in range(60):
                    a, b = rng.sample(events, 2)
                    rows.append((f.replace("{A}", a).replace("{B}", b), "comparison"))
    for lang, text, yes, no in items:
        names = rng.sample(NAMES, 2)
        short = [n.split()[0] if rng.random() < 0.5 else n for n in names]
        fill = lambda s: s.replace("{N}", short[0]).replace("{M}", short[1])
        # Portuguese asks yes or no with the words of a statement; only the mark tells them apart.
        two = [joined(lang, *rng.sample(yes + no, 2)) for _ in range(3)]
        rows += [(fill(q), "marked" if lang == "pt" else "question") for q in yes + no + two]
        # What someone just said asks for whatever is relevant to it.
        rows += [(fill(text), "browse")] * 3
    for data in public:
        for r in rng.sample(data, 2000 // len(public)):
            rows.append((r["question"].strip(), "question"))
            answers = [a for a in r["answers"]["text"] if len(a.split()) <= 5 and re.search(r"[^\W\d]{3}", a)]
            if answers:
                rows.append((answers[0], "label"))
            s = rng.choice(SENTENCES.split(r["context"]))
            if len(s.split()) > 4 and rng.random() < 0.6:
                rows.append((s, "browse"))
    # Every kind equally often. Otherwise a rare one, such as a comparison, is read as the most common.
    of_kind, out = defaultdict(list), []
    for text, kind in rows:
        of_kind["question" if kind == "marked" else kind].append((text, kind))
    most = max(map(len, of_kind.values()))
    for text, kind in (r for v in of_kind.values() for r in v + rng.choices(v, k=most - len(v))):
        if kind in ("question", "comparison") and rng.random() < 0.5:
            text = text.strip("¿ ?？.")
        elif kind == "browse" and rng.random() < 0.5:
            text = text.rstrip(".")
        elif kind == "label" and rng.random() < 0.15:
            text += "?"
        if rng.random() < 0.3:
            text = text.lower()
        out.append((" ".join(text.split()), INTENT, KINDS.index("question" if kind == "marked" else kind)))
    return out


def intent_dev(langs):
    for lang, _, yes, no in read_items(HERE / "dev.txt"):
        if lang in langs:
            yield from ((q.replace("{N}", DEV_NAMES[0]).replace("{M}", DEV_NAMES[1]), INTENT, KINDS.index("question")) for q in yes + no)
    for line in (HERE / "intent-dev.txt").read_text().splitlines():
        kind, queries = line.split(" | ", 1)
        for q in queries.split("; "):
            yield (q.strip(), INTENT, KINDS.index(kind))


def encode(tok, rows, max_len=160):
    enc = tok([r[0] for r in rows], [r[1] for r in rows], truncation="longest_first", max_length=max_len)
    return [{k: enc[k][i] for k in enc} for i in range(len(rows))]


def batches(encoded, size, rng, shuffle=True):
    """Batches of similar length, in random order."""
    order = sorted(range(len(encoded)), key=lambda i: len(encoded[i]["input_ids"]) + (rng.random() * 8 if shuffle else 0))
    groups = [order[i : i + size] for i in range(0, len(order), size)]
    if shuffle:
        rng.shuffle(groups)
    return groups


def pad(encoded, idx, pad_id):
    width = -(-max(len(encoded[i]["input_ids"]) for i in idx) // 8) * 8  # fewer shapes, for which PyTorch keeps memory
    fill = {"input_ids": pad_id, "attention_mask": 0, "token_type_ids": 0}
    return {k: torch.tensor([encoded[i][k] + [fill[k]] * (width - len(encoded[i][k])) for i in idx]) for k in encoded[idx[0]]}


@torch.no_grad()
def predict(model, encoded, pad_id):
    model.eval()
    out = torch.zeros(len(encoded), model.config.num_labels)
    for idx in batches(encoded, 64, random.Random(0), shuffle=False):
        out[idx] = model(**pad(encoded, idx, pad_id)).logits
    return out


def report(name, model, tok, rows):
    """An answer is accepted when `supports` is the most likely class."""
    p = predict(model, encode(tok, rows), tok.pad_token_id).softmax(-1)
    best = (p.argmax(-1) == SUPPORTS).tolist()
    loose = ((p[:, 1] >= 0.25) & (p[:, 1] >= p[:, 3])).tolist()
    out = {}
    for rule, hit in (("most likely", best), ("0.25", loose)):
        yes = [h for h, r in zip(hit, rows) if r[2] == SUPPORTS]
        no = [h for h, r in zip(hit, rows) if r[2] == ABSENT]
        out[rule] = {"declined": len(yes) - sum(yes), "answerable": len(yes), "answered": sum(no), "absent": len(no)}
    print(f"  {name:10}", " | ".join(f"{k}: declined {v['declined']}/{v['answerable']} answered {v['answered']}/{v['absent']}" for k, v in out.items()), flush=True)
    return out


def relations(name, model, tok, rows):
    got = predict(model, encode(tok, rows), tok.pad_token_id).argmax(-1).tolist()
    per = {base.ID2LABEL[c]: f"{sum(g == c for g, r in zip(got, rows) if r[2] == c)}/{sum(r[2] == c for r in rows)}" for c in (0, 2, 4)}
    print(f"  {name:12} {per}", flush=True)
    return per


def kinds(model, tok, rows):
    """As Recall reads it: a query with a question mark is never taken for a request to browse."""
    p = predict(model, encode(tok, rows), tok.pad_token_id)[:, :4]
    p[[r[0].rstrip().endswith(("?", "？")) for r in rows], 0] = -1e9
    got = p.argmax(-1).tolist()
    wrong = [f"{KINDS[r[2]]} read as {KINDS[g]}: {r[0]}" for g, r in zip(got, rows) if g != r[2]]
    per = {k: f"{sum(r[2] == i == g for g, r in zip(got, rows))}/{sum(r[2] == i for r in rows)}" for i, k in enumerate(KINDS)}
    print(f"  {'':12} {per}")
    print(f"  {'intent':12} {len(rows) - len(wrong)}/{len(rows)}", *wrong[:25], sep="\n    ", flush=True)
    return {"right": len(rows) - len(wrong), "of": len(rows)}
