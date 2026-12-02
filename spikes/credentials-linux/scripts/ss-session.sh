#!/usr/bin/env bash
# Run a command inside a fresh D-Bus session with gnome-keyring-daemon's Secret Service, headless.
# Usage (as the test user): ss-session.sh PASSWORD_FILE COMMAND...   (HOME should be a scratch dir)
set -euo pipefail
pwfile=$1; shift
exec dbus-run-session -- bash -c '
  gnome-keyring-daemon --unlock --components=secrets < "$0" > /dev/null
  for _ in $(seq 100); do gdbus call --session -d org.freedesktop.DBus -o /org/freedesktop/DBus -m org.freedesktop.DBus.NameHasOwner org.freedesktop.secrets 2>/dev/null | grep -q true && break; sleep 0.1; done  # NameHasOwner never activates a second daemon
  "$@"' "$pwfile" "$@"
