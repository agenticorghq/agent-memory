#!/usr/bin/env python3
"""Long, specific questions that people wrote about invented documents: RepLiQA by ServiceNow, CC BY 4.0. It has no real people and nothing of Wikipedia.

    documents.py [--out <folder>]                               (needs pandas and pyarrow, downloads 105 MB)
    documents.py --models <translation models> [--said 4000]    then some of them also in Spanish and Portuguese, in 15 minutes

Its authors wrote each question from a summary, so a fifth of them have no answer in the document. For the others they copied the paragraph with the answer. From
it come the one to three sentences that hold most of the words of the answer (`yes`). Without the answer there are

- `cut`: these sentences with the time, the amount or the person that the question asks for taken out,
- `near`: the sentences around them, `close`: those of the document that share most with the question, and `any`: others of it.

All three are needed: with only the closest sentences a verifier learns that few common words mean "answered". One document in 25 is kept apart for measuring.
RepLiQA was made to test language models. Whoever tests something that uses these verifiers with it should know that they were trained on it.
"""

from __future__ import annotations

import argparse
import json
import random
import re
import urllib.request
import zlib
from collections import Counter
from pathlib import Path

from public_data import CACHE, SENTENCES

URL = "https://huggingface.co/datasets/ServiceNow/repliqa/resolve/main/data/repliqa_{}-00000-of-00001.parquet"
STOP = set(
    "the a an and or of to in on at for with by from as is are was were be been being it its this that these those their they them there he she his her him has have"
    " had do does did not no will would can could should may might which who whom whose what when where why how than then also into about over after before during"
    " through while such more most some any all each other both between within according document found answer our we you your i one new".split()
)
MONTH = (
    r"(?:Jan(?:uary|\.)?|Feb(?:ruary|\.)?|Mar(?:ch|\.)?|Apr(?:il|\.)?|May|June?|July?|Aug(?:ust|\.)?|Sept?(?:ember|\.)?|Oct(?:ober|\.)?|Nov(?:ember|\.)?|Dec(?:ember|\.)?)"
)
ABOUT = r"(?:over |about |around |approximately |nearly |roughly |more than |almost )?"
DATE = re.compile(
    r",? ?(?:\b(?:on|in|since|by|until|from|as of|around|starting|beginning|dated|early|late|mid)\b )*(?:the )?(?:(?:early|late|mid)[- ])?"
    rf"(?:{MONTH} \d{{1,2}}(?:st|nd|rd|th)?(?!\d)(?:(?:, ?| of | )\d{{4}})?|\d{{1,2}}(?:st|nd|rd|th)? (?:of )?{MONTH},?(?: \d{{4}})?|{MONTH},? (?:of )?\d{{4}}|\b(?:19|20)\d\d\b),?",
    re.I,
)
MONEY = re.compile(ABOUT + r"[$€£]\s?\d[\d,.]*\d?(?: (?:million|billion|thousand))?")
PERCENT = re.compile(ABOUT + r"\b\d[\d,.]*(?: ?%| percent)")
NUMBER = re.compile(
    ABOUT
    + r"\b(?:\d[\d,]*|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|fifteen|twenty|thirty|forty|fifty|hundred|dozen)\b(?!st|nd|rd|th|[.:]\d)"
)
PERSON = re.compile(
    r"\b(?:(?:Dr|Mr|Mrs|Ms|Prof)\. |Dr |Professor |Chef |Mayor |Captain |Coach |Officer |Councilman |Councilwoman |Chief |Detective )?"
    r"[A-Z][\w’'-]+ (?:[A-Z]\. )?(?:Mc|Mac|O['’])?[A-Z][\w’-]+\b"
)
TWO = re.compile(r"\band (what|when|who|how|on what|where|why|which|whose|by whom)\b")


def words(text: str):
    """The telling words of a text, roughly without their endings."""
    found = (w for w in re.findall(r"[\w’'-]+", text.lower()) if w not in STOP and (len(w) > 2 or w.isdigit()))
    return {re.sub(r"(ing|ed|es|s|ly|'s|’s)$", "", w)[:7] for w in found}


def clean(text: str) -> str:
    return re.sub(r"\s+", " ", re.sub(r"<[^>]*>|\[[^\]]*\]", " ", text)).strip()


def without(question: str, text: str, answer: set, rng: random.Random):
    """The text without its answer, if the question asks for one time, amount or person. What the question itself names stays."""
    q, known = question.lower(), words(question)

    def cut(pattern, instead, text):
        told = lambda m: not words(m[0]) or words(m[0]) <= known or (pattern is PERSON and not words(m[0]) <= answer)
        return pattern.sub(lambda m: m[0] if told(m) else instead, text)

    if TWO.search(q) or re.match(r"who (?:is|was|are) (?:dr\. )?[A-Z]", question[:1].lower() + question[1:]):
        return None
    if re.match(r"(when|on what date|on which|what date|in what year|since when)\b", q):
        out = cut(DATE, "", text)
    elif re.match(r"how much\b", q) or "what amount" in q or "what percentage" in q:
        out = cut(PERCENT, rng.choice(["some", "a share"]), cut(MONEY, rng.choice(["an amount", "some money", "a certain sum"]), text))
        out = cut(NUMBER, "some", text) if out == text else out
    elif re.match(r"how many\b", q) or "what number" in q:
        out = cut(NUMBER, rng.choice(["several", "some", "a number of"]), text)
    elif re.match(r"(who|by whom|whose)\b", q) or "which person" in q:
        out = cut(PERSON, rng.choice(["somebody", "one of them", "someone"]), text)
    else:
        return None
    out = re.sub(r"\s+([,.;])", r"\1", re.sub(r"\s+", " ", out)).strip(" ,;")
    return None if out == text or len(out) < 30 else out[0].upper() + out[1:]


def answering(answer: set, question: set, paragraph: str):
    """The fewest sentences of the paragraph that hold most of the words of the answer."""
    sentences = [clean(s) for s in SENTENCES.split(clean(paragraph)) if s.strip()]
    for size in (1, 2, 3):
        fit = [" ".join(sentences[i : i + size]) for i in range(len(sentences) - size + 1)]
        fit = [t for t in fit if len(t) <= 420 and len(answer & words(t)) >= 0.6 * len(answer)]
        if fit:
            return max(fit, key=lambda t: len(answer & words(t)) / len(answer) + 0.5 * len(question & words(t)) / len(question))
    return None


def cases(rows, rng: random.Random):
    """The questions of one document as `{"q", "yes", "cut", "near", "close", "any"}`."""
    paragraphs = re.split(r"\n\s*\n", rows[0]["document_extracted"])
    said = [s.strip() for p in paragraphs for s in SENTENCES.split(clean(p))]
    said = [s for s in said if 30 <= len(s) <= 330 and s[-1] in ".!?”\"’'"]
    of = [words(s) for s in said]
    if len(said) < 8:
        return
    for row in rows:
        q = clean(row["question"])
        asked = words(q)
        if len(q) < 20 or not asked or q[-1] != "?":
            continue
        close = sorted(range(len(said)), key=lambda i: -len(asked & of[i]) / (len(of[i]) ** 0.25 + 1e-9))
        if row["long_answer"] == "NA" or "not found in the document" in row["answer"]:
            yield {"q": q, "close": [said[i] for i in close[:4]], "any": rng.sample(said, 4)}
            continue
        answer = words(row["answer"]) - asked
        yes = answering(answer, asked, row["long_answer"]) if len(answer) > 1 else None
        if yes is None:
            continue
        free = lambda i: said[i] not in yes and len(answer & of[i]) <= 0.12 * len(answer)
        at = [i for i, s in enumerate(said) if s in yes]
        near = sorted({at[0] - 2, at[0] - 1, at[-1] + 1, at[-1] + 2}) if at else []
        case = {"q": q, "yes": yes, "near": [said[i] for i in near if 0 <= i < len(said) and free(i)]}
        case |= {"close": [said[i] for i in close[:12] if free(i)][:4], "any": [said[i] for i in rng.sample(range(len(said)), 8) if free(i)][:4]}
        if cut := without(q, yes, answer, rng):
            case["cut"] = cut
        yield case


def translated(path: Path, models: Path, count: int, rng: random.Random):
    """Some of the questions with their sentences in every language: `{lang: case}`. A quarter have a `cut`."""
    from translate import Translator

    rows = [row for row in map(json.loads, path.read_text().splitlines()) if len(row["q"]) <= 170 and len(row.get("yes", "")) <= 300]
    cut, rest = ([row for row in rows if ("cut" in row) == want] for want in (True, False))
    cases = []
    for row in rng.sample(cut, min(count // 4, len(cut))) + rng.sample(rest, min(count - count // 4, len(rest))):
        few = {k: rng.sample(row[k], min(1 + (k == "close"), len(row[k]))) for k in ("near", "close", "any") if row.get(k)}
        cases.append({k: row[k] for k in ("q", "yes", "cut") if k in row} | {"close": [], "any": []} | few)
    texts = [text for case in cases for value in case.values() for text in (value if isinstance(value, list) else [value])]
    said = {lang: Translator(models, lang, 4)(texts) for lang in ("es", "pt")}
    for case in cases:
        other = {
            lang: {k: [by[" ".join(t.split())] for t in v] if isinstance(v, list) else by[" ".join(v.split())] for k, v in case.items()}
            for lang, by in said.items()
        }
        yield {"en": case} | other


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", type=Path, default=CACHE)
    ap.add_argument("--models", type=Path, help="translation models, see translate.py")
    ap.add_argument("--said", type=int, default=4000, help="how many questions to translate")
    args = ap.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    if args.models:
        with (args.out / "documents-said.jsonl").open("w") as out:
            for case in translated(args.out / "documents.jsonl", args.models, args.said, random.Random(9)):
                out.write(json.dumps(case, ensure_ascii=False) + "\n")
        return
    import pandas

    rng, documents, counts = random.Random(5), {}, Counter()
    for k in range(5):
        path = CACHE / f"repliqa_{k}.parquet"
        if not path.exists():
            path.parent.mkdir(parents=True, exist_ok=True)
            urllib.request.urlretrieve(URL.format(k), path.with_suffix(".part"))
            path.with_suffix(".part").rename(path)
        for row in pandas.read_parquet(path).to_dict("records"):
            documents.setdefault(row["document_id"], []).append(row)
    with (args.out / "documents.jsonl").open("w") as train, (args.out / "documents-dev.jsonl").open("w") as dev:
        for name, rows in documents.items():
            for case in cases(rows, rng):
                (dev if zlib.crc32(name.encode()) % 25 == 0 else train).write(json.dumps(case, ensure_ascii=False) + "\n")
                counts.update(["questions", *(k for k in ("yes", "cut") if k in case)])
    print(dict(counts))


if __name__ == "__main__":
    main()
