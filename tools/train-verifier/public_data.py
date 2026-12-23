"""Public datasets, from the parquet export of the Hugging Face Hub."""

import json
import re
import urllib.request
from pathlib import Path

import pyarrow.parquet as pq

CACHE = Path("~/.cache/verifier-data").expanduser()
SQUAD_ES = "https://raw.githubusercontent.com/ccasimiro88/TranslateAlignRetrieve/master/SQuAD-es-v2.0/train-v2.0-es.json"
SENTENCES = re.compile(r"(?<=[.!?。！？।])\s+")


def parquet(repo: str, config: str | None = None, split: str = "train"):
    """All rows of a dataset. The files, and the list of them, stay in `CACHE`."""
    index = CACHE / f"{repo.replace('/', '--')}.json"
    if not index.exists():
        index.parent.mkdir(parents=True, exist_ok=True)
        with urllib.request.urlopen(f"https://huggingface.co/api/datasets/{repo}/parquet") as listing:
            index.write_bytes(listing.read())
    listing = json.loads(index.read_text())
    rows = []
    for i, url in enumerate(listing[config or next(iter(listing))][split]):
        path = CACHE / f"{repo.replace('/', '--')}--{config}--{split}-{i}.parquet"
        if not path.exists():
            path.parent.mkdir(parents=True, exist_ok=True)
            part = path.with_suffix(".part")
            urllib.request.urlretrieve(url, part)
            part.rename(path)
        rows += pq.read_table(path).to_pylist()
    return rows


def squad_es():
    """The rows of SQuAD v2 in Spanish, with the ids of the English ones. The Hub has no parquet export of it."""
    path = CACHE / "squad-es-v2.0-train.json"
    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        part = path.with_suffix(".part")
        urllib.request.urlretrieve(SQUAD_ES, part)
        part.rename(path)
    rows = []
    for article in json.loads(path.read_text())["data"]:
        for paragraph in article["paragraphs"]:
            for qa in paragraph["qas"]:
                found = {"text": [a["text"] for a in qa["answers"]], "answer_start": [a["answer_start"] for a in qa["answers"]]}
                rows.append({"id": qa["id"], "context": paragraph["context"], "question": qa["question"], "answers": found})
    return rows
