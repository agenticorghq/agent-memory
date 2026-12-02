#!/usr/bin/env bash
# Spike S-6: search at scale on real data. Reproduces every result in out/ from scratch.
# Timed sections wait for 1-minute load < 1.5 themselves (wait_for_quiet in src/lib.rs).
set -euo pipefail
cd "$(dirname "$0")"
PY=".venv/bin/python -I"

# 0. Toolchain and Python (data prep and embedding only)
python3 -m venv .venv && .venv/bin/pip install -q onnxruntime==1.32.0 tokenizers==0.23.3 numpy==2.5.5 pyarrow==26.0.1
cargo build --release

# 1. Downloads (untrusted data in their own directories; revisions pinned; sha256 in out/sources_sha256.txt)
mkdir -p data/raw/nq data/raw/nq-qrels data/raw/simplewiki
HF=https://huggingface.co/datasets
curl -sSL -o data/raw/nq/corpus.parquet  $HF/BeIR/nq/resolve/b7253e6c379163d024ddb1d6948152a91a2e3b46/corpus/corpus-00000-of-00001.parquet
curl -sSL -o data/raw/nq/queries.parquet $HF/BeIR/nq/resolve/b7253e6c379163d024ddb1d6948152a91a2e3b46/queries/queries-00000-of-00001.parquet
curl -sSL -o data/raw/nq-qrels/test.tsv  $HF/BeIR/nq-qrels/resolve/519acd4e48bb3e5da22b2b888ce36c614f4f2bc9/test.tsv
curl -sSL -o data/raw/simplewiki/train.parquet $HF/wikimedia/wikipedia/resolve/b04c8d1ceb2f5cd4588862100d08de323dccfbaa/20231101.simple/train-00000-of-00001.parquet
sha256sum -c out/sources_sha256.txt

# 2. Corpora
$PY py/prep_nq.py data/raw/nq/corpus.parquet data/raw/nq/queries.parquet data/raw/nq-qrels/test.tsv data/nq 100000
$PY py/prep_wiki.py data/raw/simplewiki/train.parquet data/wiki 1000000 1000

# 3. Embeddings (granite-embedding-97m-multilingual-r2, ONNX f32; model files from spikes/embed-candle)
$PY py/embed.py ../embed-candle/models/granite --check ../embed-candle/inputs.json --ref ../embed-candle/out/ref_st_f32.f32
./embed_all.sh

# 4. Lexical stores and latency (scale set), quality + hybrid (quality set)
./target/release/lex --set wiki --corpus data/wiki/corpus_100k.jsonl --db data/wiki/lex_100k.db --tag wiki_100k --phases build,latency --nmax 500
./target/release/lex --set wiki --corpus data/wiki/corpus.jsonl      --db data/wiki/lex_1m.db   --tag wiki_1m   --phases build,latency --nmax 200
./target/release/lex --set nq --corpus data/nq/corpus.jsonl --db data/nq/lex.db --tag nq --phases build,quality,quality2 \
  --qrels data/nq/qrels.tsv --vectors data/nq/corpus.f32 --qvectors data/nq/queries.f32

# 5. Vectors: recall (held-out sentences; NQ questions as a second query set), latency, HNSW
./target/release/vec --corpus data/wiki/c100k.f32 --queries data/wiki/queries.f32 --queries2 data/nq/queries.f32 \
  --xmean data/nq/corpus.f32 --db data/wiki/vec_100k.db --tag wiki_100k --phases build,recall,latency,hnsw --nlat 500
# 1M latency on the 100k vectors tiled 10x (values do not change scan or rerank cost)
./target/release/vec --corpus data/wiki/c100k.f32 --tile 10 --queries data/wiki/queries.f32 \
  --db data/wiki/vec_1m_tiled.db --tag wiki_1m_tiled --phases build,latency --nlat 500
# recall at the largest embedded size (S-6: 180k; with a finished embedding: c1m.f32 from embed_all.sh)
$PY py/assemble_partial.py data/wiki 0
./target/release/vec --corpus data/wiki/c180k.f32 --queries data/wiki/queries.f32 --queries2 data/nq/queries.f32 \
  --xmean data/nq/corpus.f32 --db data/wiki/vec_180k.db --tag wiki_180k --phases recall
./target/release/vec --corpus data/nq/corpus.f32 --queries data/nq/queries.f32 --db data/nq/vec.db --tag nq --phases recall --nq 1000

python3 -I py/tables.py > out/tables.md
