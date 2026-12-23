#!/usr/bin/env python3
"""Lets an openly licensed language model ask questions about sentences of Wikinews.

    ask.py --model <CTranslate2 model> --out <file> [--count 30000] [--threads 4] [--seed 1]

QAMR has many questions about 2,426 sentences. A verifier also needs many sentences. The model is Qwen2.5-1.5B-Instruct
(Apache 2.0), made with `ct2-transformers-converter --quantization int8_bfloat16 --copy_files tokenizer.json`. It gives
each question with the words of the sentence that answer it, and a pair stays only if those words are in the sentence once.
The rows look like those of `open_data.qamr`. A run goes on where an earlier one stopped.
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

TASK = """You write reading-comprehension questions. For the sentence you get, write three different questions that the sentence \
answers. Ask the way a person would ask in a conversation, and name the person or thing you ask about. After each question write " | " \
and the shortest answer, copied word for word from the sentence. Use different question words."""
SHOTS = [
    (
        "On Tuesday, the city council of Leeds approved £4.2 million for the repair of the old market hall, which was damaged by a fire in March.",
        "How much money did Leeds approve for the market hall? | £4.2 million\nWhat damaged the old market hall? | a fire\nWhen was the repair approved? | Tuesday",
    ),
    (
        "Maria Keller, who led the team for nine years, said she would step down because of her health.",
        "Why is Maria Keller stepping down? | because of her health\nHow long did Maria Keller lead the team? | nine years\nWho led the team before? | Maria Keller",
    ),
    (
        "He told reporters that the ferry had left Split two hours late with 312 passengers on board.",
        "Where did the ferry leave from? | Split\nHow many people were on the ferry? | 312\nHow late was the ferry? | two hours",
    ),
]


def prompt(sentence: str) -> tuple[str, str]:
    """What comes before every sentence, and the sentence itself."""
    turn = lambda role, text: f"<|im_start|>{role}\n{text}<|im_end|>\n"
    shots = "".join(turn("user", s) + turn("assistant", a) for s, a in SHOTS)
    return turn("system", TASK) + shots, turn("user", sentence) + "<|im_start|>assistant\n"


def pairs(sentence: str, said: str):
    """The questions with an answer that stands in the sentence once, and where."""
    for line in said.splitlines():
        q, _, answer = (x.strip() for x in line.partition(" | "))
        answer = answer.rstrip(".") if not sentence.count(answer) else answer
        if not re.fullmatch(r"[A-Z][^|]{8,140}\?", q) or not 1 < len(answer) < 0.6 * len(sentence) or answer.lower() in q.lower():
            continue
        spots = [m.start() for m in re.finditer(r"(?<!\w)" + re.escape(answer) + r"(?!\w)", sentence)]
        if len(spots) == 1:
            yield q, answer, spots[0]


def sentences():
    """Each sentence of the English Wikinews that can stand alone, with its paragraph."""
    seen = set()
    for paragraph in open_data.paragraphs("en"):
        for s in SENTENCES.split(paragraph):
            if 50 <= len(s) <= 260 and s[0].isupper() and s[-1] == "." and len(re.findall(r"\w+", s)) >= 8 and s not in seen:
                seen.add(s)
                yield s, paragraph


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--model", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--count", type=int, default=30000, help="sentences")
    ap.add_argument("--threads", type=int, default=4)
    ap.add_argument("--batch-size", type=int, default=32)
    args = ap.parse_args()
    import ctranslate2
    from tokenizers import Tokenizer

    tok = Tokenizer.from_file(str(args.model / "tokenizer.json"))
    model = ctranslate2.Generator(str(args.model), device="cpu", inter_threads=1, intra_threads=args.threads)
    pieces = lambda s: tok.encode(s, add_special_tokens=False).tokens
    head = pieces(prompt("")[0])
    rows = random.Random(7).sample(sorted(sentences()), args.count)
    done = {json.loads(l)["context"] for l in args.out.read_text().splitlines()} if args.out.exists() else set()
    first = len(done) and next((i for i, (_, p) in reversed(list(enumerate(rows))) if p in done), -1) + 1
    t0, kept = time.time(), 0
    with args.out.open("a") as out:
        for i in range(first, len(rows), args.batch_size * 8):
            part = sorted(rows[i : i + args.batch_size * 8], key=lambda r: len(r[0]))
            said = model.generate_batch(
                [pieces(prompt(s)[1]) for s, _ in part], static_prompt=head, max_batch_size=args.batch_size, max_length=110, sampling_topk=20,
                sampling_temperature=0.7, end_token="<|im_end|>", include_prompt_in_result=False,
            )  # fmt: skip
            for (s, paragraph), r in zip(part, said, strict=True):
                for q, answer, at in pairs(s, tok.decode(r.sequences_ids[0])):
                    found = {"text": [answer], "answer_start": [paragraph.find(s) + at]}
                    out.write(json.dumps({"id": f"w{i}:{kept}", "context": paragraph, "question": q, "answers": found}, ensure_ascii=False) + "\n")
                    kept += 1
            out.flush()
            print(f"{i + len(part)} sentences, {kept} questions, {time.time() - t0:.0f}s", flush=True)


if __name__ == "__main__":
    main()
