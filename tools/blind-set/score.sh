#!/usr/bin/env bash
# Score a blind set on one checkout: every verifier, with and without verification on read.
#   score.sh <checkout> <set dir with scenes-a.rs and scenes-b.rs> <out dir> <verifier dir>...
# Needs the embedder in AGENT_MEMORY_MODEL_DIR (default ~/.cache/agent-memory/models/granite-r2).
# <checkout> must be clean; its scenes.rs is replaced for the build and put back.
set -euo pipefail
[ $# -ge 4 ] || { sed -n 2,5p "$0"; exit 2; }
checkout=$(realpath "$1"); set=$(realpath "$2"); mkdir -p "$3"; out=$(realpath "$3"); shift 3
scenes=crates/agent-memory-testkit/src/persona/audit/scenes.rs
export AGENT_MEMORY_MODEL_DIR=${AGENT_MEMORY_MODEL_DIR:-$HOME/.cache/agent-memory/models/granite-r2}
export CARGO_INCREMENTAL=0
target=${CARGO_TARGET_DIR:-$checkout/target}

[ -z "$(git -C "$checkout" status --porcelain -- crates apps Cargo.lock)" ] || { echo "$checkout has changes" >&2; exit 1; }
trap 'git -C "$checkout" checkout -q -- "$scenes"' EXIT
for part in a b; do
  # `cp` gives a new mtime, so cargo cannot reuse the binary of the other part.
  cp "$set/scenes-$part.rs" "$checkout/$scenes"
  (cd "$checkout" && cargo build --locked --release -q -p agent-memory-bench)
  cp "$target/release/agent-memory-bench" "$out/bench-$part"
done
! cmp -s "$out/bench-a" "$out/bench-b" || { echo "both parts gave the same binary" >&2; exit 1; }

git -C "$checkout" rev-parse HEAD > "$out/commit"
for verifier in "$@"; do
  for read in true false; do
    for part in a b; do
      name=$(basename "$verifier").$read.$part
      echo "$name" >&2
      # Exit code 1 only means that some check failed; a run without a report stops below.
      AGENT_MEMORY_VERIFIER_DIR=$verifier AGENT_MEMORY_VERIFY_ON_READ=$read "$out/bench-$part" persona \
        --backend sqlite --server --vectors on --split audit --personas 4 --out "$out/$name.json" > "$out/$name.log" 2>&1 || true
      [ -s "$out/$name.json" ] || { cat "$out/$name.log" >&2; exit 1; }
    done
  done
done
python3 -I "$(dirname "$0")/table.py" "$out"
