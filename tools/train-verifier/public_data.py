"""Public datasets, from the parquet export of the Hugging Face Hub."""

import json
import re
import urllib.request
from pathlib import Path

import pyarrow.parquet as pq

CACHE = Path("~/.cache/verifier-data").expanduser()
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
