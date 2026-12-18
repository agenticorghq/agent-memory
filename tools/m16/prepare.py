"""Stream SQuAD question groups to the offline Rust trainer."""
import argparse
import hashlib
import json
import re
import sys
from pathlib import Path


HASHES = {
    "train": "68dcfbb971bd3e96d5b46c7177b16c1a4e7d4bdef19fb204502738552dede002",
    "dev": "80a5225e94905956a6446d296ca1093975c4d3b3260f1d6c8f68bc2ab77182d8",
}
BOUNDARY = re.compile(r"""[.!?]+["'”’)]*(?=\s+|$)""")
ABBREVIATION = re.compile(
    r"(?i)(?:\b(?:mr|ms|mrs|dr|st|jr|sr|prof|vs|e\.g|i\.e)|\b[A-Z])\.$"
)


def sentences(context):
    start = 0
    for end in [match.end() for match in BOUNDARY.finditer(context)] + [len(context)]:
        raw = context[start:end]
        if ABBREVIATION.search(raw) and end != len(context):
            continue
        passage = raw.strip()
        if passage and len(passage.encode("utf-8")) <= 400:
            first = start + len(raw) - len(raw.lstrip())
            yield first, first + len(passage), passage
        start = end


def clean(text):
    return text.replace("\t", " ").replace("\r", " ").replace("\n", " ")


def rows(source, split):
    with source.open("rb") as file:
        digest = hashlib.file_digest(file, "sha256").hexdigest()
        if digest != HASHES[split]:
            raise ValueError(f"{source.name} SHA-256 mismatch: {digest}")
        file.seek(0)
        data = json.load(file)["data"]

    for article in data:
        if split == "train":
            title = article["title"].encode()
            bucket = int.from_bytes(hashlib.sha256(title).digest()[:8], "big") % 5
            partition = "cal" if bucket == 0 else "fit"
        else:
            partition = "dev"
        yield f"A\t{partition}\n"
        for paragraph in article["paragraphs"]:
            context = paragraph["context"]
            passages = list(sentences(context))
            for qa in paragraph["qas"]:
                answerable = not qa["is_impossible"]
                spans = []
                for answer in qa["answers"]:
                    start = answer["answer_start"]
                    end = start + len(answer["text"])
                    if context[start:end] != answer["text"]:
                        raise ValueError("Answer offset mismatch")
                    spans.append((start, end))
                yield f"Q\t{partition}\t{int(answerable)}\t{clean(qa['question'])}\n"
                for start, end, passage in passages:
                    label = any(start <= first and last <= end for first, last in spans)
                    yield f"{int(label)}\t{clean(passage)}\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("split", choices=HASHES)
    args = parser.parse_args()
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stdout.writelines(rows(args.source, args.split))


if __name__ == "__main__":
    main()
