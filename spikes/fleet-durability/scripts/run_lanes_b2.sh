#!/usr/bin/env bash
# Part 3 (b) again, after the first (b) series ran past its time box under load: the raw fsync
# probe and the runs the verdict rests on, each behind the load gate. Output: out/lanes_b2.jsonl,
# out/fsync_probe.txt.
set -euo pipefail
cd "$(dirname "$0")/.."
L=data/bin/lanes
wait_quiet() { while :; do l=$(cut -d' ' -f1 /proc/loadavg); awk "BEGIN{exit !($l < 1.5)}" && { echo "$l"; return; }; [ "$(date +%s)" -gt "${SPIKE_DEADLINE:-9999999999}" ] && { echo "$l(flagged)"; return; }; echo "[load] $l, waiting before $1" >&2; sleep 10; done; }
for t in 1 4 16; do l=$(wait_quiet "fsync probe $t"); python3 -I scripts/fsync_probe.py data/fsyncprobe 1000 $t; done > out/fsync_probe.txt
{
$L --root data/fleet --agents 100 --pool 4 --clients 100 --secs 15 --label b2_closed_pool4
$L --root data/fleet --agents 100 --pool 16 --clients 100 --secs 15 --label b2_closed_pool16
$L --root data/fleet --agents 100 --pool 4 --rate 500 --secs 15 --label b2_open_500_pool4
$L --root data/fleet --agents 100 --pool 4 --rate 1000 --secs 15 --label b2_open_1000_pool4
$L --root data/fleet --agents 100 --pool 4 --rate 2000 --secs 15 --label b2_open_2000_pool4
$L --root data/fleet --agents 100 --pool 4 --clients 100 --secs 15 --sync-mode syncfs --label b2_closed_pool4_syncfs
$L --root data/fleet --agents 100 --pool 4 --rate 2000 --secs 15 --sync-mode syncfs --label b2_open_2000_pool4_syncfs
$L --root data/fleet --agents 100 --pool 4 --rate 5000 --secs 15 --sync-mode syncfs --label b2_open_5000_pool4_syncfs
} > out/lanes_b2.jsonl
echo done
