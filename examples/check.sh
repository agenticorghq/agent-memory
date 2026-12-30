#!/usr/bin/env bash
# Runs both examples against a throwaway server, then again with the server stopped.
# Usage: bash examples/check.sh <folder with agent-memory and agent-memoryd>
# Needs bash, git, python3 and Node 22.18+.
set -euo pipefail
umask 077
bin=$(cd "${1:?usage: check.sh <folder with agent-memory and agent-memoryd>}" && pwd)
examples=$(cd "$(dirname "$0")" && pwd)
for name in ${!AGENT_MEMORY_@}; do unset "$name"; done
# A short path: the server's socket lives under it.
demo=$(mktemp -d "${TMPDIR:-/tmp}/am.XXX")
pid=
stop_server() {
  if [[ -n "$pid" ]]; then
    kill -TERM "$pid" 2>/dev/null || true
    wait "$pid" || true
    pid=
  fi
}
cleanup() {
  stop_server
  cd /
  rm -rf -- "${demo:?}"
}
trap cleanup EXIT
trap 'exit 1' INT TERM
export PATH="$bin:$PATH" HOME="$demo/h" XDG_CONFIG_HOME="$demo/c" XDG_STATE_HOME="$demo/s"
export XDG_RUNTIME_DIR="$demo" XDG_DATA_HOME="$demo/d" AGENT_MEMORY_DATA_ROOT="$demo/data"
export AGENT_MEMORY_KEYRING=off
mkdir "$HOME"
git init -q "$demo/p"
cd "$demo/p"
agent-memoryd init --listen 127.0.0.1:0 >/dev/null
agent-memoryd serve --download manual >"$demo/server.log" 2>&1 &
pid=$!
for ((i = 0; i < 100; i++)); do
  agent-memory hello >/dev/null 2>&1 && break
  sleep 0.1
done
agent-memory init copilot >/dev/null || { cat "$demo/server.log" >&2; exit 1; }

# The examples as a reader runs them, then the odd inputs.
python3 "$examples/python/agent_memory.py" copilot
node "$examples/typescript/agent-memory.mts" copilot
python3 "$examples/check.py"
node "$examples/check.mts"
stop_server
python3 "$examples/check.py" down
node "$examples/check.mts" down

# A reply that is not the command line's own is an error the caller can catch.
mkdir "$demo/fake"
printf '#!/bin/sh\ncat >/dev/null\necho "$FAKE_REPLY"\n' >"$demo/fake/agent-memory"
chmod u+x "$demo/fake/agent-memory"
for reply in null '{}' '{"ok":false}'; do
  FAKE_REPLY=$reply PATH="$demo/fake:$PATH" python3 "$examples/check.py" garbled
  FAKE_REPLY=$reply PATH="$demo/fake:$PATH" node "$examples/check.mts" garbled
done
# Importing the module works when the program's first argument is no file.
cd "$examples/typescript"
node -e 'import("./agent-memory.mts")' no-such-file
