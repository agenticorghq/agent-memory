"""Builds the largest scale-set corpus available from finished embedding chunks: the 100k store's
vectors plus the complete prefix of the remaining rows (shards k::4 of corpus_rest), and nested
subsets for the recall-versus-size trend.

Run: .venv/bin/python -I py/assemble_partial.py <data/wiki> <size> [<size> ...]
Writes <data/wiki>/cN.f32 for each size (0 = everything available) and prints the sizes."""
import pathlib
import sys

import numpy as np

DIMS = 384
d = pathlib.Path(sys.argv[1])
a = np.fromfile(d / "c100k.f32", dtype=np.float32).reshape(-1, DIMS)
parts = [np.fromfile(d / f"crest.f32.{k}", dtype=np.float32).reshape(-1, DIMS) for k in range(4)]
m = min(len(p) for p in parts)
rest = np.empty((4 * m, DIMS), dtype=np.float32)
for k, p in enumerate(parts):
    rest[k::4] = p[:m]
full = np.concatenate([a, rest])
print("available", len(full), "(100k store +", len(rest), "rest rows)")
for s in map(int, sys.argv[2:]):
    n = len(full) if s == 0 else s
    out = d / f"c{n // 1000}k.f32"
    full[:n].tofile(out)
    print(out, n)
