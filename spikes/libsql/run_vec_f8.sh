#!/usr/bin/env bash
set -uo pipefail
cd "$(dirname "$0")"
while pgrep -f "run_after_vec.sh|run_parity_more.sh" > /dev/null; do sleep 10; done
CORPUS=data/emb/wiki_c100k.f32 QUERIES=../search-scale/data/wiki/queries.f32 N=100000 TAG=wiki ./run_vec.sh f8_1bit
