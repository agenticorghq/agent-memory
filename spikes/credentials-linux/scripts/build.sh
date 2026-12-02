#!/usr/bin/env bash
# Build the light CLI baseline, the light CLI + each keystore, and the standalone helpers (rel-z,
# one binary per cargo invocation so that each links only its own features). Writes
# target/spike/sizes.tsv: variant, bytes, crates in the closure (incl. proc-macros), crates that can
# be linked, linked crates not in the baseline, dynamic libraries.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=target/spike
mkdir -p "$OUT/bin"
P=${PROFILE:-rel-z}

# variant | features | binary
VARIANTS=(
  "lc-base|cli|lc-base"
  "lc-file|cli,file|lc-file"
  "lc-keyring|cli,keyring|lc-keyring"
  "lc-keyring-crate|cli,keyring-crate|lc-keyring-crate"
  "lc-ss-raw|cli,ss-raw|lc-ss-raw"
  "lc-ss-dbus|cli,ss-dbus|lc-ss-dbus"
  "lc-ss-dbus-dh|cli,ss-dbus-dh|lc-ss-dbus"
  "lc-ss-zbus|cli,ss-zbus|lc-ss-zbus"
  "lc-tpm|cli,tpm|lc-tpm"
  "ks-file|file|ks-file"
  "ks-ss-dbus|ss-dbus|ks-ss-dbus"
  "ks-ss-zbus|ss-zbus|ks-ss-zbus"
  "ks-tpm|tpm|ks-tpm"
)
ONLY=${ONLY:-}

tree() { cargo tree -q -p lc --no-default-features --features "$1" -e normal "${@:2}" --prefix none | sed 's/ (\*)//; s/ (proc-macro)//; s/ (\/.*)//' | sort -u; }
tree cli -e normal,no-proc-macro > "$OUT/base.crates"

[ -f "$OUT/sizes.tsv" ] || printf "variant\tbytes\tcrates\tlinked_crates\tnew_linked_vs_base\tdynamic_libs\n" > "$OUT/sizes.tsv"
for v in "${VARIANTS[@]}"; do
  IFS='|' read -r name feats bin <<<"$v"
  [ -n "$ONLY" ] && [[ ",$ONLY," != *",$name,"* ]] && continue
  crates=$(tree "$feats" | wc -l)
  tree "$feats" -e normal,no-proc-macro > "$OUT/$name.crates"
  linked=$(wc -l < "$OUT/$name.crates")
  new=$(comm -13 "$OUT/base.crates" "$OUT/$name.crates" | wc -l)
  # Separate target dirs for the -dh variants so that feature flips do not rebuild everything.
  tdir=target; [[ $name == *-dh ]] && tdir=target/dh
  CARGO_TARGET_DIR=$tdir cargo build -q --profile "$P" -p lc --no-default-features --features "$feats" --bin "$bin"
  cp "$tdir/$P/$bin" "$OUT/bin/$name.new" && mv "$OUT/bin/$name.new" "$OUT/bin/$name"
  bytes=$(stat -c %s "$OUT/bin/$name")
  libs=$(ldd "$OUT/bin/$name" | awk '{print $1}' | grep -v -e linux-vdso -e ld-linux | sed 's/\.so.*//' | paste -sd, -)
  printf "%s\t%s\t%s\t%s\t%s\t%s\n" "$name" "$bytes" "$crates" "$linked" "$new" "$libs" | tee -a "$OUT/sizes.tsv"
done
cargo build -q --release -p bench
cp target/release/credbench "$OUT/bin/credbench"
echo "built: $OUT/bin"
