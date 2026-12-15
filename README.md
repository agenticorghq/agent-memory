# agent-memory

Long-term memory for AI agents. Each named agent has its own memory, shared by all of its running
instances and sub-agents: what it experienced, read and learned, the people and agents it works
with, its workspace and its work. Agents save and look things up with a few verbs (`remember`,
`recall`, `about`, `reflect`, `forget`); the host (or, standalone, harness hooks) records outcomes and feedback automatically; a
background pipeline consolidates, appraises and links memories, lets unused ones fade from recall
without losing them, and slowly forms the agent's identity under governance.

Two binaries: `agent-memory`, a light CLI for agents and people, and `agent-memoryd`, the server
with storage (SQLite by default, one file per agent; Postgres optional), a local
embedding model downloaded on demand and pinned by hash, and the background pipeline. It runs fully
locally and standalone, over TLS or a local socket, with an HTTP/JSON API on the same TLS port
for the browser UI, scripts and other languages. Each agent is named by a committed identity
file in its repository; an agent sees only its own memory and the admin manages everything. Hosts
such as Agentic Org are admin clients of its protobuf contract; it depends on no host.

## Use it in an agent

Start with the [persona quickstart](docs/persona-quickstart.md). Run the CLI and
Rust SDK against a disposable store, then check evidence, corrections, scoped
sessions and recovery after a restart. In a running project, try
`agent-memory help quickstart`.

The [specifications](docs/README.md), [current decisions](docs/REVIEW.md#current-decisions)
and [implementation plan](docs/agent-memory-implementation-plan.md) describe the broader
system. The [M13 release assessment](docs/plans/persona/m13-results.md)
keeps release on hold. M13 passed 139 of 176
[independent checks](docs/plans/persona/m13-independent.md),
one more than M12 on the same histories and below the threshold of 173.
The [host guide](docs/plans/persona/m10-m11-host.md)
explains how to check cited evidence, handle disagreements and distinguish
related observations from a verified event interval.
The [persona milestones](docs/plans/persona/README.md) cover the design,
earlier results and tests.

Licence: Apache-2.0 ([LICENSE](LICENSE)).
