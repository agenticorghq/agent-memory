#!/usr/bin/env bash
# Embeds the quality set (NQ subset) and the scale set (Simple English Wikipedia sentences) with
# granite-embedding-97m-multilingual-r2, ONNX f32, 4 processes x 1 thread (faster than 1 x 4).
set -euo pipefail
cd "$(dirname "$0")"
M=${MODEL:-../embed-candle/models/granite}
PY=".venv/bin/python -I"
K=4
shards() {  # in.jsonl field out.f32
  for k in $(seq 0 $((K - 1))); do
    $PY py/embed.py "$M" "$1" "$3.$k" --field "$2" --threads 1 --shard "$k/$K" > "$3.$k.log" 2>&1 &
  done
  wait
  $PY py/merge.py "$3" $K "$3"
}
$PY py/embed.py "$M" data/nq/queries.jsonl data/nq/queries.f32 --threads 4 > data/nq/queries.f32.log
$PY py/embed.py "$M" data/wiki/queries.jsonl data/wiki/queries.f32 --threads 4 > data/wiki/queries.f32.log
shards data/nq/corpus.jsonl emb data/nq/corpus.f32
$PY py/split_wiki.py data/wiki
shards data/wiki/corpus_100k.jsonl text data/wiki/c100k.f32
shards data/wiki/corpus_rest.jsonl text data/wiki/crest.f32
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
print("c1m", m.shape)
PYEOF
echo ALL DONE
