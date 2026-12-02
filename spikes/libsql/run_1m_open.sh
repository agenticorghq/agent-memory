#!/usr/bin/env bash
# 1M open-cost rounds (ABBA) with the gate open; tags w4/w5 so tables.py merges them with the write rows.
set -uo pipefail
cd "$(dirname "$0")"
while pgrep -f "run_enc3.sh|run_1m_more.sh" > /dev/null; do sleep 10; done
export SPIKE_MAX_WAIT_S=${SPIKE_MAX_WAIT_S:-15}
S=./target/sqlite/release/bench
L=./target/libsql/release/bench
DB=data/bench/shared_1000000.db
step() { echo "== $(date -u +%H:%M:%S) load $(cut -d' ' -f1-3 /proc/loadavg): $*"; "$@"; echo "== exit $?"; }
step sh -c "$S --n 1000000 --db $DB --phases open --tag w4 > out/run_sqlite_1000000_w4.txt 2>&1"
step sh -c "$L --n 1000000 --db $DB --phases open --tag w4 > out/run_libsql_1000000_w4.txt 2>&1"
step sh -c "$L --n 1000000 --db $DB --phases open --tag w5 > out/run_libsql_1000000_w5.txt 2>&1"
step sh -c "$S --n 1000000 --db $DB --phases open --tag w5 > out/run_sqlite_1000000_w5.txt 2>&1"
echo "== done $(date -u +%H:%M:%S)"
