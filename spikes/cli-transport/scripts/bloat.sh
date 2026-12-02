#!/usr/bin/env bash
# Size contributors: `cargo bloat --crates` (.text by crate) on the unstripped `bloat` profile
# (rel-z without strip), and ELF section sizes of the stripped rel-z binaries.
set -euo pipefail
cd "$(dirname "$0")/.."
R=target/spike/results; mkdir -p "$R"; : > "$R/bloat.txt"
run() { echo "== $*" | tee -a "$R/bloat.txt"; cargo bloat -q --profile bloat "$@" --crates -n 14 2>/dev/null | tee -a "$R/bloat.txt"; }
run -p amc --bin am-uds
run -p amc --no-default-features --features clap --bin am-uds-clap
run -p amc --features rustls --bin am-tls
run -p amc --features rustls-awslc --bin am-tls-awslc
run -p amc --features openssl --bin am-ossl
run -p amc-grpc --features client --bin am-grpc
echo "== section sizes (stripped rel-z)" | tee -a "$R/bloat.txt"
for b in am-uds am-uds-clap am-tls am-tls-awslc am-ossl am-ossl-static am-grpc; do
  size -A target/spike/bin/rel-z/$b | awk -v b=$b '$1 ~ /^\.(text|rodata|data\.rel\.ro|eh_frame|gcc_except_table|data|bss)$/ {printf "%s %s=%d ", b, $1, $2} END {print ""}' | tee -a "$R/bloat.txt"
done
