#!/usr/bin/env bash
# 1M parity: one file written by SQLite 3.54.1 (load timed once), then query/write/open on that same
# file by both engines, interleaved ABBA. Each timed section waits up to SPIKE_MAX_WAIT_S for load < 1.5.
set -uo pipefail
cd "$(dirname "$0")"
export SPIKE_MAX_WAIT_S=${SPIKE_MAX_WAIT_S:-15}
S=./target/sqlite/release/bench
L=./target/libsql/release/bench
DB=data/bench/shared_1000000.db
step() { echo "== $(date -u +%H:%M:%S) load $(cut -d' ' -f1-3 /proc/loadavg) free $(df -h / | tail -1 | awk '{print $4}'): $*"; "$@"; echo "== exit $?"; }
if [ "${SKIP_LOAD:-0}" != 1 ]; then
  step sh -c "$S --n 1000000 --rebuild --db $DB --phases load --tag load > out/run_sqlite_1000000_load.txt 2>&1"
fi
step sh -c "$S --n 1000000 --db $DB --phases query,write,open --tag r1 > out/run_sqlite_1000000_r1.txt 2>&1"
step sh -c "$L --n 1000000 --db $DB --phases query,write,open --tag r1 > out/run_libsql_1000000_r1.txt 2>&1"
step sh -c "$L --n 1000000 --db $DB --phases query --tag r2 > out/run_libsql_1000000_r2.txt 2>&1"
step sh -c "$S --n 1000000 --db $DB --phases query --tag r2 > out/run_sqlite_1000000_r2.txt 2>&1"
echo "== done $(date -u +%H:%M:%S)"
