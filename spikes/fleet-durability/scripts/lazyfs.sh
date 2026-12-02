#!/usr/bin/env bash
# Build, mount and unmount LazyFS for the power-loss tests (Part 1).
#   scripts/lazyfs.sh build   # clone + build LazyFS into data/build/lazyfs (spdlog fetched with git)
#   scripts/lazyfs.sh start   # mount data/lazyfs/mnt over data/lazyfs/root
#   scripts/lazyfs.sh stop
set -euo pipefail
cd "$(dirname "$0")/.."
B=$PWD/data/build/lazyfs
D=$PWD/data/lazyfs
case "${1:-}" in
build)
  mkdir -p data/build
  [ -d "$B" ] || git clone https://github.com/dsrhaslab/lazyfs.git "$B"
  git -C "$B" checkout -q 3edad01aa936b81fed9bd64e47e725fc5ef6c977
  # libpcache fetches spdlog as a GitHub archive (blocked by the sandbox proxy: HTTP 403);
  # cloning the same tag with git and pointing FetchContent at it works.
  mkdir -p "$B/libs/libpcache/build/_deps"
  [ -d "$B/libs/libpcache/build/_deps/spdlog-src" ] || \
    git clone -q --depth 1 --branch v1.10.0 https://github.com/gabime/spdlog.git "$B/libs/libpcache/build/_deps/spdlog-src"
  (cd "$B/libs/libpcache/build" && cmake -DFETCHCONTENT_SOURCE_DIR_SPDLOG="$PWD/_deps/spdlog-src" .. && cmake --build . -j4)
  (cd "$B/lazyfs" && ./build.sh)
  ;;
start)
  grep -q '^user_allow_other' /etc/fuse.conf 2>/dev/null || echo user_allow_other >> /etc/fuse.conf
  mkdir -p "$D/mnt" "$D/root"
  rm -f "$D/faults.fifo" "$D/done.fifo"
  cat > "$D/lazyfs.toml" <<CFG
[faults]
fifo_path="$D/faults.fifo"
fifo_path_completed="$D/done.fifo"
[cache]
apply_eviction=false
[cache.simple]
custom_size="3gb"
blocks_per_page=1
[filesystem]
log_all_operations=false
logfile="$D/lazyfs.log"
CFG
  nohup "$B/lazyfs/build/lazyfs" "$D/mnt" --config-path "$D/lazyfs.toml" -o allow_other \
    -o modules=subdir -o subdir="$D/root" -f > "$D/stdout.log" 2>&1 &
  for _ in $(seq 50); do mount | grep -q "$D/mnt" && [ -p "$D/faults.fifo" ] && break; sleep 0.1; done
  mount | grep "$D/mnt"
  ;;
stop)
  fusermount3 -u "$D/mnt" 2>/dev/null || umount -l "$D/mnt" || true
  pkill -f "$B/lazyfs/build/lazyfs" || true
  ;;
*) echo "usage: $0 build|start|stop"; exit 1;;
esac
