#!/usr/bin/env bash
# Extra 1M write rounds (ABBA) on the shared file: the r1 write phases ran under different page-cache
# states (fetch-50-by-rid differed 54x between the two engines' runs), so writes are re-measured
# back to back. Queued after the other runs.
set -uo pipefail
cd "$(dirname "$0")"
while pgrep -f "run_after_vec.sh|run_parity_more.sh" > /dev/null; do sleep 10; done
export SPIKE_MAX_WAIT_S=${SPIKE_MAX_WAIT_S:-15} SPIKE_SKIP_AFTER=1
S=./target/sqlite/release/bench
L=./target/libsql/release/bench
DB=data/bench/shared_1000000.db
step() { echo "== $(date -u +%H:%M:%S) load $(cut -d' ' -f1-3 /proc/loadavg): $*"; "$@"; echo "== exit $?"; }
step sh -c "$L --n 1000000 --db $DB --phases write --tag w2 > out/run_libsql_1000000_w2.txt 2>&1"
step sh -c "$S --n 1000000 --db $DB --phases write --tag w2 > out/run_sqlite_1000000_w2.txt 2>&1"
step sh -c "$S --n 1000000 --db $DB --phases write --tag w3 > out/run_sqlite_1000000_w3.txt 2>&1"
step sh -c "$L --n 1000000 --db $DB --phases write --tag w3 > out/run_libsql_1000000_w3.txt 2>&1"
echo "== done $(date -u +%H:%M:%S)"
