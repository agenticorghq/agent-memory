#!/usr/bin/env bash
# Encryption at rest (informational): libSQL + SQLite3MultipleCiphers 1.9.0, same binary, plain vs
# AES-256-CBC (the only cipher this build compiles in), interleaved plain, aes, aes, plain.
set -uo pipefail
cd "$(dirname "$0")"
export SPIKE_MAX_WAIT_S=${SPIKE_MAX_WAIT_S:-5}
B=./target/libsql-mc/release/bench
step() { echo "== $(date -u +%H:%M:%S) load $(cut -d' ' -f1-3 /proc/loadavg): $*"; "$@"; echo "== exit $?"; }
step sh -c "$B --n 100000 --dir data/enc_plain --rebuild --phases load,query,write,open --tag enc_plain_r1 > out/run_enc_plain_r1.txt 2>&1"
step sh -c "SPIKE_CIPHER=aes256cbc SPIKE_KEY=spike-passphrase $B --n 100000 --dir data/enc_aes --rebuild --phases load,query,write,open --tag enc_aes256cbc_r1 > out/run_enc_aes_r1.txt 2>&1"
step sh -c "SPIKE_CIPHER=aes256cbc SPIKE_KEY=spike-passphrase $B --n 100000 --dir data/enc_aes --phases query,write,open --tag enc_aes256cbc_r2 > out/run_enc_aes_r2.txt 2>&1"
step sh -c "$B --n 100000 --dir data/enc_plain --phases query,write,open --tag enc_plain_r2 > out/run_enc_plain_r2.txt 2>&1"
echo "== plaintext check"; for d in data/enc_plain data/enc_aes; do printf "%s: " $d; grep -c -a "agentic-org:office" $d/libsql_100000.db; done
sqlite3 data/enc_aes/libsql_100000.db "SELECT count(*) FROM memories" 2>&1 | head -2
rm -rf data/enc_plain data/enc_aes
echo "== done $(date -u +%H:%M:%S)"
