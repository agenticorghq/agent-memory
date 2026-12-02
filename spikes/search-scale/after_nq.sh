#!/usr/bin/env bash
# Untimed work on the quality set once its embeddings exist: lexical/vector/hybrid NDCG and the
# binary-code recall on NQ passages.
set -euo pipefail
cd "$(dirname "$0")"
until [ -s data/nq/corpus.f32 ] && grep -q 'data/nq/corpus.f32 (' data/embed_all.log; do sleep 20; done
./target/release/lex --set nq --corpus data/nq/corpus.jsonl --db data/nq/lex.db --tag nq --phases quality \
  --qrels data/nq/qrels.tsv --vectors data/nq/corpus.f32 --qvectors data/nq/queries.f32 > out/run_lex_nq_quality.log 2>&1
RAYON_NUM_THREADS=2 ./target/release/vec --corpus data/nq/corpus.f32 --queries data/nq/queries.f32 --db data/nq/vec.db --tag nq --phases recall --nq 1000 > out/run_vec_nq.log 2>&1
echo AFTER_NQ_DONE >> out/run_lex_nq_quality.log
