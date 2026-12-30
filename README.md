# agent-memory

Long-term memory for AI agents. Each named agent has its own memory, shared by all of its running
instances and sub-agents: what it experienced, read and learned, the people and agents it works
with, its workspace and its work. Agents save and look things up with a few verbs (`remember`,
`recall`, `about`, `reflect`, `forget`). Hooks for Claude Code and Codex, or the program that runs
the agent (the host), save conversations, and with Claude Code also how tests and builds went.

In the background, the server links memories. With the verifier model installed, it also marks
outdated facts and conflicts, and `recall` checks whether the memories it found answer the question.
With the curator model installed and turned on in the settings, it learns from the saved conversations.
Memories that are not used fade from recall without being lost. An admin can describe who an agent is,
see every change to that, and take it back.

Two binaries: `agent-memory`, a light CLI for agents and people, and `agent-memoryd`, the server,
which keeps the memories (SQLite, one file per agent), runs the local models (separate files, pinned
by hash) and does the background work. By default everything runs on your own machine without a paid
model, and the server goes online only to download the embedding model (`--download manual` turns that
off). Clients connect over TLS or a local socket. In a repository, an agent is named by a committed
identity file. Agents that connect with a key or a host's token need none. An agent sees only its own
memory, and the admin manages everything. A host such as Agentic Org connects as an admin client
over the protobuf contract. agent-memory itself needs no host.

**Status:** pre-release. Ready-made programs for Linux (x86-64 and ARM64) and the model files are
under [releases](https://github.com/agenticorghq/agent-memory/releases). How good the answers are
today, with the model that checks them: [the current verifiers](docs/plans/v2.2-open-checkers.md#the-published-files).
Goals that v2.2 met and missed: [results](docs/plans/v2.2-results.md).

**Continuing development?** [Start here](START_HERE.md) for the current
release decision, the next engineering tasks and how to verify changes.

## Use it in an agent

The [deployment guide](docs/deployment-guide.md) covers installing (pre-built Linux binaries or
from source), installing and turning on the models (`verifier-v5-multilingual`, `verifier-deep-v1`,
and the local curator), choosing settings, connecting agents, backup and restore, updating, and
going back to a previous version. There are five ways to connect an agent:

- **Command line:** `agent-memory`, with `--format json` for scripts and other languages, and a
  [skill](skills/agent-memory/SKILL.md) that tells the agent when to use it. In a running project,
  try `agent-memory help quickstart`.
- **MCP:** `agent-memory mcp` where the CLI is installed (the server may be elsewhere), or the
  server's own `/mcp` address over HTTPS for agents that can't run the CLI (off by default).
- **Hooks:** `agent-memoryd setup --harness claude-code` or `codex`. They only save. The agent
  still has to ask for its memories.
- **Python or TypeScript:** [three small functions](docs/python-and-typescript.md) over the command
  line, to copy into your program.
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
also parts that **are not built yet**, for example Postgres as a second storage, an HTTP/JSON API for all
operations, and an identity that an agent forms from its own reflections. The
[persona milestones](docs/plans/persona/README.md) hold earlier designs, results and tests.

Licence: Apache-2.0 ([LICENSE](LICENSE)).
