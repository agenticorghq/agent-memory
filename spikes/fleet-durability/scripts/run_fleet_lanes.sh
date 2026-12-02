#!/usr/bin/env bash
# Parts 2 and 3: fleet of 2,000 stores and writer-lane concurrency. Every timed step waits for a
# 1-minute load average < 1.5 (wait_for_quiet) and records it. Outputs in out/.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p data/bin && for b in fleet lanes powerloss; do cp target/release/$b data/bin/$b; done
F=data/bin/fleet; L=data/bin/lanes
if [ ! -f data/fleet/registry.db ]; then
  [ -d data/templates ] || for k in 0 1 2; do $F gen --out data/templates --templates 50 --only $k & done; wait
  $F clone --templates-dir data/templates --root data/fleet --stores 2000
fi
[ -f out/fleet_footprint.json ] || $F footprint --root data/fleet --open 256 > out/fleet_footprint.json
[ -s out/spool_bench.txt ] || ./data/bin/powerloss spool-bench --dir data/spoolbench --n 2000 > out/spool_bench.txt
[ -s out/fleet_opencost.txt ] || $F opencost --root data/fleet --n 200 > out/fleet_opencost.txt
for s in 0.8 1.0 1.2; do [ -s out/fleet_run_zipf$s.json ] || $F run --root data/fleet --zipf $s --requests 30000 --warmup 5000 --residency > out/fleet_run_zipf$s.json; done
# Part 3 (a): one agent, 16 writers; baselines with 1 writer and with a 2 ms batching window.
{
$L --root data/fleet --agents 1 --pool 4 --clients 1  --secs 15 --label a_1client
$L --root data/fleet --agents 1 --pool 4 --clients 16 --secs 20 --label a_16clients
$L --root data/fleet --agents 1 --pool 4 --clients 16 --secs 20 --window-ms 2 --label a_16clients_window2ms
$L --root data/fleet --agents 1 --pool 4 --clients 64 --secs 20 --label a_64clients
} > out/lanes_a.jsonl
# Part 3 (b): 100 agents, 100 lanes, one disk.
{
for p in 4 8 1; do $L --root data/fleet --agents 100 --pool $p --clients 100 --secs 20 --label b_closed_pool$p; done
for r in 2000 5000 10000; do $L --root data/fleet --agents 100 --pool 4 --rate $r --secs 20 --label b_open_${r}_pool4; done
$L --root data/fleet --agents 100 --pool 4 --clients 100 --secs 20 --sync-mode syncfs --label b_closed_pool4_syncfs
$L --root data/fleet --agents 100 --pool 4 --rate 5000 --secs 20 --sync-mode syncfs --label b_open_5000_pool4_syncfs
} > out/lanes_b.jsonl
$F migrate --root data/fleet --stores 2000 --backup-sample 50 > out/fleet_migrate.json
echo done
