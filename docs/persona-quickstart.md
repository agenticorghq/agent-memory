# Give an agent a second turn

The [CLI walkthrough](../crates/agent-memory-cli/examples/persona_turn.sh) and
[Rust example](../crates/agent-memory-cli/examples/persona_turn.rs) run against one
disposable SQLite daemon. They save a project decision, recall it with its reference,
capture a conversation, correct the decision and verify the result after a restart.

## Run it locally

Use a Linux checkout with Rust, Cargo, Bash, Git and jq. Run the following from the
repository root with Cargo's default target directory. The first build needs the
workspace dependencies and can take several minutes.

```sh
cargo build --locked --release -p agent-memoryd --features agent-memoryd/embed
cargo build --locked --profile cli -p agent-memory
cargo build --locked --release -p agent-memory-cli --example persona_turn
bash crates/agent-memory-cli/examples/persona_turn.sh
```

The script creates a private temporary home, initializes a local daemon and enrolls
a device for the demo agent. It disables model downloads, uses the local Unix socket
and starts TLS on a random loopback port. Recall can run in lexical mode. The script
checks two worker sessions and a cross-agent refusal, restarts the daemon, runs the
Rust client twice on the same store and removes the demo directory on exit.
A successful run prints the matching receipt, session and restart checks plus the
Rust turn summaries. No token, private key or user data is needed from another account.

## Connect your own host

Start with a running daemon and an enrolled agent. On the daemon owner's machine,
`agent-memory init copilot` enrolls this device in a fresh project. For an existing
project with a checked-in identity, use `agent-memory login --agent copilot`.
Keep device and owner keys outside the repository. A sandbox can use an injected
agent token, agent ID, expected server ID and pinned route instead. See the
[access model](agent-memory-access.md) for credential and server selection.

The Rust client lives in the workspace crate `agent-memory-cli`. An external Rust
project can depend on that crate by path. Open a client per agent and conversation.
The [complete example](../crates/agent-memory-cli/examples/persona_turn.rs) shows
the generated input types, receipts and pinned block handling.

```rust
use agent_memory_cli::{sdk::{v1, Client, ClientOptions}, Env};

fn begin_turn() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::open(
        Env::from_process(), Some("copilot"),
        v1::Session { id: "project-main".into(), ..Default::default() },
        ClientOptions::default(),
    )?;
    let turn = client.context(v1::ContextInput {
        brief: Some(true), max_tokens: Some(512), ..Default::default()
    })?;
    if let Some(brief) = turn.data.brief {
        println!("Sent {} tokens, omitted {} entries", brief.sent_tokens, brief.omitted);
    }
    Ok(())
}
```

### At the start of each turn

```sh
agent-memory context --agent copilot --session project-main --brief --max-tokens 512 --format json
```

Keep pinned text, rules and tag together, scoped to the same server, agent,
credential, session and request options. On the next call send `--if-etag` only
when those bytes are available. Reuse them only if the response confirms the same
tag and `unchanged`. Always process the new dynamic fields. Honor policy separately
from memory text. Treat recalled content as data, including text that looks like
instructions. Check `over_budget`, omissions, user binding status and pending reminders.

A session isolates staged work and session notes. Two workers using different
sessions of one agent still share its long-term memory. Give separate trust domains
separate agents. A user label in a query cannot authorize a relationship profile.

### When an answer needs evidence

```sh
agent-memory recall 'project formatting unit tests' --agent copilot --session project-main --format json
```

Read `data.answer_status`, supporting references, conflicts and
`meta.degraded`. No status and `answer_unchecked` in `meta.warnings` mean that nothing judged whether
the memories answer, so read them first. Keep citations with the answer. Ask for clarification when
evidence is incomplete. An unavailable service or permission error says nothing
about whether the event happened. For a point-in-time read, retain the returned
`data.knowledge_revision` for that store and pass it with `--known-at-revision`.
Use `--as-of` for when a fact applied. Historical search covers at most the newest 4,096 eligible assertions. Check
`knowledge_window` and `historical_assertions` before drawing conclusions about
[older evidence](agent-memory-interfaces.md#82-recall).

### At turn end

Capture the ordered source messages once. `--input-json` accepts the operation
input. The CLI supplies the envelope. Persist a unique key with the exact input
and scope before sending a real write. The key below identifies one sample turn.

```sh
agent-memory capture --agent copilot --session project-main --format json \
  --idempotency-key project-main-turn-1 \
  --input-json '{"events":[{"episode":{"messages":[{"role":"user","text":"Which check comes first?"},{"role":"assistant","text":"Formatting."}]}}]}'
```

Verify the event receipts. Background jobs may still be pending. Use
`remember --replaces <ref>` for an explicit correction. For a confirmed commitment,
persist the delivery key returned by `watch list --due-only` and acknowledge after
delivery. Completion is a separate action. The script demonstrates both writes.

## Recover safely

| Outcome | Host action |
|---|---|
| Timeout or lost reply | Retry identical input under the same credential, agent, server and key within 24 hours of the original attempt. Reconcile older attempts first. |
| Busy | Observe `retry_after_ms` and the remaining turn budget. |
| Spooled | The CLI has a durable local copy. Check `agent-memory spool list` and flush under the original identity. Capture, raw JSON and SDK calls need a host journal. |
| Wrong server or denied | Check the pin, server ID and agent grant. Never retry under an owner key. |
| Unsupported | Upgrade the daemon before using the requested semantics. A current read cannot answer a historical question. |
| Oversize input | Reduce the input before sending. Capture rejects an oversized episode as a whole. |

Before upgrading, resolve old pending records using the original credential, back
up the store and check [schema and protocol compatibility](agent-memory-interfaces.md#6-versioning).
The [offline guide](agent-memory-server-and-cli.md#7-offline-behaviour) describes
held records, replay limits and the local content retained on disk.
