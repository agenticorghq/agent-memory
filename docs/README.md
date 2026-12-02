# agent-memory specifications

agent-memory is long-term memory for AI agents: each named agent has its own memory, shared by all
of its instances and sub-agents; agents save and retrieve memories consciously, the host captures
what happens around them, and a background pipeline consolidates, appraises, links and slowly turns
memories into the agent's identity. It ships as a light CLI (`agent-memory`) and a server
(`agent-memoryd`), runs fully locally, and is consumed by Agentic Org through a port it owns.

Status: design, revised on 2026-12-02 (round 11: the 1M vector figures measured, binary codes in their own table, lexical search at 1M re-budgeted to 70 ms, and the first LongMemEval baseline with its two fixes, a floor for frequent terms and absent terms dropped; round 10: spikes S-6 and S-8 finish the storage and search design: centred binary codes for vector search, frequent lexical terms kept for scoring, lexical search at 1M re-budgeted, libSQL not adopted; round 9: spike S-7: power loss verified, durable commits off the CPU threads for many agents writing at once, honest fleet budgets, cheap migrations, the Postgres `schema_per_agent` ceiling; round 8: the Linux half of spike S-5: keystores, the token cache, the polkit password check, FIDO2 as the strong admin presence; round 7: the 43 findings from writing the first evaluation fixtures resolved; round 6: an HTTP/JSON API replaces gRPC, and the wire-protocol rules are folded into the IDL; round 5: spike results S-1, S-2 and S-3, SQLite now, Turso later). Start with the
[current decisions](REVIEW.md#current-decisions), then the architecture.

| Document | Covers |
| --- | --- |
| [REVIEW.md](REVIEW.md) | Decision ledger: current decisions at the top (design at a glance, Q1-Q12, RC status, ADR index, open items), round 11 record (real 1M figures and the LongMemEval baseline, RC-67 to RC-69, AM-ADR-70 to 72), round 10 record (S-6 and S-8 results, RC-65 and RC-66, AM-ADR-66 to 69), round 9 record (S-7 results, RC-60 to RC-64, AM-ADR-61 to 65), round 8 record (S-5 Linux results, RC-57 to RC-59, AM-ADR-58 to 60), round 7 record (fixture findings FX-01 to FX-43, RC-53 to RC-56, AM-ADR-52 to 57), round 6 record (HTTP/JSON API, browser sessions, protocol rules, RC-51 and RC-52, AM-ADR-49 to 51), round 5 record (spike results, RC-47 to RC-50, AM-ADR-44 to 48), round 4 record (owner decisions, RC-36 to RC-46, AM-ADR-35 to 43), round 3 record (independent review R3-01 to R3-43, RC-32 to RC-35, AM-ADR-31 to 34), round 2 record (new RCs, AM-ADR-13 to 30, new findings), first-round review as history |
| [REQ-01 requirements](requirements/req-01-agent-memory.md) | The "what", with `[RC-n]` markers |
| [Architecture](agent-memory-architecture.md) | Master specification: goals, non-goals, concepts, components, flows, concurrency, budgets, security, tenancy (one store per agent, no shared memory, people and privacy), builds, configuration |
| [Memory model](agent-memory-model.md) | Layers, memory records, document projections, appraisal and salience, consolidation ("sleep"), forgetting as accessibility, identity and core memories, human-to-agent translation, references |
| [Server and CLI](agent-memory-server-and-cli.md) | The two binaries, network-first listeners (TLS and the Unix socket), the AMP frame and its connection rules, TLS, the light CLI transport (spike S-1), the HTTP/JSON API (routes, status codes, Server-Sent Events), deployments, server lifecycle, offline spool, the embedding model's download and runtime, process budgets |
| [Wire protocol (AMP)](agent-memory-protocol.md) | The AMP frame byte by byte with Mermaid diagrams: packaging, preface and frame layout, frame kinds, a fully decoded example call, connection and call lifecycles, flows (Unix socket, TLS, token renewal, enrollment, admin presence, multiplexing, streams, offline spool, shutdown), acknowledgements, limits, protocol errors, and the gaps folded into the IDL in round 6 |
| [Access](agent-memory-access.md) | The two roles, agent identity files and resolution, `init`/`whoami`/`login`/`logout`, credentials (device keys and the Linux keystores, canonical proofs, tokens and their cache, enrollment, admin presence: the polkit password check and FIDO2 keys, host tokens, HTTP clients and browser sessions), the admin management API, the threat model |
| [Interfaces](agent-memory-interfaces.md) | Protobuf IDL and AMP-JSON, code generation (CLI, JSON Schemas, HTTP routes, OpenAPI, TypeScript types), roles and trust, errors with HTTP statuses, versioning, every operation (`remember`, `recall`, `about`, `relations`, `reflect`, `forget`, `capture`, rules, sources, ...), rendering and the memory fence, event stream, discoverability and primer, the admin management API, Agentic Org as an admin client, the full IDL |
| [Storage](agent-memory-storage.md) | Per-agent stores and the registry, the graph (node kinds, predicate registry, mentions, links, sources), storage port, the SQLite backend (one file per agent; Turso later behind the port), search at 1M memories (frequent terms scored in the core above a small-store floor, centred binary codes resident in the core and stored in their own table), Postgres layouts, DDL, hot queries and indexes, caches, agent lifecycle, migrations, export |
| [Recall](agent-memory-recall.md) | Entity resolution, recall pipeline and ranking, worked example, `about` an entity, `relations`, conflict check, rule and identity delivery, rendering, utility, epochs, structured queries |
| [Ingestion](agent-memory-ingestion.md) | Live write path (ack, stages, timings, back-pressure, failures, idempotency), capture, job queue, stage processors, extraction, reflection, document projections, validator, entity resolution, maintenance and sleep cycles, forgetting a person (pseudonymisation) |
| [Evaluation](agent-memory-evaluation.md) | Gate policy, harness, metrics, suites S1-S11 with subsets by phase, performance and fleet benchmarks, external datasets and the first LongMemEval-S retrieval baseline. The P1a traces themselves are in [`crates/agent-memory-testkit/fixtures/`](../crates/agent-memory-testkit/fixtures/README.md) |
| [Implementation plan](agent-memory-implementation-plan.md) | Crate and module layout, ports, engineering rules, spikes, phases P0, P1a, P1b, P2, P3a, P3b, P4 (MVP = P0 + P1a + P1b), Agentic Org increment, risks |
| [v2 UI vision](agent-memory-ui-v2.md) | The visual memory UI for v2 and what the v1 server exposes for it |

Reading order for implementers: architecture → memory model → server and CLI → wire protocol → access → interfaces →
storage → recall → ingestion → implementation plan → evaluation.

These Markdown files are the source of truth. The documents the first review replaced (the Google
Docs export of the master specification and parts 00-06, and the original REQ-01 text) are in the
git history of the **vgmello/agentic-org** repository (commits `5eafcbd54` and `794c28c12`), not in
this repository.
