#!/usr/bin/env bash
# Spike S-5: a polkit test bed in a container without systemd/logind (run as root).
#  - users: amowner (the human owner; also runs the server and the "agent"; in group sudo),
#           amsvc (a server under its own OS user), amother (another user)
#  - passwords generated now, stored in run/ (git-ignored), never committed
#  - system D-Bus and polkitd started by hand; the spike's actions installed
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p run && chmod 700 run
for u in amowner amsvc amother; do
  id "$u" >/dev/null 2>&1 || useradd -m -s /bin/bash "$u"
  if [ ! -f "run/$u.pw" ]; then
    head -c 12 /dev/urandom | base64 | tr -d '/+=' > "run/$u.pw"; chmod 600 "run/$u.pw"
    echo "$u:$(cat run/$u.pw)" | chpasswd
  fi
done
usermod -aG sudo amowner
install -m 644 polkit/dev.agent-memory.admin.policy /usr/share/polkit-1/actions/
mkdir -p /run/dbus
if ! [ -S /run/dbus/system_bus_socket ] || ! pgrep -x dbus-daemon >/dev/null; then
  rm -f /run/dbus/pid /run/dbus/system_bus_socket
  dbus-daemon --system --fork
fi
if ! pgrep -x polkitd >/dev/null; then
  /usr/lib/polkit-1/polkitd --no-debug > run/polkitd.log 2>&1 &
  for _ in $(seq 50); do gdbus introspect --system -d org.freedesktop.PolicyKit1 -o /org/freedesktop/PolicyKit1/Authority >/dev/null 2>&1 && break; sleep 0.1; done
fi
pgrep -a dbus-daemon; pgrep -a polkitd
pkaction --action-id dev.agent-memory.admin --verbose
