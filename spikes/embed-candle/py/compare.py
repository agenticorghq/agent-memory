"""Cosine agreement of embedding files with the sentence-transformers reference.

Run: .venv/bin/python -I py/compare.py out/ref_st_f32.f32 out/a.f32 [out/b.f32 ...]
     .venv/bin/python -I py/compare.py --ids out/ref_ids.json out/rust_ids.json
"""
import json
import os
import pathlib
import sys

import numpy as np

ROOT = pathlib.Path(__file__).resolve().parent.parent
inputs = json.loads((ROOT / os.environ.get("INPUTS", "inputs.json")).read_text(encoding="utf-8"))

if sys.argv[1] == "--ids":
    a, b = (json.loads(pathlib.Path(p).read_text()) for p in sys.argv[2:4])
    bad = [i for i, (x, y) in enumerate(zip(a, b)) if x != y]
    print(f"token ids identical for {len(a) - len(bad)}/{len(a)} inputs; mismatches: {bad}")
    sys.exit(1 if bad or len(a) != len(b) else 0)

ref = np.fromfile(sys.argv[1], dtype=np.float32).reshape(-1, 384)
print(f"{'file':42} {'min':>9} {'mean':>9} {'p05':>9} {'max 1-cos':>10}  worst input")
for p in sys.argv[2:]:
    e = np.fromfile(p, dtype=np.float32).reshape(-1, 384)
    e = e / np.linalg.norm(e, axis=1, keepdims=True)
    c = (ref * e).sum(1)
    i = int(c.argmin())
    print(f"{pathlib.Path(p).name:42} {c.min():9.6f} {c.mean():9.6f} {np.quantile(c, 0.05):9.6f} "
          f"{1 - c.min():10.2e}  #{i} ({inputs[i]['cat']})")
