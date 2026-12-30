# Dogfood runbook: running agent-memory for the team

Status: P1a exit (A13); section 7, daily dogfooding with Claude Code and its scoreboard, round 37. Every command below was run once against the binaries of this branch
(`agent-memoryd`, `agent-memory`), on Linux. Outputs are abbreviated; ids and pins differ on your
machine. Admin is whoever holds an admin key file: there is no root step and no polkit.

## 1. Start a server

```sh
agent-memoryd init --listen 0.0.0.0:7720        # use the address sandboxes reach; default 127.0.0.1:7720
agent-memoryd serve                             # foreground; run it under your supervisor; SIGTERM stops it cleanly
```

`init` creates the data root (`$AGENT_MEMORY_DATA_ROOT`, else `~/.local/share/agent-memory`), the
server id, two TLS key pins (current and next), the Unix socket path (`$XDG_RUNTIME_DIR/agent-memory/agent-memoryd.sock`)
and the **owner admin key**, a `0600` file under `~/.config/agent-memory/keys/<server id>/adm_….key`.
It prints the pins and the key's id. Whoever can read that file administers the server, and every
admin action is audited with its id. A second `init` refuses. `serve` prints
`agent-memoryd serving: unix:… tls://…` when it accepts calls; a second `serve` on the same data root
exits and names the first one's listeners.

Serve with the embedding model by `serve --model-dir <dir>` (build feature `embed`), or leave it off:
recall then runs lexical and graph only and says `vector_unavailable`.

## 2. Give each agent an identity file, committed in the repository

On the machine that holds the owner key (same user as the server, over the Unix socket the approval is automatic):

```sh
cd my-repo
agent-memory init backend --name "Backend agent"
```

This creates the agent on the server, enrolls this machine (a device key, `0600`, under the
configuration directory) and writes `.agents/agent-memory/backend/agent-memory.json`: schema, handle,
agent id, display name, the server id, its URLs and its two TLS pins, no secrets. **Commit it.**
Add to the agent's instructions the line `init` prints
(`Your long-term memory is agent-memory: run agent-memory primer, then remember and recall as it says.`).

Anyone who clones the repository and has a credential for that agent uses the identity file as is:
`agent-memory whoami`, `remember`, `recall`. A second machine of a person logs in with
`agent-memory login` (it waits for an admin's approval: `agent-memory enrollment list|approve|deny`).
With several identity files in one repository the agent must be named (`--agent <handle>` or
`AGENT_MEMORY_AGENT`); the CLI never guesses.

## 3. Sandboxes

A sandbox (CI job, container, a coding agent's VM) has no device key and no identity file. It gets
three environment variables and nothing else.

**Over TLS, with an injected token** (the server on another host, or a sandbox in its own network namespace):

```sh
# on the admin side: a token for the agent, at most 86,400 s (24 h), prints tok_… then amt_…
agent-memory token issue agt_01m99zy726e1rt500qdxp6x3yw --ttl-s 3600 --label ci-sandbox

# in the sandbox
export AGENT_MEMORY_SERVER=tls://memory.internal:7720
export AGENT_MEMORY_SERVER_PIN=sha256:0a49…46f0          # either pin from `init`, or from the identity file
export AGENT_MEMORY_TOKEN=amt_…                          # or AGENT_MEMORY_TOKEN_FILE=/run/secrets/memory-token
agent-memory recall "rounding mode"
```

The token is bound to the agent: `--agent` naming another agent is refused before any call, and the
server says `not_found`. A token file that the host rewrites before expiry is re-read on every call.
Re-issue before the token expires; a sandbox never renews.

**By mounting the Unix socket** (a container on the same host as the server): bind-mount
`$XDG_RUNTIME_DIR/agent-memory/agent-memoryd.sock` and set `AGENT_MEMORY_SERVER=unix:/path/in/container`
and `AGENT_MEMORY_TOKEN`. The socket's peer user is checked as hygiene, never as a right: the token
is what grants access.

Sandboxes and the server on one host: bind the server to an address the sandbox reaches (a veth, a
bridge) or to `0.0.0.0`. Measured end to end, recall from a fresh CLI process in its own network
namespace is in the A1a-9 report; the network hop itself is a few tens of microseconds.

**A host that needs to administer** (create agents, issue tokens) without the owner's key holds a
service admin key. Create it with the server stopped:

```sh
mkdir -m 700 /srv/keys
agent-memoryd admin key add --kind service --name ci-host --out /srv/keys/ci-host.key
```

then on that host `export AGENT_MEMORY_ADMIN_KEY=/srv/keys/ci-host.key` (the directory must be `0700`; the
key's id is the sidecar `ci-host.key.id`). When the CLI is pointed at the server by
`AGENT_MEMORY_SERVER`, the CLI learns the server's id from an anonymous `whoami` on the pinned
connection (round 20); `AGENT_MEMORY_SERVER_ID=srv_…` stays an override, and a wrong one is refused. `agent-memory admin key list` shows keys and their kind; `admin key revoke <id>` ends a key and its tokens.
`agent-memoryd init --service-admin <file>` makes one at the start.

## 4. Issue and revoke

```sh
agent-memory token list                       # id, agent, label
agent-memory token revoke tok_01m99zybwz…     # the next call with that token: error unauthenticated: the credential has been revoked
agent-memory device list                      # enrolled machines
agent-memory device revoke dev_01m99zy72m…    # its tokens go with it
agent-memory agent delete <agent id>          # archives the store and revokes every credential of the agent (--purge deletes it)
```

On a machine whose device was revoked, `agent-memory login` (round 20) asks the server with the
device's own key; when the server says the device is revoked it deletes the stale key, device id
and cached tokens for that agent and server and enrolls again (with the owner's admin key that is
automatic, otherwise an admin approves the code it prints). An unreachable server leaves the files
alone, and `already logged in` still means the server accepted the device.

## 5. Rotate the TLS key

```sh
agent-memory tls rotate
sha256:871e…c8        # the pin now current (it was the "next" one)
sha256:3a44…bd        # the new next pin
```

Identity files and sandboxes list two pins (current and next). Rotating once needs no edit: the
pin that was next is now current, so every client still matches. **Before the next rotation**, replace
the pins in the committed identity files and in `AGENT_MEMORY_SERVER_PIN` by the two printed ones;
rotating twice with no edit leaves clients with a pin that matches neither. So `tls rotate` refuses a
second rotation inside 24 hours (round 20):

```
error conflict: the TLS key was rotated 2h05m ago: clients pinned to the previous key will fail; update identity-file pins first
hint: put the two pins of the last rotation in the identity files and AGENT_MEMORY_SERVER_PIN, then run: agent-memory tls rotate --force
```

Update the pins, then `agent-memory tls rotate --force`. The window is `AGENT_MEMORY_TLS_ROTATE_WINDOW_S`
(seconds, set in the server's environment; 0 allows any; the settings file will carry it with the rest of
the configuration). The time of the last rotation is kept in `<data root>/server/tls-rotated-at`.

## 6. What to watch while dogfooding

- `agent-memory status`: the agent, its pipeline depth (pending, ready, running, dead jobs) and whether the embedder is ready.
- A recall answering `meta.degraded: ["vector_late"]` lost its vector branch to the 80 ms deadline; it is
  counted in the A1a-9 bench. Everything else of the result is complete.
- Offline: a `remember` made while the server is down is spooled on the client and replayed with the same
  idempotency key at the next successful call (`agent-memory spool list`, `agent-memory spool flush`).
- Triage issues from the week of use against the exit criterion in the P1a plan (daily use over the Unix
  socket and TLS).

## 7. Daily dogfooding with Claude Code, and the scoreboard (round 37)

The point of dogfooding is a number that moves: how often memory gave the agent what it needed.
One always-on machine runs the server; every Claude Code session in the repositories you work in
captures its turns and recalls through it; the server logs what happened; once a week
`dogfood report` turns the log into a scoreboard. Nothing in this section calls a paid service.

**1. Install and start the server under the user's supervisor.**

```sh
cargo install --locked --path apps/agent-memoryd --features embed
cargo install --locked --path apps/agent-memory
agent-memoryd init                     # once; Unix socket only is fine for one machine
```

`~/.config/agent-memory/config.toml` (macOS: `~/Library/Application Support/agent-memory/config.toml`):

```toml
[dogfood]
log = true          # <data root>/dogfood.jsonl, 0600

# Optional: extraction through Claude Code's own login (no API key). Leave it out to start with:
# recall then finds what the agent remembered itself.
# [worker]
# extractor = "command"
# command = ["python3", "/path/to/agent-memory/tools/dogfood/claude-extract.py"]
```

macOS, `~/Library/LaunchAgents/dev.agent-memory.server.plist` (then `launchctl load -w` it):

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>dev.agent-memory.server</string>
  <key>ProgramArguments</key><array><string>/Users/YOU/.cargo/bin/agent-memoryd</string><string>serve</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardErrorPath</key><string>/tmp/agent-memoryd.log</string>
</dict></plist>
```

Linux, `~/.config/systemd/user/agent-memoryd.service` (then `systemctl --user enable --now agent-memoryd`
and `loginctl enable-linger $USER`):

```ini
[Unit]
Description=agent-memory server
[Service]
ExecStart=%h/.cargo/bin/agent-memoryd serve
Restart=on-failure
[Install]
WantedBy=default.target
```

**2. Give each repository the agent and the hooks.**

```sh
cd ~/src/my-repo
agent-memory init dev --name "Vitor's dev agent"     # the same handle in every repository: one memory
agent-memoryd setup --harness claude-code --scope local
```

and add to the repository's `CLAUDE.md` (or `~/.claude/CLAUDE.md` for every repository):

```
Your long-term memory is agent-memory: run `agent-memory primer` once per session, then remember
and recall as it says. Recall before you start a task. When a recalled memory did not fit the
question, run `agent-memory feedback <ref> --verdict irrelevant --query "<the question>"`; when it
helped, `--verdict helpful`.
```

The hooks record every turn's prompt in the dogfood log; the agent's own `recall`, `remember`,
`feedback` and `reflect` calls are logged with their latency.

**3. Read the scoreboard.**

```sh
agent-memoryd dogfood report --days 7          # Markdown; --json for the numbers
```

| Number | What it says |
| --- | --- |
| Hit rate | recalls that returned something, were not marked not relevant, and were not followed by the agent learning the answer elsewhere |
| Misses | empty recalls, and recalls followed within 30 minutes by a `remember` covering at least half of the query's terms ("learned after") |
| Marked not relevant / helpful | recalls whose memories got that verdict within the hour (`feedback` or `reflect --misled/--helped`) |
| Re-asks | prompts that repeat a prompt of an earlier session (content-term Jaccard at least 0.5, three shared terms): what memory should have carried. Its examples are listed for reading |
| Recall latency | p50, p95 and p99 of the server's time per recall; degraded recalls counted |

**4. Replay real conversations before a change ships.** Claude Code keeps each session's
transcript under `~/.claude/projects/<project>/`. The replay feeds every person prompt, oldest
first, to a fresh in-process engine: recall with the prompt, then remember it. It writes a dogfood
log and prints its scoreboard, plus **re-ask recall@k**: for a prompt that repeats an earlier
session's, whether the recall returned the earlier prompt.

```sh
agent-memoryd dogfood replay --transcripts ~/.claude/projects/-Users-you-src-my-repo \
  --model-dir ~/.local/share/agent-memory/models/<model> --out /tmp/replay.jsonl
```

Run it on main and on the branch, and compare. The ground truth is lexical (repeats found by shared
terms), so it rewards the lexical branch; read the listed examples, and keep it as a regression
check rather than a quality claim. Transcripts and replay logs hold your conversations: keep them
out of the repository.
