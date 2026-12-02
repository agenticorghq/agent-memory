#!/usr/bin/env bash
set -uo pipefail
while pgrep -f "run_after_vec.sh|run_parity_more.sh|run_1m_writes.sh|run_1m_more.sh" > /dev/null; do sleep 10; done
cd "$(dirname "$0")"
export SPIKE_MAX_WAIT_S=${SPIKE_MAX_WAIT_S:-5} SPIKE_MMAP=0  # SQLite3MultipleCiphers fails writes with mmap on (see RESULTS.md §7)
B=./target/libsql-mc/release/bench
step() { echo "== $(date -u +%H:%M:%S) load $(cut -d' ' -f1-3 /proc/loadavg): $*"; "$@"; echo "== exit $?"; }
step sh -c "SPIKE_CIPHER=aes256cbc SPIKE_KEY=spike-passphrase $B --n 100000 --dir data/enc_aes --rebuild --phases load,query,write,open --tag enc_aes256cbc_r1 > out/run_enc_aes_r1.txt 2>&1"
step sh -c "$B --n 100000 --dir data/enc_plain --rebuild --phases load,query,write,open --tag enc_plain_r3 > out/run_enc_plain_r3.txt 2>&1"
step sh -c "SPIKE_CIPHER=aes256cbc SPIKE_KEY=spike-passphrase $B --n 100000 --dir data/enc_aes --phases query,write,open --tag enc_aes256cbc_r2 > out/run_enc_aes_r2.txt 2>&1"
step sh -c "$B --n 100000 --dir data/enc_plain --phases query,write,open --tag enc_plain_r4 > out/run_enc_plain_r4.txt 2>&1"
echo "== plaintext check (count of lines containing a known column value)"; for d in data/enc_plain data/enc_aes; do printf "%s: " $d; grep -c -a "agentic-org:office" $d/libsql_100000.db; done
sqlite3 data/enc_aes/libsql_100000.db "SELECT count(*) FROM memories" 2>&1 | head -2
ls -l data/enc_plain/libsql_100000.db data/enc_aes/libsql_100000.db
rm -rf data/enc_plain data/enc_aes
echo "== done $(date -u +%H:%M:%S)"
