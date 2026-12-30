#!/usr/bin/env bash
# Packages local neural models into deterministic uncompressed POSIX .tar archives
# ready for `agent-memoryd model install --name <model> --from <archive.tar>` or
# uploading to GitHub Releases / Hugging Face / internal mirrors.
#
# Every model archive includes LICENSE (Apache-2.0) and its model-specific NOTICE,
# and the script verifies both are present in each archive before succeeding.
# Run with `--verify <archive.tar> ...` to check existing archives only.
set -euo pipefail

# Strip macOS AppleDouble (._*) extended attributes so archives are clean on Linux.
export COPYFILE_DISABLE=1
export LC_ALL=C

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$HERE/.." && pwd)"
LICENSE_FILE="$REPO_ROOT/LICENSE"

verify_archive_notices() {
  local archive="$1"
  if [ ! -f "$archive" ]; then
    echo "error: archive not found: $archive" >&2
    return 1
  fi
  local listing
  listing="$(tar -tf "$archive")"
  local missing=0
  for req in LICENSE NOTICE; do
    if ! printf '%s\n' "$listing" | grep -Eq "^(\./)?${req}$"; then
      echo "error: $archive is missing required $req" >&2
      missing=1
    fi
  done
  return "$missing"
}

if [ "${1:-}" = "--verify" ]; then
  shift
  if [ "$#" -eq 0 ]; then
    echo "usage: $0 --verify <archive.tar>..." >&2
    exit 2
  fi
  rc=0
  for archive in "$@"; do
    verify_archive_notices "$archive" || rc=1
  done
  exit "$rc"
fi

if [ ! -f "$LICENSE_FILE" ]; then
  echo "error: missing repository LICENSE at $LICENSE_FILE" >&2
  exit 1
fi

notice_dir_for() {
  case "$1" in
    granite-embedding-97m-multilingual-r2) printf '%s\n' "$REPO_ROOT/crates/agent-memory-embed/model" ;;
    verifier-*) printf '%s\n' "$HERE/train-verifier" ;;
    curator-*) printf '%s\n' "$HERE/train-curator" ;;
    *)
      echo "error: no NOTICE source configured for model $1" >&2
      return 1
      ;;
  esac
}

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
  local notice_dir
  notice_dir="$(notice_dir_for "$out_name")"
  if [ ! -f "$notice_dir/NOTICE" ]; then
    echo "error: missing NOTICE for $out_name at $notice_dir/NOTICE" >&2
    return 1
  fi
  # Every model archive ships Apache-2.0 LICENSE and its model-specific NOTICE.
  set -- "$@" -C "$REPO_ROOT" LICENSE -C "$notice_dir" NOTICE
  local archive="$OUT_DIR/$out_name.tar"
  # Uncompressed POSIX ustar archive (directly readable by agent-memory-embed ModelCache::install_from).
  # Fixed numeric owner/group when GNU tar is available; clean ustar on BSD tar.
  if tar --version 2>/dev/null | grep -qi "gnu tar"; then
    tar --format=ustar --sort=name --mtime='UTC 2020-01-01' --owner=0 --group=0 --numeric-owner -cf "$archive" -C "$dir" "$@"
  else
    tar --format ustar --uid 0 --gid 0 --uname "" --gname "" -cf "$archive" -C "$dir" "$@"
  fi
  verify_archive_notices "$archive"
  echo "packaged $archive ($(wc -c < "$archive" | tr -d ' ') bytes)"
}

package_model granite-embedding-97m-multilingual-r2 granite-r2 config.json model.safetensors tokenizer.json
package_model verifier-v5-multilingual verifier-v5-multilingual config.json model.safetensors tokenizer.json
package_model verifier-v5 verifier-v5 config.json model.safetensors tokenizer.json
package_model verifier-deep-v1 verifier-deep-v1 config.json model.safetensors
package_model verifier-deep-v3 verifier-deep-v3 config.json model.safetensors
package_model curator-0.5b-v2-q8 curator-0.5b-v2-q8 model.gguf tokenizer.json
package_model curator-0.5b-v3-q8 curator-0.5b-v3-q8 model.gguf tokenizer.json

(
  cd "$OUT_DIR"
  if ls *.tar >/dev/null 2>&1; then
    for archive in *.tar; do
      verify_archive_notices "$archive"
    done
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
  fi
)

echo "Done. Checksums in $OUT_DIR/:"
ls -lh "$OUT_DIR"
echo "Install into a daemon with:"
echo "  agent-memoryd model install --name granite-embedding-97m-multilingual-r2 --from $OUT_DIR/granite-embedding-97m-multilingual-r2.tar"
echo "  agent-memoryd model install --name verifier-v5-multilingual --from $OUT_DIR/verifier-v5-multilingual.tar"
echo "  agent-memoryd model install --name verifier-v5 --from $OUT_DIR/verifier-v5.tar"
echo "  agent-memoryd model install --name curator-0.5b-v3-q8 --from $OUT_DIR/curator-0.5b-v3-q8.tar"
