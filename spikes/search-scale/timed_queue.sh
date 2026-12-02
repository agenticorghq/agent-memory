#!/usr/bin/env bash
# Runs the timed jobs one by one when the machine can be made quiet: pauses this spike's embedding
# processes (SIGSTOP), waits up to 5 min for the 1-minute load to drop below 1.5, runs the job
# (each timed section re-checks the load itself and gives up, exit 3, after SPIKE_MAX_WAIT_S),
# resumes the embedding (SIGCONT), and retries a job that gave up after a minute.
set -uo pipefail
cd "$(dirname "$0")"
export SPIKE_MAX_WAIT_S=300
JOBS=(
  "lex_wiki_1m|true|./target/release/lex --set wiki --corpus data/wiki/corpus.jsonl --db data/wiki/lex_1m.db --tag wiki_1m --phases latency --nmax 60"
  "vec_wiki_1m_tiled|test -s data/wiki/c100k.f32|./target/release/vec --corpus data/wiki/c100k.f32 --tile 10 --queries data/wiki/queries.f32 --db data/wiki/vec_1m_tiled.db --tag wiki_1m_tiled --phases build,latency --nlat 500"
  "vec_wiki_100k|grep -q recall_q2 out/vec_wiki_100k.json 2>/dev/null|./target/release/vec --corpus data/wiki/c100k.f32 --queries data/wiki/queries.f32 --db data/wiki/vec_100k.db --tag wiki_100k --phases latency,hnsw --nlat 500"
)
# only this spike's embedding processes (cwd = this directory), never another spike's
mine() { for p in $(pgrep -f 'py/embed.py'); do [ "$(readlink /proc/$p/cwd)" = "$PWD" ] && echo $p; done; }
resume() { local p; p=$(mine); [ -n "$p" ] && kill -CONT $p; true; }
trap resume EXIT
for j in "${JOBS[@]}"; do
  IFS='|' read -r name pre cmd <<<"$j"
  until eval "$pre"; do sleep 30; done
  while true; do
    # do not pause the embedding while other spikes keep more than 1.2 cores busy
    o=$(python3 -I py/others_cpu.py $(mine) $$)
    if awk -v o="$o" 'BEGIN{exit !(o > 1.2)}'; then sleep 60; continue; fi
    p=$(mine); [ -n "$p" ] && kill -STOP $p
    waited=0
    until awk '{exit !($1 < 1.5)}' /proc/loadavg || [ $waited -ge 300 ]; do sleep 10; waited=$((waited + 10)); done
    if awk '{exit !($1 < 1.5)}' /proc/loadavg; then
      echo "$(date +%T) $name: start (load $(cut -d' ' -f1 /proc/loadavg))"
      $cmd > "out/run_$name.log" 2>&1; rc=$?
      resume
      echo "$(date +%T) $name: exit $rc"
      [ $rc -eq 0 ] && break
    else
      resume
      echo "$(date +%T) $name: not quiet after 5 min (load $(cut -d' ' -f1 /proc/loadavg)); retry in 1 min"
    fi
    sleep 60
  done
done
echo "$(date +%T) all timed jobs done"
