# agent-memory specifications

agent-memory is long-term memory for AI agents: each named agent has its own memory, shared by all
of its instances and sub-agents; agents save and retrieve memories consciously, the host captures
what happens around them, and a background pipeline consolidates, appraises, links and slowly turns
memories into the agent's identity. It ships as a light CLI (`agent-memory`) and a server
(`agent-memoryd`), runs fully locally, and is consumed by Agentic Org through a port it owns.

Status: design, revised on 2026-12-02 (round 3: independent review). Start with the
[current decisions](REVIEW.md#current-decisions), then the architecture.

| Document | Covers |
| --- | --- |
| [REVIEW.md](REVIEW.md) | Decision ledger: current decisions at the top (design at a glance, Q1-Q12, RC status, ADR index, open items), round 3 record (independent review R3-01 to R3-43, RC-32 to RC-35, AM-ADR-31 to 34), round 2 record (new RCs, AM-ADR-13 to 30, new findings), first-round review as history |
| [REQ-01 requirements](requirements/req-01-agent-memory.md) | The "what", with `[RC-n]` markers |
| [Architecture](agent-memory-architecture.md) | Master specification: goals, non-goals, concepts, components, flows, concurrency, budgets, security, tenancy (one store per agent, no shared memory, people and privacy), builds, configuration |
| [Memory model](agent-memory-model.md) | Layers, memory records, document projections, appraisal and salience, consolidation ("sleep"), forgetting as accessibility, identity and core memories, human-to-agent translation, references |
| [Server and CLI](agent-memory-server-and-cli.md) | The two binaries, AMP frame and gRPC transports, host mode sockets, authentication (local principal authentication, configured agent ids), server lifecycle, offline spool, the embedding model, process budgets |
| [Interfaces](agent-memory-interfaces.md) | Protobuf IDL and AMP-JSON, callers and trust, errors, versioning, every operation (`remember`, `recall`, `about`, `relations`, `reflect`, `forget`, `capture`, rules, sources, ...), rendering and the memory fence, event stream, discoverability and primer, Agentic Org integration, the full IDL |
| [Storage](agent-memory-storage.md) | Per-agent stores and the registry, the graph (node kinds, predicate registry, mentions, links, sources), storage port, SQLite file per agent, Postgres layouts, DDL, hot queries and indexes, caches, agent lifecycle, migrations, export |
| [Recall](agent-memory-recall.md) | Entity resolution, recall pipeline and ranking, worked example, `about` an entity, `relations`, conflict check, rule and identity delivery, rendering, utility, epochs, structured queries |
| [Ingestion](agent-memory-ingestion.md) | Live write path (ack, stages, timings, back-pressure, failures, idempotency), capture, job queue, stage processors, extraction, reflection, document projections, validator, entity resolution, maintenance and sleep cycles |
| [Evaluation](agent-memory-evaluation.md) | Gate policy, harness, metrics, suites S1-S11 with subsets by phase, performance and fleet benchmarks, external datasets |
| [Implementation plan](agent-memory-implementation-plan.md) | Crate and module layout, ports, engineering rules, spikes, phases P0, P1a, P1b, P2, P3a, P3b, P4 (MVP = P0 + P1a + P1b), Agentic Org increment, risks |
| [v2 UI vision](agent-memory-ui-v2.md) | The visual memory UI for v2 and what the v1 server exposes for it |

Reading order for implementers: architecture → memory model → server and CLI → interfaces →
storage → recall → ingestion → implementation plan → evaluation.

These Markdown files are the source of truth. The documents the first review replaced (the Google
Docs export of the master specification and parts 00-06, and the original REQ-01 text) are in the
git history of the **vgmello/agentic-org** repository (commits `5eafcbd54` and `794c28c12`), not in
this repository.
