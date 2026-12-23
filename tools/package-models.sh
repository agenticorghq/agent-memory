#!/usr/bin/env bash
# Packages local v2.1 neural models into deterministic uncompressed POSIX .tar archives
# ready for `agent-memoryd model install --name <model> --from <archive.tar>` or
# uploading to GitHub Releases / Hugging Face / internal mirrors.
set -euo pipefail

# Strip macOS AppleDouble (._*) extended attributes so archives are clean on Linux.
export COPYFILE_DISABLE=1
export LC_ALL=C

MODELS_SRC="${1:-$HOME/.cache/agent-memory/models}"
OUT_DIR="${2:-dist/models}"
mkdir -p "$OUT_DIR"

package_model() {
  local out_name="$1"
  local src_sub="$2"
  shift 2
  local dir="$MODELS_SRC/$src_sub"
  if [ ! -d "$dir" ] && [ -d "$MODELS_SRC/$out_name" ]; then
    dir="$MODELS_SRC/$out_name"
  fi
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
  local archive="$OUT_DIR/$out_name.tar"
  # Uncompressed POSIX ustar archive (directly readable by agent-memory-embed ModelCache::install_from).
  # Fixed numeric owner/group when GNU tar is available; clean ustar on BSD tar.
  if tar --version 2>/dev/null | grep -qi "gnu tar"; then
    tar --format=ustar --sort=name --mtime='UTC 2020-01-01' --owner=0 --group=0 --numeric-owner -cf "$archive" -C "$dir" "$@"
  else
    tar --format ustar --uid 0 --gid 0 --uname "" --gname "" -cf "$archive" -C "$dir" "$@"
  fi
  echo "packaged $archive ($(wc -c < "$archive" | tr -d ' ') bytes)"
}

package_model granite-embedding-97m-multilingual-r2 granite-r2 config.json model.safetensors tokenizer.json
package_model verifier-v4.3-multilingual verifier-v4.3-multilingual config.json model.safetensors tokenizer.json
package_model verifier-v4.4 verifier-v4.4 config.json model.safetensors tokenizer.json
package_model verifier-v4.3 verifier-v4.3 config.json model.safetensors tokenizer.json
package_model verifier-v4.2-multilingual verifier-v4.2-multilingual config.json model.safetensors tokenizer.json
package_model verifier-v4.2 verifier-v4.2 config.json model.safetensors tokenizer.json
package_model verifier-v4.1-multilingual verifier-v4.1-multilingual config.json model.safetensors tokenizer.json
package_model verifier-v4-multilingual verifier-v4-multilingual config.json model.safetensors tokenizer.json
package_model verifier-v4 verifier-v4 config.json model.safetensors tokenizer.json
package_model verifier-v3 verifier-v3 config.json model.safetensors tokenizer.json
package_model verifier-tiny-v3 verifier-tiny-v3 config.json model.safetensors tokenizer.json
package_model curator-0.5b-v2-q8 curator-0.5b-v2-q8 model.gguf tokenizer.json
package_model curator-0.5b-v3-q8 curator-0.5b-v3-q8 model.gguf tokenizer.json

(
  cd "$OUT_DIR"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum *.tar > SHA256SUMS
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 *.tar > SHA256SUMS
  fi
  if command -v b3sum >/dev/null 2>&1; then
    b3sum *.tar > BLAKE3SUMS
  elif python3 -c "import blake3" >/dev/null 2>&1; then
    python3 -c '
import glob, blake3
with open("BLAKE3SUMS", "w") as out:
    for p in sorted(glob.glob("*.tar")):
        h = blake3.blake3()
        with open(p, "rb") as f:
            for chunk in iter(lambda: f.read(1 << 20), b""):
                h.update(chunk)
        out.write(f"{h.hexdigest()}  {p}\n")
'
  fi
)

echo "Done. Checksums in $OUT_DIR/:"
ls -lh "$OUT_DIR"
echo "Install into a daemon with:"
echo "  agent-memoryd model install --name granite-embedding-97m-multilingual-r2 --from $OUT_DIR/granite-embedding-97m-multilingual-r2.tar"
echo "  agent-memoryd model install --name verifier-v4.3-multilingual --from $OUT_DIR/verifier-v4.3-multilingual.tar"
echo "  agent-memoryd model install --name verifier-v4 --from $OUT_DIR/verifier-v4.tar"
echo "  agent-memoryd model install --name verifier-v3 --from $OUT_DIR/verifier-v3.tar"
echo "  agent-memoryd model install --name curator-0.5b-v3-q8 --from $OUT_DIR/curator-0.5b-v3-q8.tar"
