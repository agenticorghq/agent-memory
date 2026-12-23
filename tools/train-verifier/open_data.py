"""Public data that may be used commercially and asks for no share-alike: the only public data that a verifier learns from.

| Source | Licence |
| --- | --- |
| QAMR, its Wikinews half: 43,900 questions that people wrote about 2,426 sentences | MIT; the sentences CC BY 2.5 |
| Wikinews (`malteos/wikinews`), for what stands around a sentence | CC BY 2.5, public domain up to September 2005 |
| `asked/*.jsonl`: questions about other sentences of Wikinews, written by a language model (`ask.py`) | the model Apache 2.0 |
| FairytaleQA: questions that teachers wrote about old children's stories | Apache 2.0; the stories public domain |
| MultiNLI without its fiction, some of which is share-alike | OANC, free for any use |

The other half of QAMR is about Wikipedia, which is share-alike, so it is left out. Other languages come from `translate.py`,
with translation models under Apache 2.0 and CC BY 4.0.
"""

from __future__ import annotations

import csv
import json
import re
import urllib.request
from collections import defaultdict
from functools import cache

from public_data import CACHE, SENTENCES, parquet

TRANSLATED = CACHE / "translated"
ASKED = CACHE / "asked"

FAIRYTALE = "https://huggingface.co/datasets/WorkInTheDark/FairytaleQA/resolve/main/train.csv"
QAMR = "https://raw.githubusercontent.com/uwnlp/qamr/master/data/"
WORDS = {"``": "“", "''": "”", "-LRB-": "(", "-RRB-": ")", "-LSB-": "[", "-RSB-": "]", "-LCB-": "{", "-RCB-": "}", "--": "–"}


def fetched(name: str, url: str) -> str:
    path = CACHE / name
    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        part = path.with_suffix(".part")
        urllib.request.urlretrieve(url, part)
        part.rename(path)
    return path.read_text()


def written(tokens: list[str]):
    """The sentence as people write it, and where each of its tokens starts and ends."""
    text, at, opened = "", [], False
    for i, token in enumerate(tokens):
        word = WORDS.get(token, token)
        if word == '"':
            word, opened = "”" if opened else "“", not opened
        glued = not text or text[-1] in "([{“$£€#" or re.fullmatch(r"[.,;:!?%)\]}”…]+|n't|'(s|re|ve|ll|d|m|S)?", word)
        text += word if glued else " " + word
        at.append((len(text) - len(word), len(text)))
    return text, at


@cache
def around(lang: str = "en"):
    """Every sentence of Wikinews, by its letters, with the paragraph that it stands in."""
    of = {}
    for paragraph in paragraphs(lang):
        for sentence in SENTENCES.split(paragraph):
            of.setdefault(letters(sentence), paragraph)
    return of


def letters(text: str) -> str:
    return re.sub(r"[\W_]+", "", text.lower())


@cache
def paragraphs(lang: str):
    """The paragraphs of Wikinews in one of en, es, fr, de and it."""
    parquet_index = json.loads(fetched("malteos--wikinews.json", "https://huggingface.co/api/datasets/malteos/wikinews/parquet"))
    out = []
    for year in sorted(k for k in parquet_index[lang] if re.fullmatch(r"\d{4}", k)):
        for row in parquet("malteos/wikinews", lang, year):
            for paragraph in (row["cleaned_text"] or "").split("\n"):
                paragraph = " ".join(paragraph.split())
                if 60 <= len(paragraph) <= 1500 and paragraph[-1] in ".!?”\"":
                    out.append(paragraph)
    return out


@cache
def qamr():
    """The Wikinews questions of QAMR as rows of SQuAD: `id`, `context`, `question`, `answers`. The context is the
    paragraph of the article, or the other sentences of the article that QAMR has."""
    tokens, articles = {}, defaultdict(list)
    for line in fetched("qamr--wiki-sentences.tsv", QAMR + "wiki-sentences.tsv").splitlines():
        name, sentence = line.split("\t")
        if name.startswith("Wiki1k:wikinews:"):
            tokens[name] = sentence.split()
            articles[name.split(":")[2]].append(name)
    text = {name: written(t) for name, t in tokens.items()}
    known, contexts = around(), {}
    for name, (sentence, _) in text.items():
        paragraph = known.get(letters(sentence))
        if paragraph:
            before = next(s for s in SENTENCES.split(paragraph) if letters(s) == letters(sentence))
            contexts[name] = paragraph.replace(before, sentence, 1)
        else:
            contexts[name] = " ".join(text[n][0] for n in articles[name.split(":")[2]])
    rows, seen = [], set()
    for part in ("train", "dev", "test"):
        for r in csv.reader(fetched(f"qamr--{part}.tsv", f"{QAMR}filtered/{part}.tsv").splitlines(), delimiter="\t", quoting=csv.QUOTE_NONE):
            name, question, answer = r[0], " ".join(r[5].split()), r[6]
            if name not in tokens or (name, question.lower()) in seen or not answer or "->" in question:
                continue
            seen.add((name, question.lower()))
            sentence, at = text[name]
            of = [int(i) for i in answer.split()]
            if of != list(range(of[0], of[-1] + 1)):  # an answer in several pieces can't be cut out
                continue
            start, end = at[of[0]][0], at[of[-1]][1]
            begin = contexts[name].find(sentence)
            found = {"text": [sentence[start:end]], "answer_start": [begin + start]}
            rows.append({"id": f"{name}:{len(rows)}", "context": contexts[name], "question": question, "answers": found})
    return rows


@cache
def stories():
    """The questions of FairytaleQA whose answer stands in the story once, word for word."""
    rows, tidy = [], lambda s: re.sub(r"\s+(?=[.,;:!?])|(?<=\w)\s+(?=['’](s|t|re|ve|ll|d|m)\b)|\s+(?=-\s)|(?<=\s-)\s+", "", " ".join(s.split())).strip()
    for i, r in enumerate(csv.DictReader(fetched("fairytale--train.csv", FAIRYTALE).splitlines(keepends=True))):
        text, answer = tidy(r["story_section"]), tidy(r["answer1"]).rstrip(".")
        if answer and text.count(answer) == 1 and r["question"].strip():
            question = tidy(r["question"])
            found = {"text": [answer], "answer_start": [text.find(answer)]}
            rows.append({"id": f"story:{i}", "context": text, "question": question[0].upper() + question[1:], "answers": found})
    return rows


@cache
def asked():
    """What `ask.py` wrote."""
    return [json.loads(line) for path in sorted(ASKED.glob("*.jsonl")) for line in path.read_text().splitlines()]


@cache
def multi_nli():
    """MultiNLI without its fiction."""
    return [r for r in parquet("nyu-mll/multi_nli", None, "train") if r["genre"] != "fiction"]


def translated(name: str, lang: str):
    """What `translate.py` made of the rows of `qamr` or `multi_nli`."""
    return [json.loads(line) for line in (TRANSLATED / f"{name}-{lang}.jsonl").read_text().splitlines()]


@cache
def questions(lang: str):
    return qamr() + asked() + stories() if lang == "en" else translated("qamr", lang)


@cache
def entailment(lang: str):
    return multi_nli() if lang == "en" else translated("nli", lang)


def others():
    """The languages besides English, Spanish and Portuguese that `translate.py` has been run for."""
    return sorted(p.stem.split("-")[1] for p in TRANSLATED.glob("qamr-*.jsonl") if p.stem.split("-")[1] not in ("es", "pt"))


def sources(langs):
    """The questions in each of `langs`. A verifier for more than English also gets those in all other languages, as one more."""
    return [questions(l) for l in langs] + ([[r for l in others() for r in questions(l)]] if langs != ["en"] else [])
