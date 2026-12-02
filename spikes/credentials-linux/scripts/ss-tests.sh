#!/usr/bin/env bash
# Spike S-5: Secret Service behaviour of the three clients (run as root after polkit-setup.sh and
# build.sh; tests run as amowner in scratch HOMEs under run/ss). Prints each case with exit code and
# time; transcripts in results/ss-*.txt came from these steps.
cd "$(dirname "$0")/.."
D=$PWD; B=$D/target/spike/bin; S=$D/run/ss
mkdir -p "$S"; chown amowner "$S"; cp run/amowner.pw "$S/kr.pw"; chown amowner "$S/kr.pw"
cat > "$S/cases.sh" <<IN
B=$B
t() { local s=\$(date +%s%N); "\$@" > /dev/null 2> /tmp/ss.err; local rc=\$?; echo "  \$* -> exit \$rc in \$(( (\$(date +%s%N) - s) / 1000000 )) ms: \$(grep -v -E 'inotify|Activat' /tmp/ss.err | head -c 200 | tr '\n' ' ')"; }
C=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff
case "\$1" in
basic)
  for v in lc-ss-raw lc-ss-dbus lc-ss-zbus; do
    pub=\$(\$B/\$v ss-put k-\$v); sig=\$(\$B/\$v ss-sign k-\$v \$C); echo "\$v: \$(\$B/credbench verify \$pub \$C \$sig asn1)"; done
  echo "secret-tool reads \$(secret-tool lookup application agent-memory key k-lc-ss-raw | wc -c) bytes of PKCS#8"
  SS_DH=1 \$B/lc-ss-zbus ss-sign k-lc-ss-zbus > /dev/null && echo "zbus with the DH session: ok"
  SS_DH=1 \$B/lc-ss-dbus-dh ss-sign k-lc-ss-zbus > /dev/null && echo "libdbus with the DH session: ok" ;;
locked)
  echo "## unlocked"; for v in lc-ss-raw lc-ss-dbus lc-ss-zbus; do \$B/\$v ss-put k-\$v > /dev/null; t \$B/\$v ss-sign k-\$v; done
  gdbus call --session -d org.freedesktop.secrets -o /org/freedesktop/secrets -m org.freedesktop.Secret.Service.Lock "['/org/freedesktop/secrets/collection/login']" > /dev/null
  echo "## after Secret.Service.Lock of the login collection"; for v in lc-ss-raw lc-ss-dbus lc-ss-zbus; do t \$B/\$v ss-sign k-\$v; \$B/\$v ss-status k-\$v; done
  echo "## secret-tool lookup while locked (asks to unlock; the prompter needs a display)"; t timeout 15 secret-tool lookup application agent-memory key k-lc-ss-raw
  echo "## ss-put while locked"; for v in lc-ss-raw lc-ss-dbus lc-ss-zbus; do t timeout 15 \$B/\$v ss-put k-new-\$v; done ;;
nobus) echo "## (a) no session bus (DBUS_SESSION_BUS_ADDRESS and XDG_RUNTIME_DIR unset)"
  for v in lc-ss-raw lc-ss-dbus lc-ss-zbus; do t env -u DBUS_SESSION_BUS_ADDRESS -u XDG_RUNTIME_DIR \$B/\$v ss-sign k; done ;;
noprovider) echo "## (b) a session bus, nothing provides org.freedesktop.secrets, no activation files"
  for v in lc-ss-raw lc-ss-dbus lc-ss-zbus; do t \$B/\$v ss-sign k; done ;;
activatable) echo "## (c) gnome-keyring installed but not running, no login keyring: D-Bus activation starts it"
  for v in lc-ss-raw lc-ss-dbus lc-ss-zbus; do t timeout 30 \$B/\$v ss-sign k; t timeout 30 \$B/\$v ss-put k; done ;;
esac
IN
chmod 755 "$S/cases.sh"
su amowner -c "export HOME=$S/h1; rm -rf \$HOME; mkdir -p \$HOME; cd \$HOME; $D/scripts/ss-session.sh $S/kr.pw bash $S/cases.sh basic"
su amowner -c "export HOME=$S/h2; rm -rf \$HOME; mkdir -p \$HOME; cd \$HOME; $D/scripts/ss-session.sh $S/kr.pw bash $S/cases.sh locked"
su amowner -c "export HOME=$S/h3; rm -rf \$HOME; mkdir -p \$HOME; cd \$HOME; bash $S/cases.sh nobus"
su amowner -c "export HOME=$S/h4; rm -rf \$HOME; mkdir -p \$HOME; cd \$HOME; dbus-run-session --config-file=$D/polkit/session-noactivation.conf -- bash $S/cases.sh noprovider"
su amowner -c "export HOME=$S/h5; rm -rf \$HOME; mkdir -p \$HOME; cd \$HOME; dbus-run-session -- bash $S/cases.sh activatable"
