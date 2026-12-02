#!/usr/bin/env bash
# Build every light-CLI variant in three profiles, one variant per cargo invocation so that each
# binary links only its own features. Copies binaries to target/spike/bin/<profile>/ and writes
# target/spike/sizes.tsv (variant, profile, bytes, crates in the closure incl. proc-macros,
# crates linked into the binary, dynamic libraries).
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=target/spike
mkdir -p "$OUT/bin"

# variant | package | cargo feature args | binary | extra env (variants whose build depends on an
# environment variable get their own CARGO_TARGET_DIR, so builds do not flip-flop)
VARIANTS=(
  "am-uds|amc||am-uds|"
  "am-uds-clap|amc|--no-default-features --features clap|am-uds-clap|"
  "am-tcp|amc||am-tcp|"
  "am-tls|amc|--features rustls|am-tls|"
  "am-tls-awslc|amc|--features rustls-awslc|am-tls-awslc|"
  "am-tls-awslc-nojitter|amc|--features rustls-awslc|am-tls-awslc|AWS_LC_SYS_NO_JITTER_ENTROPY=1 CARGO_TARGET_DIR=target/awslc-nojitter"
  "am-ossl|amc|--features openssl|am-ossl|"
  "am-ossl-static|amc|--features openssl|am-ossl|OPENSSL_STATIC=1 OPENSSL_LIB_DIR=/usr/lib/x86_64-linux-gnu OPENSSL_INCLUDE_DIR=/usr/include CARGO_TARGET_DIR=target/ossl-static"
  "am-grpc|amc-grpc|--features client|am-grpc|"
)
PROFILES=(${PROFILES:-rel-z rel-s release})

printf "variant\tprofile\tbytes\tcrates\tlinked_crates\tdynamic_libs\n" > "$OUT/sizes.tsv"
for v in "${VARIANTS[@]}"; do
  IFS='|' read -r name pkg feats bin envs <<<"$v"
  # Crates in the shipped closure: normal dependencies only, host target, unique packages.
  crates=$(cargo tree -q -p "$pkg" $feats -e normal --prefix none | sed 's/ (\*)//; s/ (proc-macro)//' | sort -u | wc -l)
  linked=$(cargo tree -q -p "$pkg" $feats -e normal,no-proc-macro --prefix none | sed 's/ (\*)//' | sort -u | wc -l)
  for p in "${PROFILES[@]}"; do
    env $envs cargo build -q --profile "$p" -p "$pkg" $feats --bin "$bin"
    tdir=$(env $envs bash -c 'echo ${CARGO_TARGET_DIR:-target}')
    mkdir -p "$OUT/bin/$p"
    cp "$tdir/$p/$bin" "$OUT/bin/$p/$name.new" && mv "$OUT/bin/$p/$name.new" "$OUT/bin/$p/$name"
    bytes=$(stat -c %s "$OUT/bin/$p/$name")
    libs=$(ldd "$OUT/bin/$p/$name" | awk '{print $1}' | grep -v -e linux-vdso -e ld-linux | sed 's/\.so.*//' | paste -sd, -)
    printf "%s\t%s\t%s\t%s\t%s\t%s\n" "$name" "$p" "$bytes" "$crates" "$linked" "$libs" | tee -a "$OUT/sizes.tsv"
  done
done

# Server and harness: speed profile.
cargo build -q --release -p stubd -p bench
for b in am-stubd am-bench; do cp "target/release/$b" "$OUT/bin/$b.new" && mv "$OUT/bin/$b.new" "$OUT/bin/$b"; done
echo "built: $OUT/bin"
