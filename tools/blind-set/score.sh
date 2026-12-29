#!/usr/bin/env bash
# Score a blind set on one checkout: every verifier, with and without verification on read.
#   score.sh <checkout> <set dir> <out dir> <verifier dir>...
# The set is either histories.json, with or without banks.json and groups.json, or scenes-a.rs and scenes-b.rs, which are compiled in.
# <out dir> gets the results without any text of the set (strip.py), so it can be read and shared. The full reports are deleted.
# Needs the embedder in AGENT_MEMORY_MODEL_DIR (default ~/.cache/agent-memory/models/granite-r2). With AGENT_MEMORY_DEEP_VERIFIER_DIR
# set, that verifier reads the best memories again after each of the others. With AGENT_MEMORY_SECOND_STAGE_ADAPTER set, that adapter
# does. Leave both out for a run without a second reading. <out dir>/second-reading says what was set, with a checksum of its files.
# <checkout> must be clean; for a set of scenes its scenes.rs is replaced for the build and put back.
set -euo pipefail
[ $# -ge 4 ] || { sed -n 2,9p "$0"; exit 2; }
tools=$(realpath "$(dirname "$0")")
checkout=$(realpath "$1"); set=$(realpath "$2"); mkdir -p "$3"; out=$(realpath "$3"); shift 3
scenes=crates/agent-memory-testkit/src/persona/audit/scenes.rs
export AGENT_MEMORY_MODEL_DIR=${AGENT_MEMORY_MODEL_DIR:-$HOME/.cache/agent-memory/models/granite-r2}
export CARGO_INCREMENTAL=0
private=$(mktemp -d)  # everything with texts of the set: histories, full reports and logs
restore() { :; }
trap 'restore; rm -rf "$private"' EXIT
target=${CARGO_TARGET_DIR:-$checkout/target}

[ -z "$(git -C "$checkout" status --porcelain -- crates apps Cargo.lock)" ] || { echo "$checkout has changes" >&2; exit 1; }
build() {
  (cd "$checkout" && cargo build --locked --release -q -p agent-memory-bench)
  cp "$target/release/agent-memory-bench" "$private/bench-$1"
}
if [ -f "$set/histories.json" ]; then
  parts=all
  for part in banks groups; do [ ! -f "$set/$part.json" ] || parts="$parts $part"; done
  [ -f "$checkout/crates/agent-memory-testkit/src/persona/authored.rs" ] || { echo "$checkout cannot read histories; merge main" >&2; exit 1; }
  [ ! -f "$set/groups.json" ] || grep -q '"Capture" =>' "$checkout/crates/agent-memory-testkit/src/persona/authored.rs" || {
    echo "$checkout cannot read groups.json; merge main" >&2; exit 1; }
  build all
  for part in $parts; do
    file=histories; [ "$part" = all ] || file=$part
    layout=layout.py; [ "$part" != groups ] || layout=groups.py
    python3 "$tools/$layout" "$set/$file.json" > "$private/$part.replay"
    [ "$part" = all ] || ln "$private/bench-all" "$private/bench-$part"
  done
else
  parts="a b"
  unset AGENT_MEMORY_PERSONA_SET
  restore() { git -C "$checkout" checkout -q -- "$scenes"; }
  for part in $parts; do
    # `cp` gives a new mtime, so cargo cannot reuse the binary of the other part.
    cp "$set/scenes-$part.rs" "$checkout/$scenes"
    build "$part"
  done
  ! cmp -s "$private/bench-a" "$private/bench-b" || { echo "both parts gave the same binary" >&2; exit 1; }
fi

git -C "$checkout" rev-parse HEAD > "$out/commit"
for name in AGENT_MEMORY_DEEP_VERIFIER_DIR AGENT_MEMORY_SECOND_STAGE_ADAPTER AGENT_MEMORY_SECOND_STAGE_CHECK; do
  value=${!name:-none}; sum=
  [ ! -e "$value" ] || sum=" $(find -L "$value" -type f -print0 | sort -z | xargs -0 sha256sum | cut -d' ' -f1 | sha256sum | cut -c1-16)"
  echo "$name=$(basename "$value")$sum"
done > "$out/second-reading"
for verifier in "$@"; do
  for read in true false; do
    for part in $parts; do
      name=$(basename "$verifier").$read.$part
      echo "$name" >&2
      personas=4
      if [ -f "$private/$part.replay" ]; then
        export AGENT_MEMORY_PERSONA_SET=$private/$part.replay
        personas=$(python3 -c 'import json, sys; print(len(json.load(open(sys.argv[1]))))' "$private/$part.replay")
      fi
      # Exit code 1 only means that some check failed; a run without a report stops below.
      AGENT_MEMORY_VERIFIER_DIR=$verifier AGENT_MEMORY_VERIFY_ON_READ=$read "$private/bench-$part" persona \
        --backend sqlite --server --vectors on --split audit --personas $personas --out "$private/$name.json" > "$private/$name.log" 2>&1 || true
      [ -s "$private/$name.json" ] || { cat "$private/$name.log" >&2; exit 1; }
      python3 "$tools/strip.py" "$private/$name.json" > "$out/$name.json"
    done
  done
done
python3 -I "$tools/table.py" "$out"
