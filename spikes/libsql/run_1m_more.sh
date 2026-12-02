#!/usr/bin/env bash
# Two more 1M read rounds (ABBA), queued after the write rounds, while the machine was quieter.
set -uo pipefail
cd "$(dirname "$0")"
while pgrep -f "run_1m_writes.sh" > /dev/null; do sleep 10; done
export SPIKE_MAX_WAIT_S=${SPIKE_MAX_WAIT_S:-15}
S=./target/sqlite/release/bench
L=./target/libsql/release/bench
DB=data/bench/shared_1000000.db
step() { echo "== $(date -u +%H:%M:%S) load $(cut -d' ' -f1-3 /proc/loadavg): $*"; "$@"; echo "== exit $?"; }
step sh -c "$L --n 1000000 --db $DB --phases query --tag r3 > out/run_libsql_1000000_r3.txt 2>&1"
step sh -c "$S --n 1000000 --db $DB --phases query --tag r3 > out/run_sqlite_1000000_r3.txt 2>&1"
step sh -c "$S --n 1000000 --db $DB --phases query --tag r4 > out/run_sqlite_1000000_r4.txt 2>&1"
step sh -c "$L --n 1000000 --db $DB --phases query --tag r4 > out/run_libsql_1000000_r4.txt 2>&1"
echo "== done $(date -u +%H:%M:%S)"
