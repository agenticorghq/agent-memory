# agent-memory

Long-term memory for AI agents. Each named agent has its own memory, shared by all of its running
instances and sub-agents: what it experienced, read and learned, the people and agents it works
with, its workspace and its work. Agents save and look things up with a few verbs (`remember`,
`recall`, `about`, `reflect`, `forget`). Hooks for Claude Code and Codex, or the host, save
conversations, and with Claude Code also how tests and builds went. In the background, the server
links memories, and with its models installed it marks outdated facts and conflicts and can learn
from the saved conversations. Memories that are not used fade from recall without being lost. An
admin can describe who an agent is, see every change to that, and take it back.

Two binaries: `agent-memory`, a light CLI for agents and people, and `agent-memoryd`, the server
with storage (SQLite, one file per agent), local models pinned by hash, and the background work.
By default everything runs on your own machine without a paid model, and the server goes online only
to download the embedding model (`--download manual` turns that off). Clients connect over TLS or a local
socket. Each agent is named by an identity file that is committed in its repository. An agent sees
only its own memory, and the admin manages everything. Hosts such as Agentic Org are admin clients
of its protobuf contract; it depends on no host.

**Status:** pre-release. Ready-made programs for Linux (x86-64 and ARM64) and the model files are
under [releases](https://github.com/agenticorghq/agent-memory/releases). How good the answers
are, with the goals that were missed: [v2.2 results](docs/plans/v2.2-results.md).

**Continuing development?** [Start here](START_HERE.md) for the current
release decision, the next engineering tasks and how to verify changes.

## Use it in an agent

The [deployment guide](docs/deployment-guide.md) goes from the build to a connected agent:
install the models, choose the settings, enroll an agent. There are four ways to connect one:

- **Command line:** `agent-memory`, with `--format json` for scripts and other languages, and a
  [skill](skills/agent-memory/SKILL.md) that tells the agent when to use it.
- **MCP:** `agent-memory mcp` on the same machine, or `/mcp` over HTTPS from elsewhere (off by default).
- **Hooks:** `agent-memoryd setup --harness claude-code` or `codex`. They only save. The agent
  still has to ask for its memories.
- **Rust:** the client in `crates/agent-memory-cli`. The [persona quickstart](docs/persona-quickstart.md)
  tries it and the command line on a throwaway store, with evidence, corrections, sessions and a restart.

People can look into a memory with the [Memory Explorer](apps/memory-ui/README.md), a web page for
the server that you build and turn on yourself.

The [host guide](docs/plans/persona/m10-m11-host.md)
explains how to check cited evidence, handle disagreements and distinguish
related observations from a verified event interval.

## Design

The [specifications](docs/README.md), [current decisions](docs/REVIEW.md#current-decisions)
and [implementation plan](docs/agent-memory-implementation-plan.md) describe the whole design,
also parts that **are not built yet**: Postgres as a second storage, an HTTP/JSON API for all
operations, and an identity that an agent forms from its own reflections. The
[persona milestones](docs/plans/persona/README.md) hold earlier designs, results and tests.

Licence: Apache-2.0 ([LICENSE](LICENSE)).
