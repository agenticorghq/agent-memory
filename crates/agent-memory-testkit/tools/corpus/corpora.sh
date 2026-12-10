#!/usr/bin/env bash
# Rebuilds the pinned bench corpora of evaluation §4 and §5 (plan A12): the BEIR NQ subset and the
# Simple English Wikipedia scale set, from pinned revisions, and their real embeddings with the
# pinned model through our own embedder. Nothing here is committed: everything lands under
# $CORPORA_DIR (default /home/user/bench-data/corpora) and is checked against manifest.json.
#
#   corpora.sh fetch     download the four pinned sources, sha256-checked (untrusted data, own dir)
#   corpora.sh prep      prepare the NQ subset (100k passages, every judged one) and the 1M
#                        Simple English Wikipedia sentences (the 100k set is every 10th row)
#   corpora.sh embed     embed the wiki 100k set and the query sets with the pinned model
#                        (agent-memory-bench corpus-embed); long: about 15-40 minutes on 4 cores
#   corpora.sh embed-1m  the 1M sentences (the 900k not in the 100k set, about 3.5 h), resumable;
#                        not part of `all`
#   corpora.sh verify    check every file against manifest.json
#   corpora.sh all       fetch, prep, embed, verify
#
# Python (prep only) needs pyarrow: set PYTHON to an interpreter that has it (a venv with
# `pip install pyarrow==26.0.1`). The scripts prep_nq.py and prep_wiki.py are S-6's, unchanged.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
D=${CORPORA_DIR:-/home/user/bench-data/corpora}
PY=${PYTHON:-python3}
BENCH=${BENCH:-agent-memory-bench}
MODEL=${AGENT_MEMORY_MODEL_DIR:-spikes/embed-candle/models/granite}
HF=https://huggingface.co/datasets
mkdir -p "$D/raw/nq" "$D/raw/nq-qrels" "$D/raw/simplewiki" "$D/nq" "$D/wiki"

get() { # url dest sha256
  if [ -f "$2" ] && echo "$3  $2" | sha256sum -c --quiet - 2>/dev/null; then echo "have $2"; return; fi
  curl -sSL --fail -o "$2.part" "$1"
  echo "$3  $2.part" | sha256sum -c --quiet - || { echo "sha256 mismatch for $1" >&2; rm -f "$2.part"; exit 1; }
  mv "$2.part" "$2"
}

# Every pinned value is read from manifest.json (one place); this prints "key value" lines.
m() { "$PY" -I - "$HERE/manifest.json" "$@" <<'PYEOF'
import json, sys
d = json.load(open(sys.argv[1]))
for k in sys.argv[2:]:
    v = d
    for p in k.split("."):
        v = v[p]
    print(v)
PYEOF
}

fetch() {
  get "$HF/BeIR/nq/resolve/$(m sources.nq_corpus.revision)/corpus/corpus-00000-of-00001.parquet" "$D/raw/nq/corpus.parquet" "$(m sources.nq_corpus.sha256)"
  get "$HF/BeIR/nq/resolve/$(m sources.nq_queries.revision)/queries/queries-00000-of-00001.parquet" "$D/raw/nq/queries.parquet" "$(m sources.nq_queries.sha256)"
  get "$HF/BeIR/nq-qrels/resolve/$(m sources.nq_qrels.revision)/test.tsv" "$D/raw/nq-qrels/test.tsv" "$(m sources.nq_qrels.sha256)"
  get "$HF/wikimedia/wikipedia/resolve/$(m sources.simplewiki.revision)/20231101.simple/train-00000-of-00001.parquet" "$D/raw/simplewiki/train.parquet" "$(m sources.simplewiki.sha256)"
}

prep() {
  "$PY" -I "$HERE/prep_nq.py" "$D/raw/nq/corpus.parquet" "$D/raw/nq/queries.parquet" "$D/raw/nq-qrels/test.tsv" "$D/nq" 100000
  "$PY" -I "$HERE/prep_wiki.py" "$D/raw/simplewiki/train.parquet" "$D/wiki" 1000000 1000
  # The 100k scale set: every 10th row of the 1M set, order kept.
  awk 'NR % 10 == 1' "$D/wiki/corpus.jsonl" >"$D/wiki/corpus_100k.jsonl"
}

embed() {
  # Document texts: the 100k sentences. Queries: the 1,000 held-out sentences and the NQ questions.
  "$BENCH" corpus-embed --model "$MODEL" --in "$D/wiki/corpus_100k.jsonl" --out "$D/wiki/c100k.f32"
  "$BENCH" corpus-embed --model "$MODEL" --in "$D/wiki/queries.jsonl" --out "$D/wiki/queries.f32" --query
  "$BENCH" corpus-embed --model "$MODEL" --in "$D/nq/queries.jsonl" --out "$D/nq/queries.f32" --query
}

embed_1m() {
  # The 1M real-embedding set for the C7b scale bench (`agent-memory-bench scale`). The 100k set is
  # every 10th row of it and already embedded, so only the other 900k rows are (about 3.5 h on a
  # 4-vCPU VM, resumable), then the two files are interleaved back into corpus order.
  awk 'NR % 10 != 1' "$D/wiki/corpus.jsonl" >"$D/wiki/corpus_rest.jsonl"
  "$BENCH" corpus-embed --model "$MODEL" --in "$D/wiki/corpus_rest.jsonl" --out "$D/wiki/crest.f32"
  "$PY" -I - "$D/wiki/c100k.f32" "$D/wiki/crest.f32" "$D/wiki/c1m.f32" <<'PYEOF'
import sys
row = 384 * 4
with open(sys.argv[1], "rb") as a, open(sys.argv[2], "rb") as b, open(sys.argv[3] + ".part", "wb") as out:
    n = 0
    while True:
        r = a.read(row) if n % 10 == 0 else b.read(row)
        if not r:
            break
        out.write(r)
        n += 1
print(f"{n} rows")
PYEOF
  mv "$D/wiki/c1m.f32.part" "$D/wiki/c1m.f32"
}

verify() {
  "$PY" -I - "$HERE/manifest.json" "$D" <<'PYEOF'
import hashlib, json, os, sys
man = json.load(open(sys.argv[1])); root = sys.argv[2]
bad = 0
for group in ("sources", "prepared", "embeddings"):
    for name, e in man.get(group, {}).items():
        rel = e.get("path")
        sha = e.get("sha256")
        if not rel or not sha or sha.startswith("TODO"):
            print(f"{group}/{name}: not pinned yet"); continue
        p = os.path.join(root, rel)
        if not os.path.isfile(p):
            if e.get("optional"):
                print(f"{group}/{name}: not built (optional)"); continue
            print(f"{group}/{name}: MISSING {p}"); bad += 1; continue
        h = hashlib.sha256()
        with open(p, "rb") as f:
            for chunk in iter(lambda: f.read(1 << 20), b""):
                h.update(chunk)
        ok = h.hexdigest() == sha
        print(f"{group}/{name}: {'ok' if ok else 'MISMATCH ' + h.hexdigest()}")
        bad += 0 if ok else 1
sys.exit(1 if bad else 0)
PYEOF
}

case "${1:-}" in
fetch) fetch ;;
prep) prep ;;
embed) embed ;;
embed-1m) embed_1m ;;
verify) verify ;;
all) fetch; prep; embed; verify ;;
*) echo "usage: $0 fetch|prep|embed|verify|all"; exit 2 ;;
esac
