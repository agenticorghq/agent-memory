# agent-memory specifications

agent-memory is a local-first, long-term memory service for AI agents: one executable plus Rust
libraries, fully standalone, consumed by Agentic Org through a port and an out-of-process adapter.

Status: revised by the architecture review of 2026-12-02 and ready for implementation planning.
Start with [REVIEW.md](REVIEW.md) for what changed and why, then the architecture.

| Document | Covers |
| --- | --- |
| [REVIEW.md](REVIEW.md) | Findings ledger, requirement change proposals, decisions (ADR style), open questions for the owner, disposition of the earlier documents |
| [REQ-01 requirements](requirements/req-01-agent-memory-and-epistemic-storage-kernel.md) | The "what", amended with `[RC-n]` markers |
| [Architecture](agent-memory-architecture.md) | Master specification: scope and non-goals, concepts, components, flows, concurrency, budgets, security, tenancy, lightweight builds, configuration |
| [Interfaces](agent-memory-interfaces.md) | The operation contract (AMP), error model, versioning, transports (library, CLI, stdio, socket, MCP), agent discoverability, Agentic Org port and adapter |
| [Storage](agent-memory-storage.md) | Storage port (traits), SQLite / Postgres / memory backends, capability matrix, DDL, migrations, export and import |
| [Recall](agent-memory-recall.md) | Recall pipeline and ranking, conflict check, rule delivery, rendering and budgets, utility model, epochs, structured and temporal queries |
| [Ingestion](agent-memory-ingestion.md) | Redaction, episodes, queue and leases, extraction protocol, prompt and schema, validator, entity resolution, staging, manifests, maintenance |
| [Evaluation](agent-memory-evaluation.md) | Gate policy, harness, metrics, deterministic suites, performance benchmarks, external datasets |
| [Implementation plan](agent-memory-implementation-plan.md) | Repository and crate layout, module map, port signatures, engineering rules, phases P0-P4 with acceptance tests, Agentic Org increment, risks |

Reading order for implementers: architecture → interfaces → storage → recall → ingestion →
implementation plan → evaluation.

These Markdown files are now the source of truth. The earlier Google Docs exports (master
specification and parts 00-06) were superseded and removed; they remain in git history at commit
`5eafcbd54`.
