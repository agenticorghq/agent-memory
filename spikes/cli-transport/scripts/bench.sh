#!/usr/bin/env bash
# Run every measurement of spike S-1 against a warm local stub server. Run scripts/build.sh
# first. Results: target/spike/results/{env.txt,lat.tsv,raw.tsv,inproc.tsv,load.tsv,hf.tsv,hf-*.json,mix.tsv,rss.tsv}.
# Every timing run first waits until the 1-minute load average is < 1.5 (am-bench, and `quiet`
# below for hyperfine); am-bench also redoes a batch during which other work used > 5 % of the
# CPUs. The `lat` steps are resumable (labels already in lat.tsv are skipped). RUNS (default 500),
# WARM (30), REMOTE_RUNS (300), LOAD_CALLS (4000) and STEPS (core inproc remote hf load extras mix rss)
# can be overridden.
set -euo pipefail
cd "$(dirname "$0")/.."
S=target/spike; B=$S/bin; C=$S/certs; R=$S/results
RUNS=${RUNS:-500}; WARM=${WARM:-30}; REMOTE_RUNS=${REMOTE_RUNS:-300}; LOAD_CALLS=${LOAD_CALLS:-4000}
STEPS=${STEPS:-"core inproc remote hf load extras mix rss"}
mkdir -p "$R"
TEXT="the deploy pipeline runs on tags"

{ grep -m1 "model name" /proc/cpuinfo; echo "cores: $(nproc)"; uname -sr; rustc -V; openssl version
  hyperfine --version; echo "loadavg at start: $(cat /proc/loadavg)"; } > "$R/env.txt"

[ -f "$C/cert.pem" ] || "$B/am-stubd" gencert "$C"
pkill -f "am-stubd serve" || true; pkill -f "am-bench relay" || true; sleep 0.3
"$B/am-stubd" serve --uds "$S/am.sock" --tcp 127.0.0.1:7400 --tls 127.0.0.1:7443 --grpc 127.0.0.1:7444 \
  --certs "$C" --tickets 4 2>"$R/stubd.log" & SRV=$!
# 5 ms each way = 10 ms RTT, for the remote-server runs.
"$B/am-bench" relay --one-way-ms 5 --map 127.0.0.1:8400=127.0.0.1:7400 --map 127.0.0.1:8443=127.0.0.1:7443 \
  --map 127.0.0.1:8444=127.0.0.1:7444 2>"$R/relay.log" & RELAY=$!
trap 'kill $SRV $RELAY 2>/dev/null' EXIT
sleep 1

export AGENT_MEMORY_SOCKET=$S/am.sock AGENT_MEMORY_TLS_CACHE=$S/tls-session.der AGENT_MEMORY_AGENT=local:spike
TLSCONF=$C/agent-memory.json; TCPCONF=$C/agent-memory.tcp.json; GRPCCONF=$C/agent-memory.grpc.json
SRVARGS=(--stats-sock "$S/am.sock" --server-pid "$SRV")

# Resumable: a label already in lat.tsv is skipped.
lat() {
  local a=("$@") label="" i
  for ((i = 0; i < ${#a[@]}; i++)); do [[ ${a[i]} == --label ]] && label=${a[i+1]}; done
  cut -f1 "$R/lat.tsv" 2>/dev/null | grep -qxF -- "$label" && return
  "$B/am-bench" lat --runs "$RUNS" --warmup "$WARM" --out "$R/raw.tsv" "${SRVARGS[@]}" "$@" | tee -a "$R/lat.tsv"
}
quiet() { while awk '{exit !($1 >= 1.5)}' /proc/loadavg; do echo "load $(cut -d' ' -f1 /proc/loadavg), waiting" >&2; sleep 10; done; }

if [[ $STEPS == *core* ]]; then
  # rel-z, the variants the decision rests on.
  for v in am-uds am-tls am-grpc am-ossl; do lat --label "rel-z $v exec-floor" -- "$B/rel-z/$v" --version; done
  for op in recall remember; do
    lat --label "rel-z uds $op" -- "$B/rel-z/am-uds" $op "$TEXT"
    AGENT_MEMORY_CONFIG=$TLSCONF lat --label "rel-z tls-rustls $op" -- "$B/rel-z/am-tls" $op "$TEXT"
    AGENT_MEMORY_CONFIG=$GRPCCONF lat --label "rel-z grpc $op" -- "$B/rel-z/am-grpc" $op "$TEXT"
    AGENT_MEMORY_CONFIG=$TCPCONF lat --label "rel-z tcp $op" -- "$B/rel-z/am-tcp" $op "$TEXT"
    for m in off on 0rtt; do
      AGENT_MEMORY_CONFIG=$TLSCONF AGENT_MEMORY_TLS_RESUME=$m lat --label "rel-z tls-ossl-$m $op" -- "$B/rel-z/am-ossl" $op "$TEXT"
    done
  done
fi

if [[ $STEPS == *inproc* ]]; then
  "$B/am-bench" tls-inproc --config "$TLSCONF" --runs "$RUNS" | tee -a "$R/inproc.tsv"
fi

if [[ $STEPS == *remote* ]]; then
  # Through the relay: 10 ms RTT on TLS and data; TCP connect itself is local (add 1 RTT).
  rlat() { RUNS=$REMOTE_RUNS WARM=10 lat "$@"; }
  AGENT_MEMORY_CONFIG=$TCPCONF AGENT_MEMORY_SERVER=tcp://127.0.0.1:8400 rlat --label "rtt10 tcp recall" -- "$B/rel-z/am-tcp" recall "$TEXT"
  AGENT_MEMORY_CONFIG=$GRPCCONF AGENT_MEMORY_SERVER=grpcs://127.0.0.1:8444 rlat --label "rtt10 grpc recall" -- "$B/rel-z/am-grpc" recall "$TEXT"
  for op in recall remember; do
    AGENT_MEMORY_CONFIG=$TLSCONF AGENT_MEMORY_SERVER=tls://127.0.0.1:8443 rlat --label "rtt10 tls-rustls $op" -- "$B/rel-z/am-tls" $op "$TEXT"
    for m in on 0rtt; do
      AGENT_MEMORY_CONFIG=$TLSCONF AGENT_MEMORY_SERVER=tls://127.0.0.1:8443 AGENT_MEMORY_TLS_RESUME=$m \
        rlat --label "rtt10 tls-ossl-$m $op" -- "$B/rel-z/am-ossl" $op "$TEXT"
    done
  done
fi

if [[ $STEPS == *hf* ]]; then
  # Cross-check with hyperfine (no trace, no stderr pipe): rel-z recall.
  hf() { quiet; echo "load $(cut -d' ' -f1 /proc/loadavg)" > "$R/hf-$1.load"
         hyperfine -N --style basic --warmup "$WARM" --runs "$RUNS" --export-json "$R/hf-$1.json" -n "$1" "$2" > /dev/null; }
  hf uds "$B/rel-z/am-uds recall '$TEXT'"
  AGENT_MEMORY_CONFIG=$TCPCONF hf tcp "$B/rel-z/am-tcp recall '$TEXT'"
  AGENT_MEMORY_CONFIG=$TLSCONF hf tls-rustls "$B/rel-z/am-tls recall '$TEXT'"
  AGENT_MEMORY_CONFIG=$TLSCONF AGENT_MEMORY_TLS_RESUME=0rtt hf tls-ossl-0rtt "$B/rel-z/am-ossl recall '$TEXT'"
  AGENT_MEMORY_CONFIG=$GRPCCONF hf grpc "$B/rel-z/am-grpc recall '$TEXT'"
  hf uds-version "$B/rel-z/am-uds --version"
  python3 scripts/hf.py "$R"/hf-*.json | tee "$R/hf.tsv"
fi

if [[ $STEPS == *load* ]]; then
  # 16 parallel CLI processes, fresh process and connection per call.
  ld() { "$B/am-bench" load --procs 16 --calls "$LOAD_CALLS" --server-pid "$SRV" --stats-sock "$S/am.sock" "$@" | tee -a "$R/load.tsv"; }
  ld --label "load uds recall" -- "$B/release/am-uds" recall "$TEXT"
  AGENT_MEMORY_CONFIG=$TCPCONF ld --label "load tcp recall" -- "$B/release/am-tcp" recall "$TEXT"
  AGENT_MEMORY_CONFIG=$TLSCONF ld --label "load tls-rustls recall" -- "$B/release/am-tls" recall "$TEXT"
  for m in on 0rtt; do
    AGENT_MEMORY_CONFIG=$TLSCONF AGENT_MEMORY_TLS_RESUME=$m ld --label "load tls-ossl-$m recall" -- "$B/release/am-ossl" recall "$TEXT"
  done
  AGENT_MEMORY_CONFIG=$GRPCCONF ld --label "load grpc recall" -- "$B/release/am-grpc" recall "$TEXT"
fi
if [[ $STEPS == *extras* ]]; then
  for v in am-uds-clap am-tcp am-tls-awslc am-tls-awslc-nojitter am-ossl-static; do
    lat --label "rel-z $v exec-floor" -- "$B/rel-z/$v" --version
  done
  for op in recall remember; do lat --label "rel-z uds-clap $op" -- "$B/rel-z/am-uds-clap" $op "$TEXT"; done
  AGENT_MEMORY_CONFIG=$TLSCONF RUNS=300 lat --label "rel-z tls-rustls-awslc recall" -- "$B/rel-z/am-tls-awslc" recall "$TEXT"
  AGENT_MEMORY_CONFIG=$TLSCONF lat --label "rel-z tls-rustls-awslc-nojitter recall" -- "$B/rel-z/am-tls-awslc-nojitter" recall "$TEXT"
  AGENT_MEMORY_CONFIG=$TLSCONF AGENT_MEMORY_TLS_RESUME=0rtt lat --label "rel-z tls-ossl-static-0rtt recall" -- "$B/rel-z/am-ossl-static" recall "$TEXT"
  # Other profiles: recall of the main variants.
  for p in release rel-s; do
    for v in am-uds am-tls am-grpc; do lat --label "$p $v exec-floor" -- "$B/$p/$v" --version; done
    lat --label "$p uds recall" -- "$B/$p/am-uds" recall "$TEXT"
    AGENT_MEMORY_CONFIG=$TLSCONF lat --label "$p tls-rustls recall" -- "$B/$p/am-tls" recall "$TEXT"
    AGENT_MEMORY_CONFIG=$GRPCCONF lat --label "$p grpc recall" -- "$B/$p/am-grpc" recall "$TEXT"
    AGENT_MEMORY_CONFIG=$TLSCONF AGENT_MEMORY_TLS_RESUME=0rtt lat --label "$p tls-ossl-0rtt recall" -- "$B/$p/am-ossl" recall "$TEXT"
  done
fi

if [[ $STEPS == *mix* ]]; then
  # Headline comparison, interleaved (each round runs every variant once): rel-z.
  mixrun() { "$B/am-bench" mix --runs "$RUNS" --warmup 20 --server-pid "$SRV" "$@" | tee -a "$R/mix.tsv"; }
  E=AGENT_MEMORY_CONFIG
  grep -qs "^mix uds recall" "$R/mix.tsv" || mixrun \
    --spec "mix exec-floor||$B/rel-z/am-uds;--version" \
    --spec "mix uds recall||$B/rel-z/am-uds;recall;$TEXT" \
    --spec "mix tcp recall|$E=$TCPCONF|$B/rel-z/am-tcp;recall;$TEXT" \
    --spec "mix tls-rustls recall|$E=$TLSCONF|$B/rel-z/am-tls;recall;$TEXT" \
    --spec "mix grpc recall|$E=$GRPCCONF|$B/rel-z/am-grpc;recall;$TEXT" \
    --spec "mix tls-ossl-0rtt recall|$E=$TLSCONF;AGENT_MEMORY_TLS_RESUME=0rtt|$B/rel-z/am-ossl;recall;$TEXT"
  grep -qs "^mix uds remember" "$R/mix.tsv" || mixrun \
    --spec "mix uds remember||$B/rel-z/am-uds;remember;$TEXT" \
    --spec "mix tcp remember|$E=$TCPCONF|$B/rel-z/am-tcp;remember;$TEXT" \
    --spec "mix tls-rustls remember|$E=$TLSCONF|$B/rel-z/am-tls;remember;$TEXT" \
    --spec "mix grpc remember|$E=$GRPCCONF|$B/rel-z/am-grpc;remember;$TEXT"
  # Profiles, interleaved.
  specs=()
  for p in rel-z rel-s release; do
    specs+=(--spec "mix profile $p uds recall||$B/$p/am-uds;recall;$TEXT")
    specs+=(--spec "mix profile $p tls-rustls recall|$E=$TLSCONF|$B/$p/am-tls;recall;$TEXT")
    specs+=(--spec "mix profile $p grpc recall|$E=$GRPCCONF|$B/$p/am-grpc;recall;$TEXT")
  done
  grep -qs "^mix profile" "$R/mix.tsv" || mixrun "${specs[@]}"
fi

if [[ $STEPS == *rss* ]]; then
  # Peak RSS. am-bench's wait4 numbers include the harness's own RSS (Rust spawns with
  # CLONE_VM and the kernel counts the old address space at exec), so fork from a tiny C parent.
  gcc -O2 -o "$S/maxrss" scripts/maxrss.c
  printf "variant\top\tmaxrss_kb (5 runs)\n" > "$R/rss.tsv"
  for v in am-uds am-uds-clap am-tcp am-tls am-tls-awslc am-tls-awslc-nojitter am-ossl am-ossl-static am-grpc; do
    case $v in am-grpc) c=$GRPCCONF;; am-tcp) c=$TCPCONF;; *) c=$TLSCONF;; esac
    for op in recall remember; do
      r=$(for i in 1 2 3 4 5; do AGENT_MEMORY_CONFIG=$c AGENT_MEMORY_TLS_RESUME=0rtt "$S/maxrss" "$B/rel-z/$v" $op "$TEXT"; done | paste -sd' ')
      printf "%s\t%s\t%s\n" "$v" "$op" "$r" | tee -a "$R/rss.tsv"
    done
  done
fi

echo "results in $R"
