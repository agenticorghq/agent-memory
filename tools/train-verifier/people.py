#!/usr/bin/env python3
"""People and teams with a few notes about each, for `contrast.py --people`: questions that one of the notes answers, and questions
that they only seem to answer, each with its answer.

    people.py --models <dir of translate.py> [--ways] [--threads 4]

`answerability/people.txt` was written for this. With `--ways` `answerability/ways.txt` comes to it, on what people prefer, how teams work and what they decided, with
many search words. `answerability/cases.jsonl` was written by a larger model, which also judged, for every
note and question, whether the note answers (see the README). This puts them into Spanish and Portuguese and keeps the result with the
public data, so that a question in one language can be asked about a note in another.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

from open_data import CACHE
from translate import Translator

HERE = Path(__file__).parent / "answerability"
OUT = CACHE / "people.jsonl"
# How often one training run uses a case: what people wrote is harder and more varied than what the model wrote.
TIMES = {"people.txt": 4, "ways.txt": 8, "cases.jsonl": 1}


def written(path: Path):
    """Blocks after `=`: `- ` a note, `? … @0,2` a question with the numbers of the notes that answer it, `? … => …` one that no note
    answers, and a sentence that does."""
    for block in path.read_text().split("=\n")[1:]:
        lines = block.strip().split("\n")
        notes, yes, no, at = [line[2:] for line in lines if line.startswith("- ")], [], [], []
        for line in lines:
            if line.startswith("? ") and " => " in line:
                no.append(line[2:].split(" => "))
            elif line.startswith("? "):
                question, right = line[2:].rsplit(" @", 1)
                yes.append(question)
                at.append({int(k) for k in right.split(",")})
        assert all(k < len(notes) for right in at for k in right), block
        yield {"notes": notes, "yes": yes, "no": no, "p": [[float(k in right) for right in at] + [0.0] * len(no) for k in range(len(notes))]}


def texts(case):
    return [*case["notes"], *case["yes"], *(text for pair in case["no"] for text in pair)]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--models", type=Path, required=True)
    ap.add_argument("--lang", default="es,pt")
    ap.add_argument("--threads", type=int, default=4)
    ap.add_argument("--ways", action="store_true", help="also `ways.txt`")
    args = ap.parse_args()
    cases = [(case, name) for name in ("people.txt", *(["ways.txt"] if args.ways else [])) for case in written(HERE / name)]
    cases += [(json.loads(line), "cases.jsonl") for line in (HERE / "cases.jsonl").read_text().splitlines()]
    said = {lang: Translator(args.models, lang, args.threads)(t for case, _ in cases for t in texts(case)) for lang in args.lang.split(",")}
    with OUT.open("w") as f:
        for case, source in cases:
            row = {"times": TIMES[source], "p": case["p"], "en": {k: case[k] for k in ("notes", "yes", "no")}}
            for lang, to in said.items():
                t = lambda text: to[" ".join(text.split())]
                row[lang] = {"notes": [t(n) for n in case["notes"]], "yes": [t(q) for q in case["yes"]], "no": [[t(q), t(a)] for q, a in case["no"]]}
            f.write(json.dumps(row, ensure_ascii=False) + "\n")
    print(f"{len(cases)} people and teams -> {OUT}")


if __name__ == "__main__":
    main()
