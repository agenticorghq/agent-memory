#!/usr/bin/env bash
# Postgres 16 cluster for S-PG in data/pg (Unix socket only, port 5499).
#   scripts/pg.sh init|start|stop|restart|set <guc> <value>
set -euo pipefail
cd "$(dirname "$0")/.."
PGD=$PWD/data/pg
BIN=/usr/lib/postgresql/16/bin
case "${1:-}" in
init)
  mkdir -p "$PGD" && chown postgres:postgres "$PGD"
  su postgres -c "$BIN/initdb -D $PGD/data -U postgres --no-locale -E UTF8" > "$PGD/initdb.log"
  cat >> "$PGD/data/postgresql.conf" <<CFG
port = 5499
listen_addresses = ''
unix_socket_directories = '$PGD'
max_connections = 40
shared_buffers = 512MB
work_mem = 16MB
maintenance_work_mem = 256MB
max_wal_size = 8GB
checkpoint_timeout = 30min
fsync = on
synchronous_commit = on
max_locks_per_transaction = 64
log_min_messages = warning
CFG
  ;;
start) su postgres -c "$BIN/pg_ctl -D $PGD/data -l $PGD/pg.log -w start" ;;
stop) su postgres -c "$BIN/pg_ctl -D $PGD/data -m fast -w stop" ;;
restart) su postgres -c "$BIN/pg_ctl -D $PGD/data -l $PGD/pg.log -m fast -w restart" ;;
set) echo "$2 = $3" >> "$PGD/data/postgresql.conf" ;;
*) echo "usage: $0 init|start|stop|restart|set"; exit 1 ;;
esac
