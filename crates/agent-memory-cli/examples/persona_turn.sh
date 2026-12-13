#!/usr/bin/env bash
# Run with bash from the checkout root after following docs/persona-quickstart.md.
set -euo pipefail
umask 077
app="$PWD/target/cli/agent-memory"
daemon="$PWD/target/release/agent-memoryd"
example="$PWD/target/release/examples/persona_turn"
for bin in "$app" "$daemon" "$example" git jq; do
  command -v "$bin" >/dev/null || { echo "Missing $bin. See docs/persona-quickstart.md" >&2; exit 1; }
done
for name in ${!AGENT_MEMORY_@}; do unset "$name"; done
demo=$(mktemp -d /tmp/agent-memory-demo.XXXXXXXX)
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
export HOME="$demo/home" XDG_CONFIG_HOME="$demo/config" XDG_STATE_HOME="$demo/state"
export XDG_RUNTIME_DIR="$demo/run" XDG_DATA_HOME="$demo/share" AGENT_MEMORY_DATA_ROOT="$demo/data"
export AGENT_MEMORY_KEYRING=off
mkdir "$HOME" "$XDG_CONFIG_HOME" "$XDG_STATE_HOME" "$XDG_RUNTIME_DIR" "$XDG_DATA_HOME"
git init -q "$demo/repo"
cd "$demo/repo"
start_server() {
  "$daemon" serve --download manual >>"$demo/server.log" 2>&1 &
  pid=$!
  for ((i=0; i<100; i++)); do
    if "$app" hello >/dev/null 2>&1; then return; fi
    sleep 0.1
  done
  echo 'Could not start the disposable daemon.' >&2
  exit 1
}
"$daemon" init --listen 127.0.0.1:0 >/dev/null
start_server
"$app" init copilot >/dev/null
agent=$(jq -er .agent_id .agents/agent-memory/copilot/agent-memory.json)
turn() { "$app" "$@" --agent copilot --session demo-main --format json; }

# Save a receipt, retry it unchanged, and ask for an evidence-backed answer.
remember() { turn remember 'For this project, run formatting before unit tests.' --idempotency-key demo-original; }
original=$(remember | jq -er '.data.written[0].ref')
[[ $(remember | jq -er '.data.written[0].ref') == "$original" ]]
context=$(turn context --brief --max-tokens 512)
tag=$(jq -er '.data.pinned.etag' <<<"$context")
turn context --brief --max-tokens 512 --if-etag "$tag" | jq -e '.data.pinned.unchanged' >/dev/null
echo 'The original receipt and pinned tag both matched.'
turn recall 'project formatting unit tests' | jq '.data | {answer_status, evidence: [.memories[].ref]}'
turn capture --idempotency-key demo-turn --input-json \
  '{"events":[{"episode":{"messages":[{"role":"user","text":"Which check comes first?"},{"role":"assistant","text":"Formatting."}]}}]}' \
  | jq -e '.data.accepted | length == 1' >/dev/null
updated=$(turn remember 'For this project, run unit tests before formatting.' --replaces "$original" \
  --idempotency-key demo-correction | jq -er '.data.written[0].ref')

# Use the actual occurrence key. Acknowledge only after delivering the reminder.
due=$(date -u +%Y-%m-%dT%H:%M:%SZ)
turn watch add 'Review our check order.' --due-at "$due" --idempotency-key demo-watch >/dev/null
item=$(turn watch list --due-only | jq -e '.data.watchpoints[0]')
jq -r '.text' <<<"$item"
turn watch done "$(jq -er '.ref' <<<"$item")" --action acknowledge \
  --delivery-key "$(jq -er '.delivery_key' <<<"$item")" --idempotency-key demo-ack >/dev/null

# Worker sessions share durable facts. A session note stays in its own session.
"$app" note set 'Draft the checklist' --scope session --section plan --session worker-a --idempotency-key demo-note >/dev/null
"$app" note commit --scope session --session worker-a --idempotency-key demo-commit >/dev/null
notes() { "$app" note get --scope session --session "$1" --format json | jq '[.data.notes[] | select(.section == "plan")] | length'; }
[[ $(notes worker-a) == 1 && $(notes worker-b) == 0 ]]
token=$("$app" token issue "$agent" --ttl-s 300 --label scope-check --format json | jq -er '.data.token')
if denied=$(AGENT_MEMORY_TOKEN="$token" AGENT_MEMORY_AGENT="$agent" \
    "$app" recall 'unit tests' --agent agt_other --format json); then
  echo 'Unexpected access to another agent.' >&2
  exit 1
fi
unset token
jq -e '.error.code == "forbidden"' <<<"$denied" >/dev/null
echo 'Session isolation and cross-agent refusal passed.'

# Check restart recovery and two runs of the Rust example against the same store.
stop_server
start_server
[[ $(remember | jq -er '.data.written[0].ref') == "$original" ]]
turn recall 'project formatting unit tests' | jq -e --arg id "$updated" 'any(.data.memories[]; .ref == $id)' >/dev/null
echo 'After restart the receipt matched and the corrected assertion was recalled.'
"$example" copilot
"$example" copilot
