#!/usr/bin/env bash
# Part 4 (S-PG): Postgres 16 schema_per_agent at 100 / 1,000 / 5,000 agents (one database each:
# s100, s1000, s5000) and shared + RLS at 5,000 agents (sh5000). Outputs in out/pg_*.
#
#   DBS="s100 s1000 sh5000" scripts/run_pg.sh setup    # create and populate (fsync off: setup only)
#   DBS="..."               scripts/run_pg.sh counts   # catalog, disk, backend memory, pg_dump with default locks
#   DBS="..."               scripts/run_pg.sh timed    # dumps, hot queries, migrations, create-agent samples
#
# Timed steps wait for a 1-minute load < 1.5; past SPIKE_DEADLINE (unix seconds) they run at once
# and the recorded load flags them.
set -euo pipefail
cd "$(dirname "$0")/.."
PGD=$PWD/data/pg
PSQL="psql -h $PGD -p 5499 -U postgres -At"
S=data/bin/pgspike
DBS=${DBS:-"s100 s1000 s5000 sh5000"}
mkdir -p data/bin data/dumps
wait_quiet() { while :; do l=$(cut -d' ' -f1 /proc/loadavg); awk "BEGIN{exit !($l < 1.5)}" && { echo "$l"; return; }; [ "$(date +%s)" -gt "${SPIKE_DEADLINE:-9999999999}" ] && { echo "$l(flagged)"; return; }; echo "[load] $l, waiting before $1" >&2; sleep 10; done; }
n_of() { case $1 in s100) echo 100;; s1000) echo 1000;; s5000|sh5000) echo 5000;; esac; }

if [ ! -d "$PGD/data" ]; then
  scripts/pg.sh init
  scripts/pg.sh set max_wal_size 1GB
  scripts/pg.sh set checkpoint_timeout 5min
fi
pg_isready -h "$PGD" -p 5499 -q || scripts/pg.sh start

case "${1:-}" in
setup)
  cp target/release/pgspike $S
  $PSQL -c "ALTER SYSTEM SET fsync = off" && $PSQL -c "SELECT pg_reload_conf()"
  for d in $DBS; do
    n=$(n_of $d)
    if [ $d = sh5000 ]; then
      $S setup --db $d --layout shared
      $S create --db $d --layout shared --from 0 --to $n > data/bulk_$d.json
      $S populate --db $d --layout shared --agents 100 --memories 2000 --small 20 --total $n
    else
      $S setup --db $d
      k=$(( n >= 5000 ? 3 : 1 )); step=$(( (n + k - 1) / k ))
      for i in $(seq 0 $((k-1))); do F=$((i*step)); T=$(( (i+1)*step < n ? (i+1)*step : n )); $S create --db $d --from $F --to $T > data/bulk_${d}_$i.json 2> data/bulk_${d}_$i.err & done
      wait
      $S populate --db $d --agents 100 --memories 2000
    fi
  done
  $PSQL -c "ALTER SYSTEM SET fsync = on" && $PSQL -c "SELECT pg_reload_conf()" && $PSQL -c "CHECKPOINT"
  ;;
counts)
  for d in $DBS; do $S catalog --db $d > out/pg_catalog_$d.json; done
  for d in $DBS; do oid=$($PSQL -c "SELECT oid FROM pg_database WHERE datname = '$d'"); echo "$d $(du -s --block-size=1M $PGD/data/base/$oid | cut -f1) MiB $(ls -f $PGD/data/base/$oid | wc -l) files"; done >> out/pg_disk.txt
  case " $DBS " in *" s5000 "*)
    $S backend --db s5000 --agents 5000 --mode hot > out/pg_backend_s5000_hot.json
    $S backend --db s5000 --agents 2000 --mode all > out/pg_backend_s5000_alltables.json ;;
  esac
  case " $DBS " in *" s1000 "*)
    $S backend --db s1000 --agents 1000 --mode all > out/pg_backend_s1000_alltables.json ;;
  esac
  if ! grep -q '^max_locks_per_transaction = 5000' $PGD/data/postgresql.conf; then
    for d in $DBS; do
      if /usr/bin/time -v pg_dump -h $PGD -p 5499 -U postgres -Fc -f data/dumps/$d.default.dump $d > data/dumps/$d.default.log 2>&1; then
        echo "$d ok (max_locks_per_transaction = 64, max_connections = 40)"
      else
        echo "$d FAILED (max_locks_per_transaction = 64, max_connections = 40): $(grep -m2 -E 'ERROR|HINT' data/dumps/$d.default.log | tr '\n' ' ')"
      fi
      rm -f data/dumps/$d.default.dump
    done >> out/pg_dump_default_locks.txt
  fi
  ;;
timed)
  if ! grep -q '^max_locks_per_transaction = 5000' $PGD/data/postgresql.conf; then
    scripts/pg.sh set max_locks_per_transaction 5000 && scripts/pg.sh restart
  fi
  # Hot queries, migrations, create-agent samples first; dumps last (bounded by a timeout).
  for d in $DBS; do
    n=$(n_of $d)
    if [ $d != sh5000 ]; then
      $S query --db $d --agents $n --populated 100 --n 3000 > out/pg_query_$d.json
      $S migrate --db $d --agents $n > out/pg_migrate_$d.json
      l=$(wait_quiet "create sample $d"); $S create --db $d --from $n --to $((n+50)) | sed "s/}$/,\"load1_gate\":\"$l\"}/" > out/pg_create_sample_$d.json
    else
      $S query --db $d --layout shared --agents $n --populated 100 --n 3000 > out/pg_query_$d.json
      l=$(wait_quiet "shared migrate"); { echo "load1=$l"; $PSQL -d $d -c '\timing on' -c "ALTER TABLE am_s.memories ADD COLUMN spike_v2 integer"; } > out/pg_migrate_$d.txt 2>&1
      l=$(wait_quiet "create sample $d"); $S create --db $d --layout shared --from $n --to $((n+50)) | sed "s/}$/,\"load1_gate\":\"$l\"}/" > out/pg_create_sample_$d.json
    fi
  done
  for d in $DBS; do
    l=$(wait_quiet "pg_dump $d")
    if timeout ${DUMP_TIMEOUT:-420} /usr/bin/time -f "%e s elapsed, %M KiB max RSS" pg_dump -h $PGD -p 5499 -U postgres -Fc -f data/dumps/$d.dump $d 2> data/dumps/$d.time; then
      echo "$d load1=$l $(tail -1 data/dumps/$d.time) size=$(stat -c %s data/dumps/$d.dump)" >> out/pg_dump_full.txt
    else
      echo "$d load1=$l did not finish within ${DUMP_TIMEOUT:-420} s: $(tail -1 data/dumps/$d.time)" >> out/pg_dump_full.txt
    fi
    rm -f data/dumps/$d.dump
    if [ $d != sh5000 ]; then
      one=$($PSQL -d $d -c "SELECT location FROM am_registry.stores ORDER BY rid LIMIT 1")
      l=$(wait_quiet "pg_dump -n $d")
      if timeout ${DUMP_TIMEOUT:-420} /usr/bin/time -f "%e s elapsed, %M KiB max RSS" pg_dump -h $PGD -p 5499 -U postgres -Fc -n "$one" -f data/dumps/$d.one.dump $d 2> data/dumps/$d.one.time; then
        echo "$d -n $one load1=$l $(tail -1 data/dumps/$d.one.time) size=$(stat -c %s data/dumps/$d.one.dump)" >> out/pg_dump_one_agent.txt
      else
        echo "$d -n $one load1=$l did not finish within ${DUMP_TIMEOUT:-420} s" >> out/pg_dump_one_agent.txt
      fi
      rm -f data/dumps/$d.one.dump
    fi
  done
  ;;
*) echo "usage: DBS=... $0 setup|counts|timed"; exit 1 ;;
esac
