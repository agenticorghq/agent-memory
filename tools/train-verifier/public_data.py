"""Public datasets, from the parquet export of the Hugging Face Hub."""

import json
import re
import urllib.request
from pathlib import Path

import pyarrow.parquet as pq

CACHE = Path("~/.cache/verifier-data").expanduser()
SENTENCES = re.compile(r"(?<=[.!?])\s+")


def parquet(repo: str, config: str | None = None, split: str = "train"):
    """All rows of a dataset. The files stay in `CACHE`."""
    listing = json.load(urllib.request.urlopen(f"https://huggingface.co/api/datasets/{repo}/parquet"))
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
