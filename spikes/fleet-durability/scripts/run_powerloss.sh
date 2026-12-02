#!/usr/bin/env bash
# Part 1: power-loss tests on LazyFS. Outputs in out/powerloss_*.txt. Counts only: no load gate needed.
set -euo pipefail
cd "$(dirname "$0")/.."
D=$PWD/data/lazyfs
P="--mnt $D/mnt --root $D/root --fifo $D/faults.fifo --done $D/done.fifo"
mount | grep -q "$D/mnt" || scripts/lazyfs.sh start
# Run a copy: a rebuild while the test runs must not replace the binary under the children.
mkdir -p data/bin && cp target/release/powerloss data/bin/powerloss
./data/bin/powerloss sqlite $P --iters "${ITERS:-60}" --sync full   > out/powerloss_sqlite_full.txt
./data/bin/powerloss sqlite $P --iters "${NITERS:-20}" --sync normal > out/powerloss_sqlite_normal.txt
./data/bin/powerloss spool  $P --iters "${ITERS:-60}"              > out/powerloss_spool_fsync.txt
./data/bin/powerloss spool  $P --iters "${NITERS:-20}" --no-fsync   > out/powerloss_spool_nofsync.txt
tail -n 1 out/powerloss_*.txt
