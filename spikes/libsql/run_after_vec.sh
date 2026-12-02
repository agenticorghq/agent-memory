#!/usr/bin/env bash
# Queued after run_vec.sh: f32_1bit with search_l=1000, then the 1M parity, then encryption round 2.
set -uo pipefail
cd "$(dirname "$0")"
while pgrep -f run_vec.sh > /dev/null; do sleep 10; done
CORPUS=data/emb/wiki_c100k.f32 QUERIES=../search-scale/data/wiki/queries.f32 N=100000 TAG=wiki_sl1000 OPTS="'search_l=1000'" ./run_vec.sh f32_1bit > out/run_vec_100000_wiki_sl1000.log 2>&1
./run_1m.sh > out/run_1m.log 2>&1
./run_enc2.sh > out/run_enc2.log 2>&1
echo "== all done $(date -u +%H:%M:%S)"
