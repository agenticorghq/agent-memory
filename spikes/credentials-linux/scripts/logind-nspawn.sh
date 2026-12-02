#!/usr/bin/env bash
# Spike S-5: polkit with a real logind, in a systemd-nspawn container built from this machine's own
# /usr (read-only bind) and a copy of /etc (run as root, after polkit-setup.sh; needs
# systemd-container). Runs polkit/session_probe.py in a login session of amowner, then the
# unix-session subject check that aborts polkitd 124.
set -uo pipefail
cd "$(dirname "$0")/.."
R=$PWD/run/nspawn-root
rm -rf "$R"; mkdir -p "$R"/{usr,var,home,root,tmp,proc,sys,dev,run,opt/probe}
cp -a /etc "$R/etc"; rm -f "$R/etc/os-release"; cp -L /etc/os-release "$R/etc/os-release"
for d in bin sbin lib lib64; do [ -L /$d ] && ln -s "$(readlink /$d)" "$R/$d"; done
cp -a /home/amowner "$R/home/"
rm -f "$R"/etc/systemd/system/multi-user.target.wants/{docker,containerd}.service
cp polkit/{probe.py,session_probe.py,session_agent.py} "$R/opt/probe/"; chmod 755 "$R"/opt/probe/*
systemd-nspawn --directory="$R" --bind-ro=/usr --boot --register=no --keep-unit --machine=amtest \
  --console=passive --private-network > run/nspawn.log 2>&1 &
for _ in $(seq 60); do
  P=$(pgrep -f "systemd-nspawn --directory=$R" | head -1); C=$([ -n "$P" ] && pgrep -P "$P" | head -1)
  [ -n "$C" ] && nsenter -t "$C" -a systemctl is-system-running 2>/dev/null | grep -qE 'running|degraded' && break; sleep 1
done
inside() { nsenter -t "$C" -a "$@"; }
inside systemctl start polkit
PW=$(cat run/amowner.pw)
inside su -l amowner -c "AM_PW='$PW' /usr/bin/python3.12 -u /opt/probe/session_probe.py x" 2>&1 | sed 's/\x1b\[[0-9;]*m//g'
echo "## unix-session subject"
inside su -l amowner -c 'gdbus call --system -d org.freedesktop.PolicyKit1 -o /org/freedesktop/PolicyKit1/Authority -m org.freedesktop.PolicyKit1.Authority.CheckAuthorization "(\"unix-session\", {\"session-id\": <\"$XDG_SESSION_ID\">})" dev.agent-memory.admin "{}" 0 ""' 2>&1
inside journalctl -u polkit --no-pager -n 3
inside systemctl poweroff
