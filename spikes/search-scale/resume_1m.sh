#!/usr/bin/env bash
# Resumes the scale-set embedding from the kept shards (data/wiki/crest.f32.<k>, chunks of 20,000
# rows) with 4 processes x 1 thread, merges the shards, and assembles data/wiki/c1m.f32 (rows in
# data/wiki/corpus.jsonl order: every 10th row from c100k.f32, the others from crest.f32).
set -euo pipefail
cd "$(dirname "$0")"
M=${MODEL:-../embed-candle/models/granite}
PY=".venv/bin/python -I"
K=4
for k in $(seq 0 $((K - 1))); do
  $PY py/embed.py "$M" data/wiki/corpus_rest.jsonl "data/wiki/crest.f32.$k" --field text --threads 1 --shard "$k/$K" \
    >> "data/wiki/crest.f32.$k.log" 2>&1 &
done
wait
$PY py/merge.py data/wiki/crest.f32 $K data/wiki/crest.f32
$PY - <<'PYEOF'
import numpy as np
a = np.fromfile("data/wiki/c100k.f32", dtype=np.float32).reshape(-1, 384)
b = np.fromfile("data/wiki/crest.f32", dtype=np.float32).reshape(-1, 384)
n = len(a) + len(b)
m = np.empty((n, 384), dtype=np.float32)
idx = np.arange(n)
m[idx % 10 == 0] = a
m[idx % 10 != 0] = b
m.tofile("data/wiki/c1m.f32")
print("c1m", m.shape, "norm min/max", float(np.linalg.norm(m, axis=1).min()), float(np.linalg.norm(m, axis=1).max()))
PYEOF
echo RESUME_DONE
