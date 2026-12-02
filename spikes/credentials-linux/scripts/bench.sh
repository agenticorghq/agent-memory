#!/usr/bin/env bash
# Spike S-5: fresh-process latency of every keystore operation (run as root; measures as amowner).
# Needs: scripts/build.sh, scripts/polkit-setup.sh (users), scripts/tpm-setup.sh (swtpm).
# RUNS (300) rounds after WARM (20); every round runs each spec once (interleaved). Each batch waits
# for a 1-minute load average < 1.5 and is redone when other processes use > 5 % of the CPU.
set -euo pipefail
cd "$(dirname "$0")/.."
D=$PWD; B=$D/target/spike/bin; R=$D/run/bench; OUT=$D/results
RUNS=${RUNS:-300}; WARM=${WARM:-20}
C=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff
TCTI="swtpm:host=127.0.0.1,port=2321"
rm -rf "$R"; mkdir -p "$R"; chown amowner "$R"; chmod 700 "$R"
cp run/amowner.pw "$R/kr.pw"; chown amowner "$R/kr.pw"
export TPM2TOOLS_TCTI=$TCTI; tpm2_flushcontext -t
# Keys and tokens for amowner (generated now, under run/: git-ignored).
su amowner -c "
  set -e; export HOME=$R/home; mkdir -p \$HOME; cd \$HOME
  $B/lc-file ks-create $R/keys/srv_test/agt_test.key > $R/file.pub
  $B/lc-keyring kr-put am:srv_test:agt_test 3600 u > /dev/null
  dbus-daemon --session --fork --address=unix:path=$R/bus --print-pid=1 > $R/dbus.pid
  export DBUS_SESSION_BUS_ADDRESS=unix:path=$R/bus
  gnome-keyring-daemon --unlock --components=secrets < $R/kr.pw > /dev/null
  for _ in \$(seq 100); do gdbus call --session -d org.freedesktop.DBus -o /org/freedesktop/DBus -m org.freedesktop.DBus.NameHasOwner org.freedesktop.secrets 2>/dev/null | grep -q true && break; sleep 0.1; done  # NameHasOwner never activates a second daemon
  $B/lc-ss-raw ss-put k_bench > $R/ss.pub
  TCTI=$TCTI $B/ks-tpm tpm-create $R/tpm > $R/tpm.pub
"
# Correctness before timing: every signer's output verifies.
for s in "lc-file ks-sign $R/keys/srv_test/agt_test.key|file|asn1" "lc-ss-raw ss-sign k_bench|ss|asn1" "lc-ss-dbus ss-sign k_bench|ss|asn1" \
         "lc-ss-zbus ss-sign k_bench|ss|asn1" "lc-tpm tpm-sign $R/tpm|tpm|fixed" "ks-tpm tpm-sign-cp $R/tpm|tpm|fixed"; do
  IFS='|' read -r cmd pub fmt <<<"$s"
  sig=$(su amowner -c "DBUS_SESSION_BUS_ADDRESS=unix:path=$R/bus TCTI=$TCTI $B/$cmd $C")
  printf "%-40s " "$cmd"; $B/credbench verify "$(cat $R/$pub.pub)" $C "$sig" $fmt
done
ENV_SS="DBUS_SESSION_BUS_ADDRESS=unix:path=$R/bus"
SPECS=(
  "floor: lc-base --version||$B/lc-base;--version"
  "file: lc-file ks-sign||$B/lc-file;ks-sign;$R/keys/srv_test/agt_test.key;$C"
  "file helper: ks-file ks-sign||$B/ks-file;ks-sign;$R/keys/srv_test/agt_test.key;$C"
  "keyring get: lc-keyring kr-get||$B/lc-keyring;kr-get;am:srv_test:agt_test;u"
  "keyring put: lc-keyring kr-put||$B/lc-keyring;kr-put;am:srv_test:agt_put;3600;u"
  "ss raw: lc-ss-raw ss-sign|$ENV_SS|$B/lc-ss-raw;ss-sign;k_bench;$C"
  "ss libdbus: lc-ss-dbus ss-sign|$ENV_SS|$B/lc-ss-dbus;ss-sign;k_bench;$C"
  "ss zbus: lc-ss-zbus ss-sign|$ENV_SS|$B/lc-ss-zbus;ss-sign;k_bench;$C"
  "ss zbus helper: ks-ss-zbus ss-sign|$ENV_SS|$B/ks-ss-zbus;ss-sign;k_bench;$C"
  "tpm: lc-tpm tpm-sign (persistent primary)|TCTI=$TCTI|$B/lc-tpm;tpm-sign;$R/tpm;$C"
  "tpm helper: ks-tpm tpm-sign|TCTI=$TCTI|$B/ks-tpm;tpm-sign;$R/tpm;$C"
  "tpm helper: ks-tpm tpm-sign-cp (CreatePrimary)|TCTI=$TCTI|$B/ks-tpm;tpm-sign-cp;$R/tpm;$C"
)
args=(); for s in "${SPECS[@]}"; do args+=(--spec "$s"); done
chown amowner "$OUT"; touch "$OUT/lat.tsv" "$OUT/lat-trace.tsv"; chown amowner "$OUT/lat.tsv" "$OUT/lat-trace.tsv"
q() { printf "'%s' " "${@//\'/\'\\\'\'}"; }
echo "load before: $(cat /proc/loadavg)"
su amowner -c "$B/credbench lat --runs $RUNS --warm $WARM --servers swtpm,gnome-keyring-d,dbus-daemon --out $OUT/lat.tsv $(q "${args[@]}")"
su amowner -c "$B/credbench lat --runs $((RUNS / 3)) --warm 10 --trace --servers swtpm,gnome-keyring-d,dbus-daemon --out $OUT/lat-trace.tsv $(q "${args[@]}")"
echo "load after: $(cat /proc/loadavg)"
kill "$(cat $R/dbus.pid)" 2>/dev/null || true; pkill -u amowner gnome-keyring || true
