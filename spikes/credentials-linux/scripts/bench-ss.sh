#!/usr/bin/env bash
# Spike S-5: Secret Service fetch+sign latency, measured inside the same dbus-run-session as the
# unlocked gnome-keyring (run as root; measures as amowner). Set-up uses the zbus client only: the
# hand-written client can make gnome-keyring 46.1 abort within a few calls (RESULTS.md §3.3).
# Not run to completion in the spike (no quiet window left); see RESULTS.md §4.1. In bench.sh the bench's collection was
# found locked during the timed batches (cause not found), so these rows are timed here, with an
# unlocked check before and after, and every run must succeed (failures column 0).
set -euo pipefail
cd "$(dirname "$0")/.."
D=$PWD; B=$D/target/spike/bin; R=$D/run/bench-ss; OUT=$D/results
RUNS=${RUNS:-300}; WARM=${WARM:-20}
# SS_CLIENTS: which clients to time in this session (the hand-written client is timed in a session
# of its own: it can make gnome-keyring 46.1 abort after ~80-1,000 calls, see RESULTS.md §3.3).
SS_CLIENTS=${SS_CLIENTS:-lc-ss-raw lc-ss-dbus lc-ss-zbus ks-ss-zbus}; TAG=${TAG:-ss}
C=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff
rm -rf "$R"; mkdir -p "$R/home"; cp run/amowner.pw "$R/kr.pw"; chown -R amowner "$R"; chmod 700 "$R"
touch "$OUT/lat-$TAG.tsv" "$OUT/lat-$TAG-trace.tsv"; chown amowner "$OUT/lat-$TAG.tsv" "$OUT/lat-$TAG-trace.tsv"
cat > "$R/inner.sh" <<IN
set -e
check() { s=\$($B/lc-ss-zbus ss-status k_bench); echo "[\$1] \$s"; case "\$s" in *locked=false*unlocked_items=1*) ;; *) echo "keyring not usable"; exit 1;; esac; }
$B/lc-ss-zbus ss-put k_bench > $R/ss.pub
for v in $SS_CLIENTS; do printf "%-12s " \$v; $B/credbench verify \$(cat $R/ss.pub) $C \$($B/\$v ss-sign k_bench $C) asn1; done
check before
SPECS=(--spec "floor: lc-base --version||$B/lc-base;--version")
for v in $SS_CLIENTS; do SPECS+=(--spec "ss \$v ss-sign||$B/\$v;ss-sign;k_bench;$C"); done
$B/credbench lat --runs $RUNS --warm $WARM --servers swtpm,gnome-keyring-d,dbus-daemon --out $OUT/lat-$TAG.tsv "\${SPECS[@]}"
check after-headline
$B/credbench lat --runs \$(( $RUNS / 3 )) --warm 10 --trace --servers swtpm,gnome-keyring-d,dbus-daemon --out $OUT/lat-$TAG-trace.tsv "\${SPECS[@]}"
check after-trace
IN
chmod 755 "$R/inner.sh"
su amowner -c "export HOME=$R/home; cd \$HOME; CREDBENCH_MAX_WAIT=${CREDBENCH_MAX_WAIT:-7000} $D/scripts/ss-session.sh $R/kr.pw bash $R/inner.sh"
