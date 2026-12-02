#!/usr/bin/env bash
# Runs every benchmark configuration, one process each, after the machine is quiet.
# Usage: ./run_bench.sh [label-filter-regex]
# Before each run it waits until the 1-minute load average is < 1.5 (other builds share the
# machine). Each run writes out/bench/<label>.json and .log.
set -uo pipefail
cd "$(dirname "$0")"
mkdir -p out/bench
FILTER="${1:-.}"
export ORT_DYLIB_PATH="${ORT_DYLIB_PATH:-$PWD/.venv/lib/python3.13/site-packages/onnxruntime/capi/libonnxruntime.so.1.32.0}"
M=models/granite

# label | binary | threads | extra args
CONFIGS=(
  "candle-f32-t4|spike-candle|4|--backend candle --dtype f32 --load pread"
  "ort-f32-t4|spike-ort-static|4|--backend ort --onnx model.onnx"
  "tract-f32-t4|spike-tract|4|--backend tract --onnx model.onnx"
  "candle-f32-t1|spike-candle|1|--backend candle --dtype f32 --load pread"
  "candle-f32-t2|spike-candle|2|--backend candle --dtype f32 --load pread"
  "ort-f32-t1|spike-ort-static|1|--backend ort --onnx model.onnx"
  "tract-f32-t1|spike-tract|1|--backend tract --onnx model.onnx"
  "candle-f16-t4|spike-candle|4|--backend candle --dtype f16 --load pread"
  "candle-f16-t1|spike-candle|1|--backend candle --dtype f16 --load pread"
  "candle-bf16-t4|spike-candle|4|--backend candle --dtype bf16 --load pread"
  "candle-q8_0-t4|spike-candle|4|--backend candle --dtype f32 --load pread --quant q8_0"
  "ort-q8-t4|spike-ort-static|4|--backend ort --onnx model_quint8_avx2.onnx"
  "ort-q8-t1|spike-ort-static|1|--backend ort --onnx model_quint8_avx2.onnx"
  "tract-q8-t4|spike-tract|4|--backend tract --onnx model_quint8_avx2.onnx"
  # Load time and memory only:
  "load-candle-f32-mmap|spike-candle|4|--backend candle --dtype f32 --load mmap --only-load 1"
  "load-candle-f32-read|spike-candle|4|--backend candle --dtype f32 --load read --only-load 1"
  "load-candle-f32-embf32|spike-candle|4|--backend candle --dtype f32 --load mmap --emb f32 --only-load 1"
  "load-candle-f16-pread|spike-candle|4|--backend candle --dtype f16 --load pread --only-load 1"
  "load-candle-q8_0-pread|spike-candle|4|--backend candle --dtype f32 --load pread --quant q8_0 --only-load 1"
  "load-candle-upstream|spike-candle|4|--backend candle-upstream --only-load 1"
  "load-ort-dyn-f32|spike-ort-dyn|4|--backend ort --onnx model.onnx --only-load 1"
)

wait_quiet() {
  local waited=0
  until awk '{exit !($1 < 1.5)}' /proc/loadavg; do
    sleep 15; waited=$((waited + 15))
  done
  echo "$waited"
}

for c in "${CONFIGS[@]}"; do
  IFS='|' read -r label bin threads args <<<"$c"
  [[ "$label" =~ $FILTER ]] || continue
  waited=$(wait_quiet)
  load=$(cut -d' ' -f1-3 /proc/loadavg)
  echo "== $label (waited ${waited}s for load < 1.5; loadavg at start: $load)" | tee "out/bench/$label.log"
  # shellcheck disable=SC2086
  RAYON_NUM_THREADS=$threads CANDLE_NUM_THREADS=$threads \
    "out/bin/$bin" bench --model $M --threads "$threads" --label "$label" $args \
    --long-runs 5 --json "out/bench/$label.json" 2>&1 | grep --line-buffered -v -E "^\s*$" | tee -a "out/bench/$label.log"
  echo "loadavg at end: $(cut -d' ' -f1-3 /proc/loadavg)" | tee -a "out/bench/$label.log"
done
