#!/usr/bin/env bash
# Build, mount and unmount LazyFS for the power-loss suite (evaluation §5; ported from spike S-7's
# scripts/lazyfs.sh). Everything lives under $LAZYFS_DIR (default /home/user/bench-data/lazyfs),
# never in the repository.
#   lazyfs.sh build   # clone and build LazyFS at the pinned commit, or use $LAZYFS_BIN
#   lazyfs.sh start   # mount $LAZYFS_DIR/mnt over $LAZYFS_DIR/root
#   lazyfs.sh stop
#   lazyfs.sh status  # exit 0 when mounted
set -euo pipefail
D=${LAZYFS_DIR:-/home/user/bench-data/lazyfs}
B=$D/build/lazyfs
BIN=${LAZYFS_BIN:-$B/lazyfs/build/lazyfs}
PIN=3edad01aa936b81fed9bd64e47e725fc5ef6c977
case "${1:-}" in
build)
  mkdir -p "$D/build"
  [ -d "$B" ] || git clone https://github.com/dsrhaslab/lazyfs.git "$B"
  git -C "$B" checkout -q "$PIN"
  # libpcache fetches spdlog as a GitHub archive (blocked by some proxies): clone the tag with git.
  mkdir -p "$B/libs/libpcache/build/_deps"
  [ -d "$B/libs/libpcache/build/_deps/spdlog-src" ] ||
    git clone -q --depth 1 --branch v1.10.0 https://github.com/gabime/spdlog.git "$B/libs/libpcache/build/_deps/spdlog-src"
  (cd "$B/libs/libpcache/build" && cmake -DFETCHCONTENT_SOURCE_DIR_SPDLOG="$PWD/_deps/spdlog-src" .. && cmake --build . -j4)
  (cd "$B/lazyfs" && ./build.sh)
  ;;
start)
  [ -x "$BIN" ] || { echo "no LazyFS binary at $BIN (lazyfs.sh build, or set LAZYFS_BIN)"; exit 2; }
  grep -q '^user_allow_other' /etc/fuse.conf 2>/dev/null || echo user_allow_other >>/etc/fuse.conf
  mkdir -p "$D/mnt" "$D/root"
  rm -f "$D/faults.fifo" "$D/done.fifo"
  cat >"$D/lazyfs.toml" <<CFG
[faults]
fifo_path="$D/faults.fifo"
fifo_path_completed="$D/done.fifo"
[cache]
apply_eviction=false
[cache.simple]
custom_size="1gb"
blocks_per_page=1
[filesystem]
log_all_operations=false
logfile="$D/lazyfs.log"
CFG
  nohup "$BIN" "$D/mnt" --config-path "$D/lazyfs.toml" -o allow_other -o modules=subdir -o subdir="$D/root" -f >"$D/stdout.log" 2>&1 &
  for _ in $(seq 50); do mount | grep -q "$D/mnt" && [ -p "$D/faults.fifo" ] && break; sleep 0.1; done
  mount | grep "$D/mnt"
  ;;
stop)
  fusermount3 -u "$D/mnt" 2>/dev/null || umount -l "$D/mnt" || true
  pkill -f "$BIN" || true
  ;;
status)
  mount | grep -q "$D/mnt"
  ;;
*)
  echo "usage: $0 build|start|stop|status"
  exit 1
  ;;
esac
