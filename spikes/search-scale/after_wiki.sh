#!/usr/bin/env bash
# Untimed work on the scale set as its embeddings land: memory_vectors stores and recall.
set -euo pipefail
cd "$(dirname "$0")"
until [ -s data/nq/corpus.f32 ] && grep -q 'data/wiki/c100k.f32 (' data/embed_all.log; do sleep 20; done
RAYON_NUM_THREADS=2 ./target/release/vec --corpus data/wiki/c100k.f32 --queries data/wiki/queries.f32 --queries2 data/nq/queries.f32 \
  --xmean data/nq/corpus.f32 --db data/wiki/vec_100k.db --tag wiki_100k --phases build,recall > out/run_vec_wiki_100k_recall.log 2>&1
until grep -q 'c1m' data/embed_all.log; do sleep 20; done
./target/release/vec --corpus data/wiki/c1m.f32 --queries data/wiki/queries.f32 --queries2 data/nq/queries.f32 \
  --xmean data/nq/corpus.f32 --db data/wiki/vec_1m.db --tag wiki_1m --phases build,recall > out/run_vec_wiki_1m_recall.log 2>&1
echo AFTER_WIKI_DONE >> out/run_vec_wiki_1m_recall.log
