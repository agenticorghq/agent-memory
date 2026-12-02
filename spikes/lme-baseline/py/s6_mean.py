"""The centring mean for the binary codes: S-6's per-model constant (storage §10.3).

Mean granite-embedding-97m-multilingual-r2 vector (ort f32, CLS, L2) of S-6's 100k scale store,
all 100,000 rows (S-6's `Space::fit` with sample 100k uses every row), read-only from
spikes/search-scale/data/wiki/c100k.f32; also reports its cosine with the NQ-passage mean
(spikes/search-scale/data/nq/corpus.f32). Writes out/granite_mean_s6.json.

Run: .venv/bin/python -I py/s6_mean.py [../search-scale/data]
"""
import json
import os
import pathlib
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import common as C  # noqa: E402


def main():
    src = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else C.ROOT.parent / "search-scale" / "data")
    a = np.fromfile(src / "wiki" / "c100k.f32", dtype=np.float32).reshape(-1, 384)
    mu = a.astype(np.float64).mean(0).astype(np.float32)
    b = np.fromfile(src / "nq" / "corpus.f32", dtype=np.float32).reshape(-1, 384).astype(np.float64).mean(0)
    cos = float(mu @ b / np.linalg.norm(mu) / np.linalg.norm(b))
    out = {"what": "mean granite-embedding-97m-multilingual-r2 vector (f32 ort, CLS, L2) of S-6's 100k scale store "
                   "(spikes/search-scale/data/wiki/c100k.f32, all 100,000 rows; S-6 Space::fit with sample 100k uses every row)",
           "rows": int(len(a)), "norm": float(np.linalg.norm(mu)), "cosine_with_s6_nq_passage_mean": cos,
           "mean": [float(x) for x in mu]}
    C.atomic_write(C.OUT / "granite_mean_s6.json", json.dumps(out) + "\n")
    print(len(a), out["norm"], cos)


if __name__ == "__main__":
    main()
