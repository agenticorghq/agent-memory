#!/usr/bin/env bash
# Builds the four spike binaries (candle only, ort static, ort load-dynamic, tract) into out/bin.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p out/bin
cargo build --release
cp target/release/embed-candle-spike out/bin/spike-candle
cp target/release/probe_base target/release/probe_tok target/release/probe_candle out/bin/
cargo build --release --features ort-download   # downloads ONNX Runtime 1.31.0 from cdn.pyke.io
cp target/release/embed-candle-spike out/bin/spike-ort-static
cp target/release/probe_ort out/bin/probe_ort_static
cargo build --release --features ort-dynamic    # dlopen()s ORT_DYLIB_PATH at run time
cp target/release/embed-candle-spike out/bin/spike-ort-dyn
cp target/release/probe_ort out/bin/probe_ort_dyn
cargo build --release --features tract
cp target/release/embed-candle-spike out/bin/spike-tract
cp target/release/probe_tract out/bin/probe_tract
ls -la out/bin
