"""Merge sharded embeddings (rows k::K in <prefix>.k) back into input order.

Run: .venv/bin/python -I py/merge.py <prefix> <K> <out.f32>
"""
import sys

import numpy as np

DIMS = 384
prefix, kk, out = sys.argv[1], int(sys.argv[2]), sys.argv[3]
parts = [np.fromfile(f"{prefix}.{k}", dtype=np.float32).reshape(-1, DIMS) for k in range(kk)]
n = sum(len(p) for p in parts)
m = np.empty((n, DIMS), dtype=np.float32)
for k, p in enumerate(parts):
    m[k::kk] = p
norms = np.linalg.norm(m, axis=1)
print(out, m.shape, "norm min/max", norms.min(), norms.max())
m.tofile(out)
