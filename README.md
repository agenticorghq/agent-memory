# agent-memory

Long-term memory for AI agents: a local, lightweight memory service with a versioned JSON contract (CLI, stdio, socket and MCP transports) and swappable storage backends (SQLite by default; in-memory; Postgres + pgvector).

It runs standalone. Agentic Org and other hosts use it through its contract; it does not depend on any host.

Status: design. Start with [docs/README.md](docs/README.md); the architecture review and open decisions are in [docs/REVIEW.md](docs/REVIEW.md), and the build phases in [docs/agent-memory-implementation-plan.md](docs/agent-memory-implementation-plan.md).
