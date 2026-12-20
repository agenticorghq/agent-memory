#!/usr/bin/env bash
# Packages local v2.1 neural models into deterministic uncompressed .tar archives
# ready for `agent-memoryd model install --name <model> --from <archive.tar>` or
# uploading to GitHub Releases / Hugging Face.
set -euo pipefail

MODELS_SRC="${1:-$HOME/.cache/agent-memory/models}"
OUT_DIR="${2:-dist/models}"
mkdir -p "$OUT_DIR"

package_model() {
  local name="$1"
  shift
  local dir="$MODELS_SRC/$name"
  if [ ! -d "$dir" ]; then
    echo "skip: $dir not found" >&2
    return 0
  fi
  for f in "$@"; do
    if [ ! -f "$dir/$f" ]; then
      echo "error: missing $dir/$f" >&2
      return 1
    fi
  done
  local archive="$OUT_DIR/$name.tar"
  # Uncompressed POSIX tar (directly readable by agent-memory-embed ModelCache::install_from)
  tar -cf "$archive" -C "$dir" "$@"
  echo "packaged $archive ($(wc -c < "$archive" | tr -d ' ') bytes)"
}

package_model verifier-v3 config.json model.safetensors tokenizer.json
package_model verifier-tiny-v3 config.json model.safetensors tokenizer.json
package_model curator-0.5b-v2-q8 model.gguf tokenizer.json

(cd "$OUT_DIR" && shasum -a 256 *.tar > SHA256SUMS 2>/dev/null || true)
echo "Done. Install into a running daemon with:"
echo "  agent-memoryd model install --name verifier-v3 --from $OUT_DIR/verifier-v3.tar"
echo "  agent-memoryd model install --name curator-0.5b-v2-q8 --from $OUT_DIR/curator-0.5b-v2-q8.tar"
