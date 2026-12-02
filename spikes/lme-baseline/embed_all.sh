#!/usr/bin/env bash
# Embeds the questions, the unique user turns and the unique session documents with
# granite-embedding-97m-multilingual-r2 (ort f32), 4 processes x 1 thread, niced.
#
# Shared-machine etiquette (the machine also runs spike S-6): starts when S-6's 1M embedding has
# finished or the 1-minute load is below 2, and only while no S-6 `vec` process runs and at least
# 6 GiB of memory are available (the four processes take ~1 GB each; on 2026-12-02 the first run,
# without this memory check, pushed the shared cgroup over its limit and the OOM killer took S-6's
# 10.6 GB `vec`); runs at nice 10 and pauses (SIGSTOP of its own PIDs only) while S-6's
# after_1m.sh is in its load-gated timed sections. Resumable: re-running continues each shard.
set -euo pipefail
cd "$(dirname "$0")"
M=${MODEL:-../embed-candle/models/granite}
PY=".venv/bin/python -I"
K=4
S6=../search-scale
mkdir -p data/emb

s6_embedding() { [ -f "$S6/data/resume_1m.log" ] && ! grep -q RESUME_DONE "$S6/data/resume_1m.log" && pgrep -f '^bash ./resume_1m.sh' >/dev/null; }
s6_timed() { pgrep -f '^bash ./after_1m.sh' >/dev/null && grep -qs '\[load\]' "$S6/out/run_vec_wiki_1m.log" "$S6/out/run_lex_wiki_1m_quiet.log"; }
load1() { cut -d' ' -f1 /proc/loadavg; }
mem_gib() { awk '/MemAvailable/ {printf "%d", $2 / 1048576}' /proc/meminfo; }
s6_vec() { pgrep -f 'target/release/vec' >/dev/null; }

until { ! s6_embedding || awk -v l="$(load1)" 'BEGIN{exit !(l < 2)}'; } && ! s6_vec && [ "$(mem_gib)" -ge 6 ]; do
  echo "$(date +%T) waiting: load $(load1), $(mem_gib) GiB available, S-6 embedding/vec running?"; sleep 30
done
echo "$(date +%T) start, load $(load1)"

run_sharded() {  # name
  local pids=() stopped=0
  if [ -f "data/emb/$1.f32" ] && [ "$(stat -c %s "data/emb/$1.f32")" = "$(( $(wc -l < "data/work/$1.jsonl") * 384 * 4 ))" ]; then
    echo "$(date +%T) $1 already embedded"; return
  fi
  for k in $(seq 0 $((K - 1))); do
    nice -n 10 $PY py/embed.py "$M" "data/work/$1.jsonl" "data/emb/$1.f32.$k" --threads 1 --shard "$k/$K" \
      >> "data/emb/$1.f32.$k.log" 2>&1 &
    pids+=($!)
  done
  while kill -0 "${pids[@]}" 2>/dev/null; do
    if s6_timed; then
      [ $stopped = 0 ] && { kill -STOP "${pids[@]}" 2>/dev/null || true; stopped=1; echo "$(date +%T) paused for S-6 timed runs"; }
    elif [ $stopped = 1 ]; then
      kill -CONT "${pids[@]}" 2>/dev/null || true; stopped=0; echo "$(date +%T) resumed"
    fi
    sleep 10
  done
  local rc=0
  for p in "${pids[@]}"; do wait "$p" || rc=1; done
  [ $rc = 0 ] || { echo "a shard of $1 failed"; exit 1; }
  $PY py/embed.py --merge "data/emb/$1.f32" $K
  echo "$(date +%T) $1 done"
}

nice -n 10 $PY py/embed.py "$M" data/work/queries.jsonl data/emb/queries.f32 --threads 1 > data/emb/queries.f32.log 2>&1
run_sharded turns
run_sharded sessions
echo EMBED_ALL_DONE
