#!/usr/bin/env bash
# Two more ABBA rounds at 100k (r3, r4), queued after the other runs, to tighten the parity numbers.
set -uo pipefail
cd "$(dirname "$0")"
while pgrep -f run_after_vec.sh > /dev/null; do sleep 10; done
export SPIKE_MAX_WAIT_S=${SPIKE_MAX_WAIT_S:-15}
S=./target/sqlite/release/bench
L=./target/libsql/release/bench
step() { echo "== $(date -u +%H:%M:%S) load $(cut -d' ' -f1-3 /proc/loadavg): $*"; "$@"; echo "== exit $?"; }
step sh -c "$L --n 100000 --phases query,write,open --tag r3 > out/run_libsql_100000_r3.txt 2>&1"
step sh -c "$S --n 100000 --phases query,write,open --tag r3 > out/run_sqlite_100000_r3.txt 2>&1"
step sh -c "$S --n 100000 --phases query,write,open --tag r4 > out/run_sqlite_100000_r4.txt 2>&1"
step sh -c "$L --n 100000 --phases query,write,open --tag r4 > out/run_libsql_100000_r4.txt 2>&1"
echo "== done $(date -u +%H:%M:%S)"
