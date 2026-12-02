#!/usr/bin/env bash
# Parity benchmarks, engines interleaved (ABBA). Each timed section waits up to SPIKE_MAX_WAIT_S for a
# 1-minute load < 1.5 and records the load it started at (out/bench_*.json: load1_before_*).
set -uo pipefail
cd "$(dirname "$0")"
mkdir -p out data
export SPIKE_MAX_WAIT_S=${SPIKE_MAX_WAIT_S:-15}
S=./target/sqlite/release/bench
L=./target/libsql/release/bench
step() { echo "== $(date -u +%H:%M:%S) load $(cut -d' ' -f1-3 /proc/loadavg) free $(df -h / | tail -1 | awk '{print $4}'): $*"; "$@"; echo "== exit $?"; }
N=${N:-100000}
if [ "${SKIP_LOAD:-0}" != 1 ]; then
  step sh -c "$S --n $N --rebuild --phases load --tag load > out/run_sqlite_${N}_load.txt 2>&1"
  step sh -c "$L --n $N --rebuild --phases load --tag load > out/run_libsql_${N}_load.txt 2>&1"
fi
step sh -c "$S --n $N --phases query,write,open --tag r1 > out/run_sqlite_${N}_r1.txt 2>&1"
step sh -c "$L --n $N --phases query,write,open --tag r1 > out/run_libsql_${N}_r1.txt 2>&1"
step sh -c "$L --n $N --phases query,write,open --tag r2 > out/run_libsql_${N}_r2.txt 2>&1"
step sh -c "$S --n $N --phases query,write,open --tag r2 > out/run_sqlite_${N}_r2.txt 2>&1"
if [ "${FLEET:-0}" = 1 ]; then
  step sh -c "$S --n 1000 --rebuild --phases load,fleet --stores 256 --tag fleet > out/run_sqlite_fleet.txt 2>&1"
  step sh -c "$L --n 1000 --rebuild --phases load,fleet --stores 256 --tag fleet > out/run_libsql_fleet.txt 2>&1"
fi
echo "== done $(date -u +%H:%M:%S)"
