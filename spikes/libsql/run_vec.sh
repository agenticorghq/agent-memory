#!/usr/bin/env bash
# Native vector index (libSQL) vs core-resident binary codes, on the same vectors.
# Usage: CORPUS=<f32> QUERIES=<f32> N=100000 TAG=wiki ./run_vec.sh variant [variant ...]
set -uo pipefail
cd "$(dirname "$0")"
export SPIKE_MAX_WAIT_S=${SPIKE_MAX_WAIT_S:-15}
L=./target/libsql/release/vecidx
step() { echo "== $(date -u +%H:%M:%S) load $(cut -d' ' -f1-3 /proc/loadavg) free $(df -h / | tail -1 | awk '{print $4}'): $*"; "$@"; echo "== exit $?"; }
for v in "$@"; do
  step sh -c "$L --corpus $CORPUS --queries $QUERIES --n $N --nq ${NQ:-1000} --variant $v --tag $TAG ${OPTS:+--opts \"$OPTS\"} --rebuild > out/run_vec_${v}_${N}_${TAG}.txt 2>&1"
  if [ "${KEEP:-0}" != 1 ]; then rm -f data/vec/vec_libsql_${v}_${N}.db*; fi
done
echo "== done $(date -u +%H:%M:%S)"
