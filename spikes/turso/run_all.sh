#!/usr/bin/env bash
# Reproduces every result in RESULTS.md. Timed sections wait until the 1-minute load average is < 1.5.
# Steps continue after a failure; each step's exit status is logged.
set -uo pipefail
cd "$(dirname "$0")"
mkdir -p out data
cargo build --release || exit 1
B=./target/release
step() { echo "== $(date -u +%H:%M:%S) $*"; "$@"; echo "== exit $? ($(cat /proc/loadavg))"; }
echo "== env"; grep -m1 "model name" /proc/cpuinfo; nproc; free -g | head -2; cat /proc/loadavg
step sh -c "$B/probe runtime > out/probe_runtime_0.8.4.txt 2>&1"
step sh -c "$B/probe ftsload > out/probe_ftsload_0.8.4.txt 2>&1"
for e in turso sqlite; do step sh -c "$B/bench --engine $e --n 100000 --rebuild > out/run_${e}_100000.txt 2>&1"; done
for e in turso sqlite; do step sh -c "$B/crash --engine $e --iters 50 > out/crash_${e}.txt 2>&1"; done
for e in turso sqlite; do step sh -c "$B/bench --engine $e --n 1000 --rebuild --phases load,fleet --stores 256 > out/run_${e}_fleet.txt 2>&1"; done
for e in turso sqlite; do step sh -c "$B/bench --engine $e --n 1000000 --rebuild > out/run_${e}_1000000.txt 2>&1"; done
echo "== done"; cat /proc/loadavg
