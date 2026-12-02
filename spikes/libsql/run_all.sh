#!/usr/bin/env bash
# Reproduces every result in RESULTS.md (see §12). Timed sections wait up to SPIKE_MAX_WAIT_S for a
# 1-minute load < 1.5 and record the load. Steps continue after a failure.
set -uo pipefail
cd "$(dirname "$0")"
mkdir -p out data
for f in sqlite libsql libsql-mc; do cargo build --release --features $f --target-dir target/$f || exit 1; done
S=./target/sqlite/release; L=./target/libsql/release; M=./target/libsql-mc/release
# Compatibility (not timed)
for e in sqlite libsql; do T=./target/$e/release
  $T/probe ddl > out/probe_ddl_$e.txt 2>&1; $T/probe features > out/probe_features_$e.txt 2>&1; done
$L/probe vector > out/probe_vector_libsql.txt 2>&1
$M/probe encryption data/probe_enc > out/probe_encryption_libsql-mc.txt 2>&1
# Interop: see RESULTS.md §12 (probe interop-make / interop-check with both binaries and sqlite3)
# Parity at 100k (ABBA) and the 256-store fleet
FLEET=1 ./run_parity.sh
SKIP_LOAD=1 ./run_parity_more.sh
# Crash tests
$L/crash --iters 50 > out/crash_libsql.txt 2>&1
$L/crash --iters 50 --dir data/crash_noidx --index "" > out/crash_libsql_noindex.txt 2>&1
$S/crash --iters 50 > out/crash_sqlite.txt 2>&1
# Real embeddings (100k Simple English Wikipedia sentences, S-6's corpus_100k.jsonl) + S-6's 1,000 query vectors
../embed-candle/.venv/bin/python -I py/embed.py ../embed-candle/models/granite ../search-scale/data/wiki/corpus_100k.jsonl text data/emb/wiki_c100k.f32 --threads 4
CORPUS=data/emb/wiki_c100k.f32 QUERIES=../search-scale/data/wiki/queries.f32 N=100000 TAG=wiki ./run_vec.sh none f32_1bit f32_8 f8_1bit
CORPUS=data/emb/wiki_c100k.f32 QUERIES=../search-scale/data/wiki/queries.f32 N=100000 TAG=wiki_sl1000 OPTS="'search_l=1000'" ./run_vec.sh f32_1bit
# 1M parity on one shared file, encryption overhead
./run_1m.sh; ./run_1m_writes.sh; ./run_1m_more.sh; ./run_1m_open.sh
./run_enc3.sh
python3 tables.py --only=r3,r4; python3 -c "import tables; tables.vec_table(); tables.enc_table()"
