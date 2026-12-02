#!/usr/bin/env bash
# Spike S-5: the kernel keyring as the token cache (run as root; tests run as amowner/amother).
# Prints each command and its outcome. Needs scripts/polkit-setup.sh (users) and target/spike/bin.
cd "$(dirname "$0")/.."
B=$PWD/target/spike/bin/lc-keyring
as() { local u=$1; shift; echo "  [$u] \$ $*"; su "$u" -c "$*" 2>&1 | sed 's/^/    /'; }
asl() { local u=$1; shift; echo "  [$u, su -l: new login session, pam_keyinit] \$ $*"; su -l "$u" -c "$*" 2>&1 | sed 's/^/    /'; }
pkill -u amowner 2>/dev/null; sleep 0.2

echo "## 1. Which keyring: put in one process, get from a new login session (su -l: pam_keyinit gives it a new session keyring)"
for r in u us s persistent; do
  as amowner "$B kr-put am:srv1:agt-$r 600 $r"
  asl amowner "$B kr-get am:srv1:agt-$r $r"
done

echo "## 2. Another process of the same user reads the token (keyctl from any shell of that user)"
as amowner "keyctl show @u; keyctl print \$(keyctl search @u user am:srv1:agt-u)"
echo "## 2b. Another user cannot"
ID=$(su amowner -c "keyctl search @u user am:srv1:agt-u")
as amother "keyctl print $ID"
as amother "$B kr-get am:srv1:agt-u u"

echo "## 3. Timeout: TTL 2 s, read at once, then after 3 s"
as amowner "$B kr-put am:srv1:short 2 u; $B kr-get am:srv1:short u; sleep 3; $B kr-get am:srv1:short u; echo exit=\$?"

echo "## 4. Lifetime: every amowner process gone, then a new login"
pkill -u amowner; sleep 0.5; echo "  amowner processes left: $(pgrep -u amowner | wc -l)"
for r in u persistent; do asl amowner "$B kr-get am:srv1:agt-$r $r; echo exit=\$?"; done
echo "  (a reboot clears every keyring: they are never written to disk)"

echo "## 5. User namespace (unshare -U -r, as an unprivileged sandbox would): a different user keyring?"
as amowner "unshare -U -r $B kr-get am:srv1:agt-u u; echo exit=\$?"
as amowner "unshare -U -r sh -c '$B kr-put am:ns:tok 60 u && $B kr-get am:ns:tok u'; $B kr-get am:ns:tok u; echo exit_outside=\$?"

echo "## 6. Docker, default seccomp profile (image built from local files, runs as root in the container)"
$B kr-put am:host:root-token 600 u >/dev/null && echo "  [host root] put am:host:root-token in @u"
echo "  \$ docker run --rm amtest:local /bin/lc-keyring kr-get am:host:root-token u"
docker run --rm amtest:local /bin/lc-keyring kr-get am:host:root-token u 2>&1 | sed 's/^/    /'; echo "    exit=${PIPESTATUS[0]}"
echo "  \$ docker run --rm amtest:local /bin/lc-keyring kr-put am:c:tok 60 u"
docker run --rm amtest:local /bin/lc-keyring kr-put am:c:tok 60 u 2>&1 | sed 's/^/    /'; echo "    exit=${PIPESTATUS[0]}"
echo "  \$ docker run --rm --security-opt seccomp=unconfined amtest:local /bin/lc-keyring kr-get am:host:root-token u"
docker run --rm --security-opt seccomp=unconfined amtest:local /bin/lc-keyring kr-get am:host:root-token u 2>&1 | sed 's/^/    /'
echo "  \$ docker run --rm --user $(id -u amowner) --security-opt seccomp=unconfined amtest:local /bin/lc-keyring kr-put am:from:container 600 u"
docker run --rm --user "$(id -u amowner)" --security-opt seccomp=unconfined amtest:local /bin/lc-keyring kr-put am:from:container 600 u 2>&1 | sed 's/^/    /'
as amowner "$B kr-get am:from:container u"
$B kr-del am:host:root-token u
