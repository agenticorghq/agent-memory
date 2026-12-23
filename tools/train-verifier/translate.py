#!/usr/bin/env python3
"""Puts the public data of `open_data.py` into other languages, with openly licensed translation models.

    translate.py --models <dir with one CTranslate2 model per language> [--lang es,pt] [--threads 4]

There is no Spanish or Portuguese question set that is free of share-alike: the known ones are translations of SQuAD or were made from
Wikipedia. These models are from Helsinki-NLP: Apache 2.0, or CC BY 4.0 for German and Portuguese. `ct2-transformers-converter
--quantization int8` makes a CTranslate2 model of one.

A question keeps its id in every language, so a question in one can be asked about the text in another. The answer is translated by
itself too and has to turn up once in the translated sentence; otherwise the question is dropped, because nobody would know what to cut.
"""

from __future__ import annotations

import argparse
import json
import random
import re
import time
from pathlib import Path

import open_data
from public_data import SENTENCES

# How the translation models want to be told the language, where one model has several.
TOKEN = {"pt": ">>por<<", "zh": ">>cmn_Hans<<"}
MODELS = {
    "es": "opus-mt-en-es", "pt": "opus-mt-tc-big-en-pt", "fr": "opus-mt-en-fr", "de": "opus-mt-en-de", "it": "opus-mt-en-it", "ru": "opus-mt-en-ru",
    "ar": "opus-mt-en-ar", "zh": "opus-mt-en-zh", "ja": "opus-tatoeba-en-ja", "id": "opus-mt-en-id",
    "fi": "opus-mt-en-fi", "hi": "opus-mt-en-hi",
}  # fmt: skip


class Translator:
    def __init__(self, models: Path, lang: str, threads: int):
        import ctranslate2
        import sentencepiece

        self.lang = lang
        self.model = ctranslate2.Translator(str(models / lang), device="cpu", inter_threads=threads, intra_threads=1, compute_type="int8")
        self.source, self.target = (sentencepiece.SentencePieceProcessor(str(models / lang / f"{s}.spm")) for s in ("source", "target"))

    def __call__(self, texts):
        """Each text once, however often it occurs."""
        texts = sorted({" ".join(t.split()) for t in texts if t.strip()}, key=len)
        head = [TOKEN[self.lang]] if self.lang in TOKEN else []
        pieces = [head + self.source.encode(t, out_type=str)[:250] + ["</s>"] for t in texts]
        out = self.model.translate_batch(pieces, beam_size=2, max_batch_size=2048, batch_type="tokens", max_decoding_length=300)
        said = [self.target.decode([p for p in r.hypotheses[0] if not p.startswith(">>")]).strip() for r in out]
        if self.lang == "ja":  # This model puts a space after every word.
            said = [re.sub(r"(?<=[\u3040-\u30ff\u4e00-\u9fff]) (?=[\u3040-\u30ff\u4e00-\u9fff。、])", "", s) for s in said]
        return dict(zip(texts, said, strict=True))


def question_rows(lang: str, translate, count: int):
    """The rows of `open_data.qamr`, with the texts in `lang`."""
    rows = open_data.qamr()
    rows = random.Random(3).sample(rows, min(count, len(rows)))
    parts = {r["context"]: SENTENCES.split(r["context"]) for r in rows}
    said = translate([s for ps in parts.values() for s in ps] + [r["question"] for r in rows])
    answers = translate([r["answers"]["text"][0] for r in rows])
    out = []
    for r in rows:
        at, answer = r["answers"]["answer_start"][0], r["answers"]["text"][0]
        pos, texts, inside = 0, [], None
        for s in parts[r["context"]]:
            start = r["context"].find(s, pos)
            if start <= at < start + len(s):
                inside = len(texts)
            texts.append(ended(said[" ".join(s.split())]))
            pos = start + len(s)
        if inside is None:
            continue
        found = answers[" ".join(answer.split())].strip(" .。¿?¡!")
        spots = [m.start() for m in re.finditer(re.escape(found), texts[inside], re.I)] if found else []
        if len(spots) != 1:
            continue
        begin = sum(len(t) + 1 for t in texts[:inside]) + spots[0]
        context = " ".join(texts)
        answered = {"text": [context[begin : begin + len(found)]], "answer_start": [begin]}
        out.append({"id": r["id"], "context": context, "question": said[r["question"]], "answers": answered})
    return out


def ended(text: str) -> str:
    """With a mark at the end, so that the next sentence starts a new one."""
    return text if re.search(r"[.!?。！？।]\W*$", text) else text + "."


def nli_rows(lang: str, translate, count: int):
    rows = [r for r in open_data.multi_nli() if len(r["premise"]) <= 300]
    rows = random.Random(4).sample(rows, count)
    said = translate([r[k] for r in rows for k in ("premise", "hypothesis")])
    return [{"label": r["label"]} | {k: said[" ".join(r[k].split())] for k in ("premise", "hypothesis")} for r in rows if r["hypothesis"].strip()]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--models", type=Path, required=True)
    ap.add_argument("--lang", default=",".join(MODELS))
    ap.add_argument("--threads", type=int, default=4)
    args = ap.parse_args()
    open_data.TRANSLATED.mkdir(parents=True, exist_ok=True)
    for lang in args.lang.split(","):
        full = lang in ("es", "pt")
        translate, t0 = Translator(args.models, lang, args.threads), time.time()
        for name, rows in (("qamr", question_rows(lang, translate, 60000 if full else 8000)), ("nli", nli_rows(lang, translate, 15000 if full else 3000))):
            path = open_data.TRANSLATED / f"{name}-{lang}.jsonl"
            path.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows))
            print(f"{lang} {name}: {len(rows)} rows, {time.time() - t0:.0f}s", flush=True)


if __name__ == "__main__":
    main()
