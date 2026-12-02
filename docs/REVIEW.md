# agent-memory: review and decision ledger

This file is the single decision ledger. Read it top down:

1. [Current decisions](#current-decisions): what holds now, in one place.
2. [Round 3](#round-3-2026-12-02-independent-review): the independent review of the round-2
   design (43 findings, R3-01 to R3-43) and how each was resolved.
3. [Round 2](#round-2-2026-12-02-owner-direction): the owner's new direction, the requirement
   changes and decisions it produced, and the findings and risks it introduced. Round-2 decisions
   amended in round 3 carry a "Round 3" note.
4. [History: first-round review](#history-first-round-review): the first review's ledger, kept
   intact as history. Where it and the current decisions differ, the current decisions win.

## Current decisions

### Design at a glance

| Topic | Decision | Owner |
| --- | --- | --- |
| Unit of memory | One store per named agent (`agent_id`: an Agentic Org member hired through HR, or a standalone name configured per harness; no shared default id). Instances and sub-agents share it and act as one individual; sessions separate only working memory and provenance. Repositories, projects, teams, people and other agents are entities in the agent's graph, not scopes | AM-ADR-25, [architecture §10](agent-memory-architecture.md#10-tenancy-one-store-per-agent) |
| Sharing between agents | None. Documents are the shared medium; each agent keeps its own projection (at `agent` trust; `system` only for verbatim quotes of hash-verified text; never enough for core memories alone). What others said is the agent's own episodic memory. Rules are per agent; a principal applies one rule to many agents by stable key | AM-ADR-26 |
| Binaries | `agent-memory`: light CLI for agents and people (≤ 3 MB, no database, no model, no async runtime). `agent-memoryd`: server (storage, model, pipeline, admin) | AM-ADR-13, [server and CLI](agent-memory-server-and-cli.md) |
| Contract | Protobuf service `agentmemory.v1.AgentMemory` is the single source of truth; AMP-JSON (generated) for agents; JSON Schemas, CLI grammar, help and MCP tools generated | AM-ADR-14, [interfaces §1-§3](agent-memory-interfaces.md#1-decision) |
| Transports | AMP frame (4-byte length + protobuf) over a Unix socket, blocking: the local socket, or in host mode a host-only socket and an optional token-only agent socket; gRPC over TLS or a Unix socket for remote clients and the v2 UI (P3b); MCP bridge | AM-ADR-15, AM-ADR-32 |
| Async runtime | None in the core or the light CLI; `tokio` only in the optional gRPC edge | AM-ADR-16 |
| Server lifecycle | Foreground `serve`, user service with socket activation (launchd, systemd), or host supervision; the CLI never starts a server; offline only on a missing or refused socket (once connected, the CLI waits ≤ 2 s for the server); offline writes are spooled durably (ingested in local mode only) | AM-ADR-17 |
| Local trust | Principal operations in local mode need OS user authentication (macOS LocalAuthentication, polkit, or a different-uid helper); without it they are recorded `principal_unverified` (never outranking verified rules, never satisfying identity gates). Local mode does not protect against a hostile same-user agent; host mode does, given the host's sandbox | AM-ADR-31, [server and CLI §5](agent-memory-server-and-cli.md#5-authentication-and-caller-binding) |
| Embedding model | `granite-embedding-97m-multilingual-r2` (Apache-2.0, 97M parameters, 384 dimensions, multilingual and code) on `candle`, CPU only; shipped next to the server, pinned by hash in the binary; re-embedding on model change; lexical + graph only as a degraded fallback. Spike S-2 confirms or falls back | AM-ADR-18, [server and CLI §9](agent-memory-server-and-cli.md#9-embedding-model) |
| Write path | Ack at intake: durable and lexically searchable, ≤ 5 ms server side on Linux (≤ 15 ms on macOS), ≤ 10 / 20 ms end to end; background transactions ≤ 5 ms while foreground work waits; then `received → encoded (≤ 1 s) → appraised (≤ 1 s) → linked (≤ 5 s) → consolidated (≤ 10 s)` p95 at nominal load; back-pressure, rate limits per agent and session, idempotency keys. Read side effects are fire-and-forget, droppable lane writes | AM-ADR-19, AM-ADR-33, [ingestion §3](agent-memory-ingestion.md#3-live-write-path) |
| Memory layers | Intake, working memory, short-term store (hot tier), consolidation ("sleep"), long-term episodic, semantic and procedural, rules, core identity, archive | [model §2](agent-memory-model.md#2-layers) |
| Salience | Appraisal channels (feedback, outcome, stakes, surprise, tag, goal, repetition, social, novelty, self-report) combined by noisy-OR; objective outcomes and people's feedback outweigh harness-hook observations, which outweigh self-report (calibrated per agent); caps against inflation; valence-symmetric; derived labels joy, sadness, fear, anger, disgust, surprise | AM-ADR-20, [model §4](agent-memory-model.md#4-appraisal-and-salience) |
| Forgetting | ACT-R base-level activation with salience-modulated decay `d = 0.5 · (1 − 0.6 · S)`; only real use strengthens; hot, warm, cold tiers; content immutable (no reconsolidation) | AM-ADR-21, [model §6](agent-memory-model.md#6-forgetting-as-accessibility) |
| Identity | Core memories in six facets; self-model (≤ 1,200 tokens) in context after the rules; promotion gates (evidence that projections, hook observations and unverified principals cannot satisfy alone; lineage without external content; rules; rate; verified-principal approval for values and purpose; probation); audit log, explain, exact revert; drift ≤ max(2, ⌊0.2 × core set size⌋) non-principal changes per week | AM-ADR-22, [model §8](agent-memory-model.md#8-identity-and-core-memories) |
| Agent verbs | `remember`, `recall`, `about`, `reflect`, `forget`, plus `check`, `context`, `relations`, `note`, `watch`; a primer of 977 bytes; host `capture` of episodes, outcomes and feedback, and local capture through Claude Code and Codex hooks | AM-ADR-23, [interfaces §7-§8](agent-memory-interfaces.md#7-operation-catalogue) |
| Rendering | Every retrieved memory text except rules is inside one `<<<MEMORY … MEMORY>>>` fence marked as data, not instructions, in every render | AM-ADR-34, [interfaces §9](agent-memory-interfaces.md#9-rendering-and-token-budgets) |
| Contract completeness | The full IDL is in [interfaces §14](agent-memory-interfaces.md#14-full-idl-agentmemoryv1): one `Outcome` enum, explicit 2,000-byte gist threshold, every operation with `XInput`/`XOutput` | AM-ADR-14 |
| Graph | A property graph inside each agent store: entity nodes (16 kinds), claim edges (memories with triples), mention edges, memory links, source anchors; a predicate registry; traversal in the core over covering indexes; no graph database. `check` walks have no per-node cap; a truncated walk answers `unknown`, never `clear`. People and agents merge only on identity or principal confirmation | AM-ADR-29, [storage §3](agent-memory-storage.md#3-the-graph) |
| Entity retrieval | `about <entity>` (profile, rules, facts, relations, relationship, salient episodes, sources, timeline; ambiguity returns candidates; as-of; paginated) and `relations` (direction, predicates, depth ≤ 2). People are first-class, linked to host identities, with personal-memory restrictions and erasure by person | AM-ADR-29, [recall §5](agent-memory-recall.md#5-about-an-entity) |
| SQLite layout | One file per agent plus `registry.db`; LRU of open stores; one writer lane per agent with group commit; lazy per-agent migrations | AM-ADR-27, [storage §7](agent-memory-storage.md#7-sqlite-backend-default) |
| Postgres layout | `schema_per_agent` by default up to 1,000 agents per database (~185 relations each); `shared` (`agent_rid`, forced RLS for a non-owner role, optional hash partitions) for larger fleets; one writer per agent across servers by advisory lock; database-per-agent rejected; online migration per agent through the export stream; spike S-PG sets the threshold | AM-ADR-28, [storage §8](agent-memory-storage.md#8-postgres-backend) |
| Scale | ≥ 1M memories and ≥ 100k entities per agent; thousands of agents per server; every hot query (H1-H32) has a named index checked by plan tests | [storage §10](agent-memory-storage.md#10-hot-queries-and-indexes) |
| v2 UI | Not built in v1. v1 exposes stable ids, appraisal fields, stage and tier, an event outbox covering every state change (subscription in P3b) and graph queries | AM-ADR-24, [UI vision](agent-memory-ui-v2.md) |
| Agentic Org | The office supervises `agent-memoryd` in host mode (host socket and token in a private directory its agent sandbox denies); agents use `agent-os memory`; capture hooks; one store per hired agent created at hire | AM-ADR-30, AM-ADR-32, [interfaces §12](agent-memory-interfaces.md#12-agentic-org-integration) |
| Repository and licence | `agenticorghq/agent-memory`, Apache-2.0 | Q1, AM-ADR-11 |
| MVP | P0 + P1a + P1b: live agent memory on one machine (dogfooding from the P1a exit); every suite has a subset per phase | [implementation plan §4](agent-memory-implementation-plan.md#4-phases) |

### Owner questions Q1-Q12: decided

The owner asked for the recommended practice on each; Q5 was overridden.

| # | Question | Decision |
| --- | --- | --- |
| Q1 | Repository and licence | Separate repository, done: `agenticorghq/agent-memory`; licence Apache-2.0 (the repository's `LICENSE`) |
| Q2 | Ship in Agentic Org release packages? | Yes: `agent-memoryd` with the model data (a hard dependency) as an optional plugin package located by configuration. Agentic Org agents use `agent-os memory`, so the light CLI is not needed there. Recording the decision under Agentic Org's doc-7 is that repository's task |
| Q3 | RC-3 (agents write facts with `agent` trust) | Accepted |
| Q4 | RC-14 (extracted rules need a person's confirmation), `auto_confirm_from_principal = false` | Accepted; extended: rules from a document the host marks authoritative are adopted only with a verbatim quote of hash-verified text and the host's `adopt` policy |
| Q5 | Embeddings in the default build | **Overridden by the owner**: a local embedding model is required and part of the default server build (AM-ADR-18) |
| Q6 | Store location, backup, replication | `<office durable dir>/private/agent-memory/` (one file per agent); included in office backups; no replication between offices in v1 (an agent moves by export and import) |
| Q7 | `memory.required` default | `false` while dogfooding, `true` once stable |
| Q8 | Extraction provider and budget | A small, inexpensive model chosen by the office, with its own budget line; it also runs projection and reflection jobs |
| Q9 | Processes vs memory rules | Kept separate: processes and standards stay documents (agents form projections); rules are atomic constraints applied per agent |
| Q10 | Retention and privacy | 90-day transcript retention; `forget --person` across every agent store; legal review before external customers |
| Q11 | Postgres priority | P4 unless a shared deployment is scheduled |
| Q12 | External benchmarks | Run internally first; publish after baselines |

### Requirement changes: status

| RC | Status |
| --- | --- |
| RC-1 Memory system only | Accepted |
| RC-2 Trust from the transport | Accepted; extended to session tokens, mTLS and bearer tokens (RC-20) |
| RC-3 Authority and trust independent | Accepted |
| RC-4 Delivery and checks, not obedience | Accepted |
| RC-5 Measured budgets | Accepted; re-cut per agent store and fleet (RC-29) |
| RC-6 Durable, immediately searchable intake | Accepted; amended by RC-22 (acknowledge, then consolidate in the background) |
| RC-7 Structured queries | Accepted; extended by RC-30 |
| RC-8 Embeddings optional | **Changed by RC-19**: a local model is required in the default build; space identity and atomic re-embedding kept |
| RC-9 Storage port, SQLite, memory, Postgres | Accepted; amended by RC-29 (per-agent layouts) |
| RC-10 JSON catalogue and transports | **Changed by RC-17 and RC-18**: two binaries, protobuf IDL, frame and gRPC transports |
| RC-11 Per-bank epochs | Accepted as per-agent epochs |
| RC-12 Banks and views, approved promotion | **Replaced by RC-27 and RC-28**: no banks, no views, no promotion between scopes |
| RC-13 24 h staging TTL | Accepted |
| RC-14 Extracted rules are proposals | Accepted (see Q4) |
| RC-15 Deterministic suites | Accepted; extended by RC-31 |
| RC-16 Scene clustering deferred | Accepted |
| RC-17 to RC-31 | Accepted (round 2, below) |
| RC-32 to RC-35 | Accepted (round 3, below) |

### Decision index (AM-ADR)

| ADR | Title | Status |
| --- | --- | --- |
| 01 | Memory system, not agent runtime | Accepted |
| 02 | One operation catalogue; transports wrap it | Amended by 14 (protobuf replaces JSON Schema as the source) |
| 03 | Agentic Org over `serve --stdio` per office | Superseded by 30 |
| 04 | Storage port with primitives; fusion in the core | Amended by 25 and 27 (one agent store per call instead of bank sets) |
| 05 | Trust from the caller; named enums | Accepted; extended by 31 (local principal authentication) |
| 06 | Bi-temporal supersede vs retract | Accepted |
| 07 | Embeddings optional, installed explicitly | Superseded by 18 |
| 08 | Extraction outside the engine (claim and submit) | Accepted; generalized to projection and reflection jobs |
| 09 | No async runtime in the core; one writer thread per process | Amended by 16 (`tokio` at the gRPC edge only) and 27 (one writer lane per agent store replaces the single writer thread) |
| 10 | Episodes durable and searchable on commit (the removed `retain` verb; episodes now arrive through `capture`) | Amended by 19 and 33 |
| 11 | Separate repository | Accepted; the nested-workspace interim option is dropped |
| 12 | Structured queries over intent routing | Accepted |
| 13-30 | Round 2 | Accepted ([below](#new-decisions-am-adr-13-to-30)); 15, 17, 18, 20, 22 and 25-30 amended in round 3 (notes inline) |
| 31-34 | Round 3 | Accepted ([below](#new-decisions-am-adr-31-to-34)) |

### Spikes and questions that still need the owner

| Item | When | What the owner decides |
| --- | --- | --- |
| S-1 light CLI transport, S-2 embedding model and runtime, S-3 SQLite features, per-file costs and hop cost, S-4 socket activation, S-5 local principal authentication | P0 | Only if a budget is missed: re-budget or choose the documented fallback |
| S-PG Postgres `schema_per_agent` threshold | P4 (or when Postgres is pulled forward) | Confirm or move the 1,000-agent default |
| OQ-1 Model data size (~200 MB) as a hard dependency of the server package and of Agentic Org's plugin package | Before the first release | Accept (there is no model-less server package; the lean build is never distributed) |
| OQ-2 Identity approval in Agentic Org: principal approval for values and purpose only (default), or for every facet | P3b | Policy default |
| OQ-3 Who may read an agent's memory in Agentic Org: the agent, its owner, manager and team lead (default) | P3a | Confirm or narrow |
| OQ-4 Retention of agent memories about people beyond raw transcripts (default: kept until forgotten) | Before external customers | With legal review (Q10) |

## Round 3 (2026-12-02): independent review

An independent reviewer read the round-2 doc set and reported 43 findings; the lead spot-checked
several and set the judgment calls. All 43 are resolved in the specs; the ledger below records each.

### Lead decisions applied

- **R3-01** Local principal operations need OS user authentication; otherwise `principal_unverified`;
  local mode is stated as no protection against a hostile same-user agent; S10 and I-7 scoped to
  host and token modes; local agents use only their configured agent id.
- **R3-02** Host mode disables local mode, uses a host-only socket (token, private directory) and a
  token-only agent socket, and does not ingest the spool.
- **R3-03** Projections capped at `agent` trust; `system` only with a verified verbatim quote;
  `principal` only for rules passing the quote check; never enough for core gates alone.
- **R3-04** `check` has no per-node cap; a hit bound answers `unknown` with `check_truncated`.
- **R3-05** Fail fast only on a missing or refused socket; wait up to 2 s for `HelloOk` once connected.
- **R3-06, R3-27** P1 split into P1a and P1b; suites split into phase subsets; no staging in P1;
  `U = 1.0` until the utility model lands; the stdio host-child transport dropped.
- **R3-07** Read side effects are fire-and-forget, coalesced, lowest-priority lane writes.
- **R3-08** Local `capture` at `agent` trust with source `hook`; Claude Code and Codex hooks documented.
- **R3-09** No shared default agent id. Others as the reviewer proposed or better (below).

### New requirement changes RC-32 to RC-35

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-32 | Local mode: terminal confirmation for principal operations; host mode trusted any same-uid peer with the host token readable | OS user authentication or `principal_unverified`; local mode not a boundary against hostile same-user agents; host mode: host-only socket and token in a sandbox-denied directory, token-only agent socket, no local mode, no spool | R3-01, R3-02 |
| RC-33 | Capture required a host | Standalone capture through harness hooks at `agent` trust, source `hook`, weighted between self-report and host outcomes | R3-08 |
| RC-34 | Authoritative projections carried the source's trust | Projected memories capped at `agent` (verbatim-quote exceptions); never satisfy core gates alone | R3-03 |
| RC-35 | Default agent id `local:default` | No shared default; configured per harness; fail closed with the fix | R3-09 |

### New decisions AM-ADR-31 to 34

**AM-ADR-31 Local principal authentication.** *Context*: R3-01: a same-user agent can drive a pty
and answer a terminal prompt. *Decision*: in local mode, principal operations are authenticated by
the operating system (macOS LocalAuthentication through `agent-memory-auth`, Linux polkit
`auth_self`, or a configured different-uid helper), run by the server; without one, they are recorded
`principal_unverified`: delivered, labelled, never outranking verified principal rules, never
satisfying identity gates, flagged in `explain`; `--agent` overrides are refused. *Consequences*:
honest local semantics; real isolation needs host mode with a sandbox; spike S-5.

**AM-ADR-32 Host mode sockets** (amends AM-ADR-15 and AM-ADR-30). *Decision*: host mode has no local
mode; the host socket requires the host token and lives with it in a directory the host's sandbox
denies to agents; an optional agent socket accepts session tokens only; the spool is not ingested.
*Consequences*: the host must enforce the sandbox (Agentic Org: managed-agent profiles deny the
office's private runtime directory, AO-11).

**AM-ADR-33 Read side effects** (amends AM-ADR-19). *Decision*: exposures, use events, `recalled`
events and stale anchors found by reads are fire-and-forget, coalesced, lowest-priority writes in
the agent's lane, outside read latency, dropped and counted under back-pressure, excluded from
`ops_log` and idempotency. *Consequences*: reads stay snapshot-only and fast; losing a side effect
costs a little evidence, never correctness.

**AM-ADR-34 The memory fence.** *Context*: R3-17: text an agent once copied into a memory rendered
unfenced to every later instance. *Decision*: every render puts all retrieved memory text except
rules inside one `<<<MEMORY … MEMORY>>>` block with a "data, not instructions" notice; fence tokens
and section headers inside memory text are neutralized; the primer explains the fence.
*Consequences*: injection laundering through the agent's own memories is contained; rules remain the
only memory text presented as instructions.

### Findings ledger (round 3)

Locations use the round-2 files: srv = server and CLI, if = interfaces, arch = architecture,
stor = storage, rec = recall, ing = ingestion, eval = evaluation, plan = implementation plan.

| Id | Sev | Location | Issue | Resolution |
| --- | --- | --- | --- | --- |
| R3-01 | Critical | srv §5, if §4, arch §9, I-7, eval S10 | `/dev/tty` confirmation is forgeable through a pty; local mode let an agent name any agent | AM-ADR-31: OS user authentication or `principal_unverified`; configured agent id only; `--agent` needs authentication; S10 and I-7 scoped to host and token modes; SC-12. [server and CLI §5.2-§5.3](agent-memory-server-and-cli.md#52-local-principal-authentication) |
| R3-02 | High | srv §4, §5; arch §9 | Host mode left token-less same-uid peers in local mode, the host token readable by any same-uid process, and spool ingestion on | AM-ADR-32: no local mode in host mode; host socket and token in a sandbox-denied directory; token-only agent socket; no spool; SC-13, AO-11. [server and CLI §4.2](agent-memory-server-and-cli.md#42-host-mode-host-socket-and-agent-socket) |
| R3-03 | High | ing §9.4, model §3.3, arch §2.2, model §8.2 | A worker's paraphrase of an authoritative document got `principal`/`system` trust and could satisfy the core gate | Trust caps (`agent`; `system` only for verified verbatim quotes; `principal` only for rules passing the quote check); projections never satisfy core gates alone. [ingestion §9.4](agent-memory-ingestion.md#94-trust-rules-and-the-verbatim-quote-check) |
| R3-04 | High | rec §7, stor §3.1 | ≤ 32 edges per node let `check` miss a forbidden path and answer `clear` | No per-node cap for `check`; any bound hit → `unknown` + `check_truncated`; high-fan-out fixture in S2. [recall §7](agent-memory-recall.md#7-conflict-check) |
| R3-05 | High | srv §7 | 50 ms including `hello` failed the first read after an idle exit | Offline only on a missing or refused socket; ≤ 2 s wait for `HelloOk`; SC-6. [server and CLI §7](agent-memory-server-and-cli.md#7-offline-behaviour) |
| R3-06 | High | plan §4, eval S2/S11, if §8.1 | P1 acceptance depended on P2 features (adoption, fuzzy, projections, staging, U) | P1a/P1b re-cut with phase subsets for every suite; no staging in P1; `U = 1.0` until P2; examples fixed. [plan §4](agent-memory-implementation-plan.md#4-phases), [evaluation §4.1](agent-memory-evaluation.md#41-suite-subsets-by-phase) |
| R3-07 | High | if §7, rec §1, model §6.1, stor §5 | Read side-effect writes unspecified | AM-ADR-33. [ingestion §3.8](agent-memory-ingestion.md#38-side-effects-of-reads) |
| R3-08 | High | if §7, srv §5 | Standalone hosts could not capture | Local `capture` with source `hook`; Claude Code and Codex hooks; versioned adapters; hook factor 0.7. [interfaces §8.12](agent-memory-interfaces.md#812-capture) |
| R3-09 | Medium | arch §12, stor §12.1 | Default agent id `local:default` shared by harnesses | No default; configured per harness; fail closed with the fix. [server and CLI §5.3](agent-memory-server-and-cli.md#53-agent-identity-in-local-mode) |
| R3-10 | Medium | ing §5, stor `jobs_once` | Coalescing into a leased job lost updates; snapshot results applied blindly | Coalesce only into ready jobs; `row_version` check before applying. [ingestion §5](agent-memory-ingestion.md#5-job-queue-and-leases) |
| R3-11 | Medium | stor §7.3, ing §3.3, arch §8 | 200 ms background batches vs a 5 ms ack; macOS `F_FULLFSYNC` | Per-platform ack budgets; background transactions ≤ 5 ms (Linux) / 10 ms (macOS) while foreground waits; background commits `NORMAL`. [storage §7.3](agent-memory-storage.md#73-writer-lanes-batching-and-group-commit) |
| R3-12 | Medium | ing §3.5, stor §7.3 | 20/s rate limit vs ≥ 2,000 acks/s target | Limits are runaway protection; the capacity bench raises them; stated in both |
| R3-13 | Medium | rec §3.1, stor §10 | Filter-before-LIMIT lexical at 1M; `--deep` scanned 1.5 GB unbudgeted | Oversampled FTS top-N then filter (H16); cold binary codes for `--deep` (H32) with budgets. [storage §10](agent-memory-storage.md#10-hot-queries-and-indexes) |
| R3-14 | Medium | stor §5, §7.4 | Bound parameters bypass partial indexes; as-of cannot see later-retired rows | Literal-predicate rule and separate query shapes; as-of = valid time with current belief; belief-as-of is an audit query |
| R3-15 | Medium | stor §7.4 | Foreign keys blocked purge and `forget --person`; identity log vs erasure | Delete actions declared on every key; identity-log entries keep ids with `[erased]` reasons; deletion conformance test |
| R3-16 | Medium | if §5, §8 | Contradictory enums and limits; undefined `about.appraisal`; no kind for lessons | Full IDL ([interfaces §14](agent-memory-interfaces.md#14-full-idl-agentmemoryv1)): one `Outcome`, optional `kind` with a default, explicit gist threshold, kind `procedure`, appraisal section; I-14 |
| R3-17 | Medium | if §9 | Only external memories fenced; laundering through the agent's own memories | AM-ADR-34; primer updated; I-13. [interfaces §9](agent-memory-interfaces.md#9-rendering-and-token-budgets) |
| R3-18 | Medium | if §8.9, stor §7.4, ing §9.4 | `rule apply` "principal / system" vs the DDL; source rule keys over 128 bytes | Principal only; hashed source rule keys (≤ 46 bytes) |
| R3-19 | Medium | stor §8 | RLS bypassed by the table owner; no single writer across servers; unrealistic shared vector path | `FORCE ROW LEVEL SECURITY` and a non-owner role; `pg_advisory_xact_lock` per agent; shared vector path unbudgeted until measured |
| R3-20 | Medium | if §10 | No events for status transitions, epochs, proposed rules, note commits | `status_changed`, `epoch_bumped`, `rule_proposed`, `note_committed` |
| R3-21 | Medium | model §8.3, eval S9 | Weekly Jaccard ≤ 0.2 fails small core sets; budget demotions counted | Count of non-principal changes ≤ max(2, ⌊0.2 × size⌋), budget demotions excluded |
| R3-22 | Medium | ing §11 | People auto-merged on similar names | Person and agent merges only on identity or principal confirmation (`entity merge`, `review`) |
| R3-23 | Medium | stor §7.4, if §8.10 | One staged text per section: instances clobbered each other | Per-session deltas (`note_deltas`); commit applies only the caller's; `if_etag` |
| R3-24 | Medium | model §4.3, srv §10 | Calibration keyed by an agent-supplied model label | Per agent; model label honoured only when host-asserted |
| R3-25 | Medium | arch §11, plan §3, srv §9.2 | "No regex" vs `tokenizers`; `forbid(unsafe)` vs the weights mmap | Documented exceptions confined to `agent-memory-embed`; unsafe allow-list |
| R3-26 | Medium | REVIEW OQ-1, plan §7 | Separate model package or lean default would undermine the required model | Model is a hard dependency; lean build never default or distributed; OQ-1 open for the size |
| R3-27 | Medium | plan §4, srv §4.2 | P1 too large; stdio host-child transport unused | P1a/P1b (R3-06); stdio dropped |
| R3-28 | Low | arch §10.3 | "One of two ways" listed three | Fixed |
| R3-29 | Low | arch §2.1, model §2, §6.2, §5; ing §3.3 | Hot tier defined three ways; sleep trigger per server vs per agent | One definition (model §6.2); sleep per agent store |
| R3-30 | Low | stor §10, REVIEW, srv §7, arch §2, if examples | Q-number and `s-` prefix collisions; reused example refs | Hot queries H1-H32; spool ids `sp-`; example refs unique |
| R3-31 | Low | arch §4, §12; model §10 | Stale suite ranges | S1-S11; S3, S6-S9 |
| R3-32 | Low | if §11 | Primer 1,045 bytes, over the 1 KiB gate | Rewritten (977 bytes) |
| R3-33 | Low | rec §4 | Worked example contradicted its arithmetic | Graph ranks corrected, fusion recomputed, tie-break explained |
| R3-34 | Low | stor §7.4 | `memory_vectors` `WITHOUT ROWID` with 1.5 KB rows | Rowid table with a unique key and a binary code column |
| R3-35 | Low | stor §7.4, ing §3.7 | Idempotency keys unique forever; `mentions.current` stale after clock expiry; exposures need a trajectory | Keys cleared after 24 h; readers re-check validity and purge flips `current`; exposures keyed by trajectory or session |
| R3-36 | Low | rec §3.2 | A helpful rating lowered `U` below an unrated 1.0 | `U` normalized by the prior: continuous, helpful ≈ 1.07 |
| R3-37 | Low | rec §12 | Every lesson suspect until the P4 auditor | Auto-restore on helpful use in the new epoch |
| R3-38 | Low | if §4, §12 | "Exactly one agent store" vs fan-out operations; Agentic Org rows without a 1:1 operation; `invoke` JSON vs a JSON-free adapter | Fan-out operations listed and marked; `review` operation; `agent detach\|attach`; `search` = `admin search`; `invoke` forwards `json_request` text serialized by Agentic Org |
| R3-39 | Low | various | Naming drift | Space-separated operation names; registry layouts `schema_per_agent`/`shared`; P3a/P3b; requirements file renamed `req-01-agent-memory.md`; history link labels updated; ADR-09 and ADR-10 index entries corrected |
| R3-40 | Low | arch §13, plan §4, eval §4 | Context kit still on the roadmap | Removed; prompt management is a non-goal |
| R3-41 | Low | stor §11, srv §2 | Query-embedding cache shared across agents (timing side channel); one-shot ops without `serve.lock` | Cache per agent store; one-shot takes `serve.lock` or forwards to the server |
| R3-42 | Low | stor §8 | Custom predicates vs read-only `am_shared`; HNSW "hot set" without a column | Built-ins in `am_shared`, custom per agent (union); `memory_vectors.hot` with a partial HNSW |
| R3-43 | Low | stor §3.1 | Hop cost stated as fact | Marked as a target, measured by S-3 and the bench |

### Document changes (round 3)

| File | Change |
| --- | --- |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | Rewritten: host mode sockets, local principal authentication, configured agent ids, offline timing, model as hard dependency, exceptions, SC-12, SC-13; stdio removed |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | Rewritten: full IDL (§14), unified enums, fan-out operations, fence, hook capture, per-session notes, new events, `review` and `entity merge`, phases P1a/P1b, I-13 to I-15 |
| [agent-memory-storage.md](agent-memory-storage.md) | Foreign-key actions, `note_deltas`, `row_version`, `principal_verified`, rowid vectors and cold codes, hot queries H1-H32 with oversampling and literal predicates, per-platform budgets, Postgres RLS and cross-server writer, caches per agent |
| [agent-memory-recall.md](agent-memory-recall.md) | Read side effects, `check` without per-node cap, fuzzy rules for people, fence in rendering, normalized `U`, epoch auto-restore, worked example corrected, appraisal section |
| [agent-memory-ingestion.md](agent-memory-ingestion.md) | Side effects of reads (§3.8), job coalescing, hook capture, projection trust caps, person merges, per-agent sleep, purge details |
| [agent-memory-model.md](agent-memory-model.md) | Hook factor, per-agent calibration, gist threshold, projection trust, hot-tier definition, identity gates and drift metric |
| [agent-memory-architecture.md](agent-memory-architecture.md), [agent-memory-evaluation.md](agent-memory-evaluation.md), [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [agent-memory-ui-v2.md](agent-memory-ui-v2.md) | Matching changes; suite subsets by phase; P1a/P1b; spike S-5; context kit removed |
| [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md) | Renamed from `req-01-agent-memory-and-epistemic-storage-kernel.md`; RC-32 to RC-35 |

## Round 2 (2026-12-02): owner direction

### Inputs

The owner's direction for this revision: (B1) a light agent CLI and a heavy server; (B2) agents
manage their own memory consciously, plus automatic capture; (B3) human-like encoding where
"emotional" impact drives detail and permanence; (B4) memory shapes behaviour, identity and meaning;
(B5) layers and a live pipeline with millisecond acknowledgement and background consolidation; (B6)
a v2 UI with v1 exposures. During the revision the owner added: make the graph and retrieval about
an entity explicit; make the agent the unit of memory with one store per agent; choose Postgres
layouts with cheap per-agent isolation; and remove every form of shared memory between agents in
favour of documents and per-agent projections.

### Loose ends from the first round, closed

- The first round cited commits `794c28c12` and `5eafcbd54` as the location of the original
  documents. Both are in the **vgmello/agentic-org** repository, not this one; every citation now
  says so.
- Q1-Q12 decided (above); RC-1 to RC-16 accepted, with RC-8, RC-10 and RC-12 changed by later RCs.
- AM-ADR-11: the "excluded nested workspace" interim option is dropped.
- Q5 overridden: a local embedding model in the default build (AM-ADR-18).

### New requirement changes RC-17 to RC-31

Applied to [REQ-01](requirements/req-01-agent-memory.md) with `[RC-n]`
markers.

| Id | Requirement before | Now | Reason |
| --- | --- | --- | --- |
| RC-17 | One executable | Two binaries: light CLI `agent-memory`, server `agent-memoryd` | B1 |
| RC-18 | JSON Schema catalogue; stdio and socket JSON lines | Protobuf IDL as the single source; AMP-JSON; frame and gRPC transports; JSON lines retired | B1; one IDL for CLI, hosts, remote clients and the UI |
| RC-19 | Embeddings optional; lexical + graph default (RC-8) | Local embedding model required in the default server build; lexical + graph degraded fallback | Owner override of Q5 |
| RC-20 | No daemon lifecycle beyond `serve`; no offline story | Explicit, socket-activated or host-supervised server; no auto-spawn; offline write spool; token and mTLS authentication for remote access | B1 |
| RC-21 | About ten verbs, no host capture | Agent verbs `remember`, `recall`, `about`, `reflect`, `forget` (+ `check`, `context`); primer; host `capture` of outcomes and feedback | B2 |
| RC-22 | Extraction after `retain`; direct writes applied in one transaction | Live pipeline: durable ack at intake, stages, timings, back-pressure, idempotency, retrievability per stage | B5 |
| RC-23 | No appraisal | Appraisal and salience model driving detail, decay, priority, retrieval weight and promotion; calibrated self-report; derived emotion vocabulary | B3 |
| RC-24 | Memories do not decay (only utility for preferences and heuristics) | Accessibility decay by base-level activation modulated by salience; tiers; immutable content | B3, B5 |
| RC-25 | No identity | Core memories, self-model, governance (slow, auditable, explainable, reversible, principal rules outrank, poisoning-resistant) | B4 |
| RC-26 | No UI considerations | v1 exposes ids, appraisal, stage and tier, event outbox and stream, graph queries | B6 |
| RC-27 | Banks and views (RC-12) | One store per agent; instances and sub-agents share; entities instead of scopes | Owner: the agent is the first-class citizen |
| RC-28 | Banks, promotion to role banks; (draft) shared commons | No shared memory; documents are the shared medium; per-agent projections; rules per agent with host fan-out by key or authoritative documents | Owner: sharing between agents is out |
| RC-29 | Single SQLite store per tenant; Postgres schema per store | SQLite file per agent with a registry; Postgres `schema_per_agent` default and `shared` for fleets; scale targets per agent and per server with plan tests | Owner: per-agent stores at scale |
| RC-30 | Graph used for recall and checks only | `about` and `relations` as first-class operations; people as first-class entities with identities and privacy | Owner question on graph and entity retrieval |
| RC-31 | Suites S1-S5 | Suites S6-S11 (salience, pipeline latency, decay, identity drift, poisoning, entities); fleet, concurrency, light CLI and model benchmarks | Verify the new direction |

### New decisions AM-ADR-13 to 30

**AM-ADR-13 Two binaries.** *Context*: B1; agents need a small, fast, dependency-free CLI; storage,
model and pipeline need a long-lived process. *Decision*: `agent-memory` (light CLI) and
`agent-memoryd` (server and admin), mirroring Agentic Org's `agent-os` and `agentic-org`. The light
name is the product name because it is what agents and people type every day; the daemon takes the
Unix `d` suffix. *Alternatives*: one binary with a client mode (the client would carry the server's
dependencies and size); CLI opening the store directly (every call loads SQLite and, for vector
recall, a model). *Consequences*: a server must be running for reads; offline writes spool.

**AM-ADR-14 Protobuf as the single source of truth.** *Context*: gRPC for remote clients and the
UI, a light CLI without JSON, and agent-friendly JSON. *Decision*: `proto/agentmemory/v1` defines
the service and messages; AMP-JSON (proto field names, short enum names, all fields, RFC 3339 times,
strict input) is generated; JSON Schemas, CLI tables, help and MCP tools are generated with `protox`
and `prost`, committed and diff-checked; a descriptor snapshot gates compatibility. *Alternatives*:
keep JSON Schema as the source (no native streaming or gRPC, JSON in the client). *Consequences*: a
code generator in the workspace; JSON stays first-class for agents.

**AM-ADR-15 Transports.** *Decision*: the AMP frame (preface `AMP\x01`, 4-byte big-endian length,
protobuf `Frame` with call ids, results, events, cancel, go-away) over a Unix socket for the light
CLI and hosts (*Round 3*: the stdio host-child transport is dropped, nothing consumed it; host mode
uses a host-only socket and an optional token-only agent socket, AM-ADR-32); gRPC (TLS 1.3 or Unix socket) with gRPC-Web for
remote clients and the UI (P3b); an MCP bridge as a frame client. Same messages, method names and
dispatcher on every transport. *Alternatives*: gRPC for the light CLI (HTTP/2 stack and runtime in
the client; spike S-1 measures it); JSON lines (no binary efficiency, no streaming contract).
*Consequences*: two framings to test; the frame client fits the ≤ 3 MB budget.

**AM-ADR-16 Async runtime only at the gRPC edge** (amends AM-ADR-09). *Decision*: the core, the
frame server, the pipeline and the light CLI stay synchronous (threads, bounded queues); the gRPC
edge runs a small `tokio` runtime and hands calls to the core through bounded channels.
*Consequences*: small binaries and simple reasoning; gRPC is optional.

**AM-ADR-17 Server lifecycle and offline behaviour.** *Context*: REVIEW F-11 forbade detached
auto-spawn; B1 asks for zero setup. *Decision*: foreground `serve`, a user service with socket
activation (launchd `Sockets`, systemd `.socket`, installed without root), or host supervision; the
CLI never starts a server; idle exit only for socket-activated servers after the pipeline drains;
writes spool durably when the server is offline and are ingested exactly once; reads fail fast with
the fix. *Round 3*: only a missing or refused socket counts as offline; once connected the CLI
waits up to 2 s for `HelloOk` (a socket-activated server starting after an idle exit), and a
spooled retry carries the same idempotency key; the spool is ingested in local mode only.
*Consequences*: the operating system supervises on-demand starts; containers use `serve`.

**AM-ADR-18 Default embedding model** (supersedes AM-ADR-07). *Decision*:
`granite-embedding-97m-multilingual-r2` (Apache-2.0, 384 dims, CLS pooling, multilingual, code-aware)
on `candle`, CPU only, weights memory-mapped, the token table f16; shipped in the distribution next
to the server, hash-pinned in the binary, copied to a hash-keyed model cache; explicit `model
install` for other installs; re-embedding on change with an atomic switch. *Alternatives*:
`multilingual-e5-small` (MIT; first fallback), EmbeddingGemma (licence terms bind downstream use),
larger models (CPU cost), `ort` (native library downloads). *Round 3*: the model is a hard
dependency of the server package (no model-less package; the lean build is never the default);
`fancy-regex` (through `tokenizers`) and the weights' memory-map are the documented regex and
`unsafe` exceptions, confined to `agent-memory-embed`. *Consequences*: ~200 MB of model data
(OQ-1); RSS ≤ 350 MB while loaded, unloaded when idle; spike S-2 gates the choice.

**AM-ADR-19 Acknowledge, then consolidate** (amends AM-ADR-10). *Decision*: intake writes the
memory durably and lexically indexed in one group-committed transaction and acknowledges; encoding,
appraisal, linking and consolidation run as jobs with stated budgets; the pipeline never blocks on
the model; duplicates merge at the link stage. *Consequences*: millisecond saves; eventual
consistency for vector and graph retrieval within seconds (`meta.pending`).

**AM-ADR-20 Appraisal-driven salience.** *Decision*: the channels, weights, noisy-OR, source-trust
factors, self-report calibration and caps, tagging and re-appraisal, and the derived emotion
vocabulary of [model §4](agent-memory-model.md#4-appraisal-and-salience). Valence never changes
decay or ranking. *Round 3*: harness-hook outcomes (local `capture`) enter the outcome channel at
factor 0.7, above self-report and below host or system outcomes; self-report is calibrated per
agent, and a model label splits the statistics only when a host asserts it. *Alternatives*:
LLM-rated importance (Generative Agents; costly, unstable, self-reported); no appraisal. *Consequences*: salience is explainable from stored signals;
weights are calibrated by S6 and S8.

**AM-ADR-21 Forgetting as accessibility.** *Decision*: base-level activation with
salience-modulated decay; only use strengthens (shown-not-used does not); tiers move vectors out of
the hot index; content is immutable and changes only by supersession or retraction. *Alternatives*:
exponential recency (Generative Agents), spaced-repetition schedulers (FSRS-like models need review
outcomes we do not have for most memories). *Consequences*: cheap sweeps through `tier_check_at`;
smaller hot indexes at scale.

**AM-ADR-22 Identity and core memories.** *Decision*: six facets, a deterministic self-model after
the rules, promotion through evidence, lineage, rule, rate, approval and probation gates, an
identity log with etags, explain and exact revert, a drift gate. *Round 3*: projections, hook
observations and unverified principals never satisfy an evidence gate alone; values and purpose
need a verified principal; drift is counted as non-principal changes per week, ≤ max(2, ⌊0.2 × core
set size⌋), excluding budget demotions. *Consequences*: identity forms
slowly from evidence; poisoning needs to pass every gate; principal approval keeps values and
purpose under people's control.

**AM-ADR-23 Agent verbs and host capture.** *Decision*: five verbs agents use consciously, plus
`check` and `context`; a primer for the agent's context; host `capture` for objective outcomes and
people's feedback. *Consequences*: a small surface agents learn from `--help`; objective signals
flow without the agent spending tokens.

**AM-ADR-24 v1 exposes what the v2 UI needs.** *Decision*: an event outbox written in the same
transaction as each change, stable ids and refs, appraisal, stage and tier on every memory, graph
and identity queries; subscription in P3b; gRPC-Web for browsers. *Consequences*: the UI is a client,
not a redesign.

**AM-ADR-25 The agent is the unit of memory** (amends AM-ADR-04; replaces RC-12's banks). *Decision*:
one store per `agent_id`; every call bound to one agent; instances and sub-agents share the store
through one writer lane; sessions separate working memory and provenance; scopes become entities.
*Round 3*: standalone agent ids are configured per harness; there is no shared default.
*Alternatives*: banks and views (first round): memory partitioned by project or team, at odds with
an agent's single, continuous understanding. *Consequences*: isolation by construction; no
cross-store reads on behalf of an agent.

**AM-ADR-26 No shared memory; documents are the shared medium.** *Context*: the owner removed every
sharing mechanism (an interim commons design was dropped before publication). *Decision*: no shared
stores, mounted views or propagation between agents. Knowledge not about an agent lives in
documents; each agent keeps its own projection with source references and hashes; what others said
is the agent's episodic memory with the speaker's trust. Rules are per agent: given directly, applied
by a principal (through the host) with one key to many agents (updated and retracted by key), or
adopted from a document the host marks authoritative, with a verbatim-quote check. *Round 3*:
projected memories are capped at `agent` trust (`system` only for verbatim quotes of hash-verified
text, `principal` only for rules passing the quote check) and never satisfy core gates alone;
`rule apply` is principal-only; source rule keys hash the URI. *Consequences*: identical documents are
projected once per agent (cost accepted); no store can be contaminated by another; principal rules
still reach everyone and outrank everything.

**AM-ADR-27 SQLite: one file per agent.** *Decision*: `agents/<slug>--<hash12>/memory.db` plus
`registry.db`; a store manager with an LRU of open stores, lazy reader pools, idle close with
`wal_checkpoint(TRUNCATE)`, cache division; one writer lane per open store on a shared writer pool;
group commit with savepoints; lazy migrations. *Round 3*: background transactions hold the lane
≤ 5 ms (Linux) / 10 ms (macOS) while foreground work waits and commit with `synchronous = NORMAL`;
every foreign key declares its delete action; notes keep per-session staged deltas; jobs coalesce
only into ready jobs and stage results are applied only on an unchanged `row_version`.
*Alternatives*: one file with an agent column
(contention, no per-agent move or delete, one corruption domain). *Consequences*: per-agent backup,
export, move and delete are file operations; fleet costs are bounded by the LRU.

**AM-ADR-28 Postgres layouts.** *Decision*: `schema_per_agent` by default up to 1,000 agents per
database (one pool, `SET LOCAL search_path`, agent affinity, backend recycling, lazy migrations);
`shared` with `agent_rid`, RLS and optional hash partitions beyond; database-per-agent rejected
(connections and pools per database, per-database catalogs and autovacuum); online per-agent
migration between layouts through export and incremental export. Spike S-PG confirms the threshold.
*Round 3*: `FORCE ROW LEVEL SECURITY` with a non-owner role; `pg_advisory_xact_lock` per agent for
one writer across servers; the `shared` layout's vector scan is not budgeted until measured.
*Consequences*: per-agent dump and drop in the default layout; a documented path to large fleets.

**AM-ADR-29 The graph lives in the store; entities are first-class.** *Decision*: a property graph
in relational tables (nodes, aliases, identities, claim edges, mentions, links, sources), a
predicate registry, traversal in the core over covering indexes; fuzzy names through a trigram index
(FTS5 `trigram`, `pg_trgm`) instead of the first round's MinHash table; `about` and `relations` as
operations; people linked to host identities with privacy rules. *Round 3*: `check` reads every
edge of a node (no per-node cap) and answers `unknown` with `check_truncated` when a walk bound is
hit; person and agent entities merge only on identity or principal confirmation. *Alternatives*: a graph database
(second consistency domain and service for ≤ 3-hop queries). *Consequences*: identical graph answers
on every backend; every hop is one indexed query.

**AM-ADR-30 Agentic Org integration** (supersedes AM-ADR-03). *Decision*: the office supervises
`agent-memoryd serve --host-mode` through `org-supervise` on a private Unix socket with a host
token; the adapter depends only on `agent-memory-proto` (default features); agents use `agent-os
memory`; the office captures outcomes and feedback, creates a store at hire and archives it at
offboarding, applies rules by key, and registers documents it marks authoritative. *Round 3*: the
host socket and token live in the office's private runtime directory, which the managed-agent
sandbox must deny; `invoke` forwards `json_request` text serialized by Agentic Org. *Consequences*:
one CLI for Agentic Org agents; the office asserts every caller.

### New findings and risks

| Id | Sev | Issue introduced by the new direction | Resolution |
| --- | --- | --- | --- |
| N-01 | High | Self-reported appraisal invites salience inflation and gaming | Calibration per agent and model, low weight, caps; gate in S6 ([model §4.3](agent-memory-model.md#43-calibrating-self-report)) |
| N-02 | High | Core memories are a high-value poisoning target with lasting behavioural effect | Lineage, evidence, rule, rate, approval and probation gates; audit, explain, revert; S9, S10 |
| N-03 | High | Thousands of per-agent stores stress file descriptors, page cache and migrations | Store manager LRU, cache division, lazy migrations, fleet bench, plan tests |
| N-04 | Medium | Two processes add lifecycle and version-skew failures | `hello` negotiation, spool, socket activation, `unsupported` with upgrade hints; SC tests |
| N-05 | Medium | The model in the default build costs package size (~200 MB), RAM (≤ 350 MB) and CPU next to agents | Memory-mapped weights, f16 token table, idle unload, low-priority threads, batch caps; spike S-2 |
| N-06 | Medium | Eventual consistency: a just-saved memory is not yet in vector or graph results | Lexical at ack; stage-aware retrieval; `meta.pending`; `wait_until` for tests; S7 |
| N-07 | Medium | Activation feedback loops (rich get richer) | Only real use strengthens; bounded factors; S8 |
| N-08 | Medium | Emotion labels read as feelings (anthropomorphism) | Labels derived from evidence; primer and UI wording; no mood state |
| N-09 | Medium | Authoritative documents as a rule-injection path | Only host or principal assert authority; verbatim quote of hash-verified text; `propose` by default |
| N-10 | Medium | No shared memory duplicates projection work across agents | Accepted by decision; projection jobs are batched per agent and cost is measured |
| N-11 | Medium | Person data copied into many agent stores widens erasure scope | `identity_index`, `forget --person` across stores, personal sensitivity, retention over salience |
| N-12 | Medium | gRPC exposes memory to the network | Off by default; TLS only; scoped, expiring, hashed tokens; mTLS |
| N-13 | Medium | Postgres schema-per-agent catalog growth | Threshold, `shared` layout, online migration, spike S-PG |
| N-14 | Medium | The writer lane serializes all instances of a busy agent | Group commit targets (≥ 2,000 acks/s per agent), per-session rate limits, bench |
| N-15 | Low | AMP-JSON deviates from the standard proto3 JSON mapping | Documented profile; golden tests |
| N-16 | Low | The offline spool is a write path for any same-user process | Same trust as the local CLI; ownership, mode and symlink checks; validation |
| N-17 | Low | Model licence and provenance | Apache-2.0 model; `NOTICE` and licence shipped; licence id in the manifest |

First-round findings stay resolved as recorded, with two changes of resolution: F-18 (fuzzy entity
matching) now uses a trigram index instead of a custom MinHash table (AM-ADR-29), and F-23 (where
the code lives) is closed by the separate repository (Q1). F-11 (no detached auto-spawn) is
reaffirmed by AM-ADR-17.

### Document changes

| File | Change |
| --- | --- |
| [agent-memory-model.md](agent-memory-model.md) | New: layers, records, appraisal and salience, consolidation, forgetting, retrieval, identity, human-to-agent translation, references |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | New: binaries, transports and framing, authentication, lifecycle, offline spool, embedding model, budgets |
| [agent-memory-ui-v2.md](agent-memory-ui-v2.md) | New: v2 vision and v1 exposures |
| [agent-memory-architecture.md](agent-memory-architecture.md) | Rewritten around agents, two binaries, the pipeline; tenancy and privacy; budgets per agent |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | Rewritten: protobuf IDL, AMP-JSON, operations including `about`, `relations`, `capture`, `rule apply`, sources; event stream; Agentic Org integration |
| [agent-memory-storage.md](agent-memory-storage.md) | Rewritten: per-agent stores, the graph, sources, DDL, Postgres layouts, hot queries and indexes, caches, lifecycle |
| [agent-memory-recall.md](agent-memory-recall.md) | Rewritten: resolution, spreading activation, ranking factors, worked example, `about`, `relations` |
| [agent-memory-ingestion.md](agent-memory-ingestion.md) | Rewritten: live write path, capture, jobs, stage processors, extraction, reflection, document projections |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | Suites S6-S11, fleet and scale benchmarks |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md) | Phases re-cut; MVP = P0 + P1 (superseded in round 3: P0 + P1a + P1b, R3-06); spikes; Agentic Org increment |
| [REQ-01](requirements/req-01-agent-memory.md) | Amended with RC-17 to RC-31; decided status |
| Superseded designs | Banks and views, JSON lines transports, optional embeddings, `serve --stdio` per office and the interim commons draft are removed from every spec; they survive only in this ledger's history |

## History: first-round review

The first review (2026-12-02, round 1), kept as written except for heading levels, the repository
named for the cited commits, and links (targets and their section-number labels) that now point to
where each topic lives. Its decisions are
superseded where the [decision index](#decision-index-am-adr) says so.

Reviewer role: principal architect. Inputs: REQ-01 (commit `794c28c12`), the master specification
and parts 00-06 as imported from Google Docs in commit `5eafcbd54` (`docs: add agent-memory tech
specs`), both in the **vgmello/agentic-org** repository (not this one), and the host
repository's conventions (`AGENTS.md`, `.agents/rules/architecture-and-layout.md`,
`.agents/rules/rust-security-and-modularity.md`, `docs/architecture/feature-ports.md`, `org-command`,
`org-redact`, `org-session-instructions`, `org-store`, `org-host-sqlite`).

Output: this ledger, an amended [REQ-01](requirements/req-01-agent-memory.md),
and a smaller revised doc set ([README](README.md)). The earlier documents are removed from the tree;
they remain in the git history of vgmello/agentic-org at `5eafcbd54`.

### 1. Verdict

The earlier design has strong ideas worth keeping: bi-temporal validity, authority tiers with
provenance, transitive rule checks with path traces, staging until verified, discounted utility,
upgrade quarantine, a single-file local default and deterministic tests. It was not implementable as
written: it mixed an agent runtime into the memory service, let callers assert their own trust,
claimed performance and benchmark numbers that cannot hold, had no integration contract or storage
abstraction, and presented code as complete that contradicts the schema and itself. The revision
keeps the ideas, defines the contracts, removes or defers what does not serve the owner's priorities
(stable, scalable, local, efficient, lightweight, easy for agents), and turns claims into measured
gates.

### 2. Severity scale

- **Critical**: would make the system unsafe or unbuildable as specified.
- **High**: would cause wrong results, data exposure or a failed integration.
- **Medium**: would cause poor performance, poor usability or significant rework.
- **Low**: clarity and hygiene.

### 3. Findings

Locations refer to the earlier files: REQ = requirements (commit `794c28c12`), M = master and
P00-P06 = parts 00-06 (commit `5eafcbd54`); both commits are in vgmello/agentic-org.

| Id | Sev | Location | Issue | Resolution |
| --- | --- | --- | --- | --- |
| F-01 | Critical | REQ §1 Subsystems 1-2, §User Experience; M §1.2; P01 §2; P03 §2 | Scope: the "memory kernel" includes an agent runtime (orchestrator, Zone 1/2 prompt assembly, KV-cache management, tool-output pruning, `tokio::spawn` delegate pool). A plugin cannot control the prompts or caches of Claude Code or Codex, which are Agentic Org's managed runtimes, and Agentic Org already assembles prompts in static-to-volatile order (`org-session-instructions`). | Memory service only. `context` returns a pinned block with an `etag` for hosts' stable prefixes; delegate pool removed; pruner and blob store deferred to an optional context kit. [Architecture §1.2](agent-memory-architecture.md#12-non-goals), RC-1 |
| F-02 | Critical | REQ §5 `retain --trust-ring <0..3>`; P04 `cli.rs` `Retain.trust_ring`; P05 `enqueue_episode_persistent` | Trust is self-asserted: any caller can claim "authenticated human principal" and create or revoke Tier 0 invariants. | Trust from the transport: host mode trusts the host-asserted caller on a private channel; local mode treats CLI callers as `agent`, principal-only ops need terminal confirmation; per-message source trust in episodes. [Interfaces §4](agent-memory-interfaces.md#4-callers-agents-and-trust), RC-2 |
| F-03 | Critical | P04 `apply_retain_payload_safely` step 3 | Ontology links are inserted at `authority_tier = 3` regardless of the input ring, so untrusted external content writes fact-level structural edges that can drive hard blocks (or hide conflicts). | Structural edges carry evidence trust; paths through external edges yield `warn`, never `block`. [Recall §7](agent-memory-recall.md#7-conflict-check) |
| F-04 | High | REQ §1 S4; M §1.2; P01 §3; P05 §4, RT-02 | Embedding spaces conflated: BGE-small (384) and Nomic v1.5 truncated to 384 are treated as interchangeable because the dimensions match; no model identity, no task prefixes (Nomic requires them), no re-embedding plan; the "norm ≈ 0.7071" claim assumes uniform energy, which Matryoshka models do not have. | `embedding_spaces` with model, weights hash, dims, pooling, prefixes, truncation; vectors never compared across spaces; atomic re-embed migration. [Storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1), [ingestion §12](agent-memory-ingestion.md#12-maintenance-and-sleep-cycles) |
| F-05 | High | REQ §6 KPIs; M §1.1; P00 §1 table; P01 §1; P06 §2 | Unrealistic claims: "8-15 ms p95 at 100k+ nodes, exact SIMD scan, Recall = 1.0" (500k × 384 f32 vectors is 768 MB scanned per query; query embedding alone costs 5-30 ms; a CLI cold start loads the model); "sub-2 ms gate"; "70-90 % token reduction", "85-95 % KV hit rate" (properties of a harness, not of memory); "95 %+ on LongMemEval-M and BEAM" (above published results; those datasets have no edge-level ground truth). | Per-op budgets by scale and mode, measured at phase exits; external datasets tracked, not gated. [Architecture §8](agent-memory-architecture.md#8-performance-budgets), [evaluation §1](agent-memory-evaluation.md#1-policy), RC-5 |
| F-06 | High | P03 (title "complete unabridged"), P04, P05 code | The code is neither complete nor consistent: types defined twice across files (`AuthorityTier`, `MemoryLifecycleState`), `assimilate_into_centroid` imported from a module that does not define it, the P03 bootstrap schema omits the vector, episode, working-memory and blob tables that M and the other parts use, `compute_sha256_hex` keeps 8 bytes (64 bits) while columns and the CLI say SHA-256, provenance stamped with `WHERE created_at_ms = now_ms` (tags unrelated rows), `working-memory append` not implemented (fold replaces), `String` errors, `expect` on open, PID leases. | Replaced by trait and module specifications and a test plan; no pretend-complete code. [Implementation plan](agent-memory-implementation-plan.md) |
| F-07 | High | M §3; P00 §2; P03 bootstrap | FTS sync triggers delete with `WHERE edge_id = old.id` on an `UNINDEXED` column: a full FTS scan on every update, O(n) writes at scale. | Contentless FTS5 keyed by the item rowid with `contentless_delete` (fallback: external content). [Storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1) |
| F-08 | High | P00 §3C; P02 closer 2; P03 canary 3; P04 invalidation | Temporal model contradicts itself: supersession sets both `invalid_at_ms` (world time) and `expired_at_ms` (transaction time); expired rows are purged from FTS and vector indexes, yet closer 2 and "point-in-time recovery" rely on lexical search of exactly those rows. | Supersede vs retract defined separately; FTS covers history, vectors current only; as-of supported by lexical, graph and structured queries. [Architecture §2.1](agent-memory-architecture.md#21-status-stage-tier-and-time) |
| F-09 | High | P00 §3B; P03 `check_transitive_sovereign_conflicts`; P04 `resolve_or_upsert_node` | Isolation and scale: the conflict CTE joins nodes by `lower(name)` with no bank filter (every bank in the file, no usable index), P03 hard-codes `'global_org'`, alias lookups reach `global_org` from any bank; all tenants share one file separated by a column. | Store per tenant; every read takes a `BankSet`; indexed `name_key` per bank; view-scoped resolution; grants in one dispatcher. [Storage §5](agent-memory-storage.md#5-storage-port), [architecture §10](agent-memory-architecture.md#10-tenancy-one-store-per-agent) |
| F-10 | High | P05 §2-5; REQ §3 Subsystem 3 | Secrets and privacy: raw transcripts and tool outputs stored verbatim; no redaction, retention or hard delete; queued and dead-lettered transcripts re-injected unbounded into every prompt (`format_persistent_in_flight_xml` selects status 4). | Redaction choke-point before persistence; episode retention; `forget`; no transcript injection; dead letters never surfaced. [Ingestion §2-4](agent-memory-ingestion.md#2-redaction-choke-point), RC-6 |
| F-11 | High | P04 §4; P05 §6 | No integration contract: CLI enums without envelope, errors, versioning or schema; the daemon socket has no authentication; the CLI "spawns a detached background process". | AMP contract, error model, versioning, transports, socket peer-uid check, no background spawning; Agentic Org port and adapter. [Interfaces](agent-memory-interfaces.md) |
| F-12 | High | all SQL | Storage hard-wired to SQLite (recursive CTE, `vec0`, FTS5 and four-way RRF in one statement): Postgres or a test backend means a rewrite. | Storage port with primitives; fusion, graph walk and policy in the core; three backends; capability matrix. [Storage](agent-memory-storage.md), RC-9 |
| F-13 | Medium | P05 §5 | Leases keyed by PID (not unique across hosts or containers, reused), fixed 60 s lease shorter than local-model extraction of long episodes, no heartbeat, non-idempotent apply; the RT-04 ledger claims an atomic `UPDATE ... RETURNING` the code does not use. | Random lease tokens, renew, idempotent lease-guarded apply, backoff, dead letter. [Ingestion §5](agent-memory-ingestion.md#5-job-queue-and-leases) |
| F-14 | Medium | REQ §3.9; P00 §4; P03 `bandit_2pc.rs` | Utility: no definition of who supplies the attribution `a_m`; `n_eff = (α + β) − 3` is not an observation count once discounting applies; "Tier 2/3" vs `authority_tier <= 2` naming invites errors; hard eviction on three noisy losses. | Exposure logging and explicit feedback define credit; `u_obs` counter; preferences and heuristics only; soft, reversible eviction; calibration in P3. [Recall §11](agent-memory-recall.md#11-utility-model) |
| F-15 | Medium | REQ §3.4, §3.8; everywhere | Inverted double numbering (Tier 0 = `authority_tier` 4, Tier 3 = 1) plus ring numbers: error-prone for implementers and opaque to agents. | Named enums on the wire (`rule \| fact \| preference \| heuristic`, `principal \| system \| agent \| external`); integers only inside storage. RC-3 |
| F-16 | Medium | P00 §3B; P03 canary 1 | The conflict check returns "no conflicts" for unknown entities (false assurance); traversal fan-out unbounded; name joins explode. | `unresolved` list and `unknown` verdict; caps on depth, fan-out and visits; proposed edges for unseen libraries. [Recall §7](agent-memory-recall.md#7-conflict-check) |
| F-17 | Medium | REQ §4; P02 §3 closers 1-2 | Count, list and timeline handling depends on English keyword intent routing (`how many`, `list all`), brittle and language-specific. | Structured `list` with `count`, `timeline`, `around`, `as_of`; agents call it directly. [Recall §13](agent-memory-recall.md#13-time-and-structured-queries), RC-7 |
| F-18 | Medium | P04 resolve; P02 closer 3 | Entity resolution scans every node of a kind per new entity computing 64 blake3 hashes per trigram; merges rewrite edges in place, destroying history and audit. | MinHash LSH buckets (indexed, bounded); merges via `merged_into` and a `MERGED_INTO` item. [Ingestion §11](agent-memory-ingestion.md#11-entity-resolution) |
| F-19 | Medium | P04 §3 | Day-0 manifest scanner is a line parser: misses `[dependencies.x]` tables, inline tables, target-specific and workspace dependencies; adds `REQUIRES_RUNTIME Rust_Runtime` to every crate; reads workspace files without path safety. | Real TOML/JSON parsers, bounded walks, path validator, idempotent supersession. [Ingestion §15](agent-memory-ingestion.md#15-manifest-indexer-day-0) |
| F-20 | Medium | P01 §3; P03 `Cargo.toml` | `fastembed` downloads models on first use and `ort` downloads binaries at build time: violates "zero external services" and the host's pinned-tools, no-downloads policy. Dependency versions unpinned (`"0.1"`, `"4.2"`), `tokio` `full`, edition 2024 vs the host's 2021. | Explicit hash-verified `model install`; candle default adapter, onnx optional; exact pins; no async runtime in the core. [Architecture §11](agent-memory-architecture.md#11-lightweight-and-local) |
| F-21 | Medium | REQ §2; P05 §3 | Working memory: `append` missing; fold replaces content; budget arithmetic mixes staged and committed per section; semantics assume the engine owns the prompt. | `note.*` with defined set, append, commit, clear and budgets; `context` `etag` and deltas. [Interfaces §8.10](agent-memory-interfaces.md#810-notes-and-watchpoints) |
| F-22 | Medium | P02 closer 4 | Watchpoints use SQL `GLOB` (not `**` globs), look only at project and global banks, and leave fulfilment semantics unclear. | Core glob matcher, view banks, explicit `watch.done`. [Recall §14](agent-memory-recall.md#14-watchpoints-and-anchors) |
| F-23 | Medium | P01 §3; P03 | Host architecture fit: placing this code in the Agentic Org workspace as specified would add a fifth binary and SQL outside the sanctioned crates, and pull rusqlite, sqlite-vec and model runtimes into the host's dependency graph; a library link would also tie both projects to one `libsqlite3-sys` (`links = "sqlite3"`). | Separate repository (or excluded nested workspace); out-of-process integration; adapter depends on `agent-memory-proto` only. [Implementation plan §1](agent-memory-implementation-plan.md#1-where-the-code-lives), ADR-03, ADR-11 |
| F-24 | Medium | REQ §3.4-5, §User Experience | "Unconditionally overrides LLM parametric knowledge" and "never silently overridden" are promises a memory store cannot keep. | Guarantee delivery (rules never dropped) and deterministic checks a host can gate on; SIR = 1.0 as a test. [Recall §8](agent-memory-recall.md#8-rules-delivery), RC-4 |
| F-25 | Medium | P03 framer `try_pack_line` for Tier 0 | Tier 0 invariants are packed under the same token budget and dropped when it runs out, contradicting "never forgotten"; all invariants pinned at token 0 with no cap. | Rules never dropped; write-time always-rule budget; `always` vs `on_match` scope. [Recall §8](agent-memory-recall.md#8-rules-delivery) |
| F-26 | Medium | P00 §3A; P05 vec cleanup | Vector KNN applies `k = 40` before the validity filter; cleanup triggers fire only on row updates, so items that expire by the clock stay in the index; `bank_id IN (...)` on a sqlite-vec partition key is not established. | Current-only vector index, removal on supersede and retire, hourly purge, post-KNN filtering with oversampling, one KNN per bank. [Storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1) |
| F-27 | Medium | P05 §1, P06 §1 | Self-certifying "red-team ledgers" mark findings resolved that remain open (RT-04). | This review is the single findings ledger; acceptance tests close findings, not prose. |
| F-28 | Low | P00 §3C(3) | Rollback query aborts every staged edge in the bank older than 30 minutes, across trajectories; 30 minutes is shorter than many agent tasks. | Per-trajectory inactivity TTL, default 24 h. [Ingestion §13](agent-memory-ingestion.md#13-trajectories-staging) |
| F-29 | Low | P03 `FastCodeTokenEstimator` | Unvalidated token estimator used for hard budgets. | Conservative estimator with a measured error band; real tokenizer in the bench only. [Recall §10](agent-memory-recall.md#10-rendering-and-budget) |
| F-30 | Low | P01 §3; P00 title | Unverified dependencies (`grit-core`, `nacre-core`), product name drift ("Agentic Memory OS", `agentic-memory-os`), "Merkle" for per-file hashes. | One name (`agent-memory`); no unverified crates; "content-hash anchor". |
| F-31 | Low | all files | Google Docs export artefacts (`1\.`, `\+`, broken LaTeX escapes, merged formula lines such as `a_m * ybeta_m(t)`), DDL duplicated in three files with drift. | One DDL in the storage spec; clean Markdown. |
| F-32 | Low | REQ §1 S5, §5 `inspect-blob` | `cold_tool_blobs` keyed by a truncated hash and capped at 120 lines per call belongs to a harness context manager. | Deferred to the context kit (P4). |

### 4. Requirement change proposals

Applied to [REQ-01](requirements/req-01-agent-memory.md) with `[RC-n]`
markers; the owner may reject any of them.

| Id | Requirement as written | Proposed | Reason |
| --- | --- | --- | --- |
| RC-1 | Five subsystems incl. orchestrator, context firewall, delegate pool | Memory service only; context kit optional and deferred; delegate pool removed | F-01 |
| RC-2 | `--trust-ring` chosen by the caller | Trust derived from the transport and per-message sources | F-02 |
| RC-3 | Ring 2 (agents) capped at Tier 2/3; inverted tier numbers | Authority and trust independent; agents may write facts with `agent` trust; trust gates supersession and ranking; only principals write rules; named enums | Agent-learned facts are the bulk of useful memory; F-15 |
| RC-4 | Tier 0 "unconditionally overrides" model knowledge | Delivery guarantee + deterministic `check` + host gate | F-24 |
| RC-5 | KPIs: sub-15 ms at 100k+, 70-90 % token cut, 85-95 % KV hits, 95 %+ benchmarks | Measured budgets per op and scale; benchmarks tracked | F-05 |
| RC-6 | In-flight ring buffer injected as `<in_flight_unindexed_turns>` | Durable episodes searchable immediately; no transcript injection | F-10 |
| RC-7 | Query-side closers via intent classification and two-pass anchors | Structured `list` (count, timeline, around, as-of); vector-seeded graph expansion and entity consolidation kept | F-17 |
| RC-8 | Bundled local ONNX embeddings required; 384-dim models interchangeable | Embeddings optional; lexical + graph default; embedding-space identity; explicit model install | F-04, F-20 |
| RC-9 | Single-file SQLite only | Storage port; SQLite default, memory for tests, Postgres + pgvector optional | Owner request; F-12 |
| RC-10 | CLI surface (`daemon`, `bench`, `inspect-blob`, `bootstrap-manifest`, `working-memory`) | AMP catalogue (`serve`, `note`, `ingest.manifests`); bench is a separate binary; `inspect-blob` deferred | F-11 |
| RC-11 | Global integer `creator_model_gen` | Per-bank epochs with labels and stack-scoped bumps | Vendor-neutral |
| RC-12 | Fixed four-level scope chain with automatic CoW promotion | Banks and views; explicit, approved promotion (P4) | Isolation; Agentic Org has teams and roles |
| RC-13 | 30-minute 2PC timeout | Per-trajectory inactivity TTL, default 24 h | F-28 |
| RC-14 | Extracted Tier 0 rules from conversation | Extraction proposes rules from principal messages; a principal confirms | False rules block work; injection |
| RC-15 | Eight canaries as specified | Canaries re-specified as suites S1-S5 plus interface, queue and notes tests | [Evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites) |
| RC-16 | Facts grouped into online MemScene centroid clusters with scene-level UCB | Deferred until evaluation shows a gain; utility exploration uses bank-level counts | Complexity without measured benefit |

### 5. Decisions (ADR style)

**AM-ADR-01 Scope: memory service, not agent runtime.** *Context*: F-01. *Decision*: agent-memory
stores, retrieves, checks and maintains memory; hosts own prompts and caches. *Alternatives*: keep
the orchestrator (cannot work with external runtimes). *Consequences*: smaller system; a context kit
can be built later on top of the contract.

**AM-ADR-02 Canonical contract = AMP operations with JSON Schemas; transports wrap it.** *Context*:
the owner asked whether the surface is the CLI, JSON-in/JSON-out, a daemon, a library or MCP.
*Decision*: one catalogue in `agent-memory-proto` generates schemas, CLI grammar, help and MCP
tools; transports: library, CLI one-shot, stdio JSON lines, Unix socket, MCP. Envelope and exit codes
identical to `agent-os`. *Alternatives*: CLI as contract (poor for nested input and compatibility),
library only (couples SQLite versions and crash domains), daemon only (setup burden), MCP only (token
cost, no host-asserted caller). *Consequences*: one dispatcher choke-point; contract tests generated
from one source.

**AM-ADR-03 Agentic Org integrates out of process over `serve --stdio` through a consumer-owned
port.** *Context*: standalone requirement, host rules (consumer-owned adapters, SQL boundaries, thin
binaries), `links = "sqlite3"`. *Decision*: `MemoryPort` in `org-office`, adapter crate depending only
on `agent-memory-proto`, child supervised by `org-supervise`, null adapter fails closed.
*Alternatives*: link the engine (version lock, crash domain, dependency weight), HTTP service (no
need locally). *Consequences*: ~0.1-0.5 ms per call; independent releases; one more process per
office.

**AM-ADR-04 Storage port with primitives; fusion and graph walks in the core.** *Context*: owner
wants swappable backends. *Decision*: `Backend`/`ReadTxn`/`WriteTxn` object-safe traits with
`BankSet`-scoped reads and candidate generators; SQLite default, memory reference, Postgres optional.
*Alternatives*: push whole queries into each backend (divergent semantics), ORM (weight). *Consequences*:
consistent answers across backends; a few more round trips (all indexed).

**AM-ADR-05 Trust from the caller; authority and trust independent; named enums.** *Context*:
F-02, F-03, F-15. *Decision*: as in [architecture §2.2](agent-memory-architecture.md#22-trust-and-authority).
*Consequences*: local mode is honest about being advisory; hosted mode gives real isolation.

**AM-ADR-06 Bi-temporal semantics: supersede vs retract.** *Context*: F-08. *Decision*: world time
(`valid_from`, `valid_to`) and transaction time (`recorded_at`, `retired_at`) kept separate;
supersession keeps history. *Consequences*: history queries work; vector index covers current only.

**AM-ADR-07 Embeddings optional, identified by space, installed explicitly.** *Context*: F-04,
F-20, "zero external services". *Decision*: default mode lexical + graph; candle adapter in the
default build; `model install` with hash verification; atomic re-embed. *Consequences*: works with
no model; vector quality when a model is installed; binary budget to confirm in P2.

**AM-ADR-08 Extraction outside the engine, through claim and submit.** *Context*: LLM calls must not
sit in write transactions; hosts want their own providers and budgets. *Decision*: workers are
clients (`extract.claim`, `extract.submit`); the validator is the only path to rows; rules are only
proposed. *Consequences*: no HTTP client or keys required in the engine; Agentic Org reuses its
runtimes; extraction is testable with recorded outputs.

**AM-ADR-09 No async runtime in the core; one writer thread per process; database locks across
processes.** *Context*: lightweight; SQLite single-writer. *Decision*: threads; short write
transactions; `busy` with retry hints; Postgres for multi-host. *Consequences*: small binary,
simple reasoning; async hosts call the library from a blocking pool.

**AM-ADR-10 Episodes are durable and searchable on commit (no ring buffer).** *Context*: F-10,
RC-6. *Decision*: episode messages indexed in the `retain` transaction. *Consequences*: read-after-write
across processes for free; no unbounded transcript injection.

**AM-ADR-11 Separate repository (recommended).** *Context*: F-23. *Decision*: own repo and
workspace; interim option is an excluded nested workspace. *Consequences*: Agentic Org rules apply
to the adapter side only; agent-memory adopts equivalent rules by copy.

**AM-ADR-12 Structured queries over intent routing.** *Context*: F-17. *Decision*: `list` with
`count`, `timeline`, `around`, `as_of`. *Consequences*: deterministic, language-neutral; agents
need one more call for relative-time questions (documented recipe).

### 6. Open questions for the owner

| # | Question | Recommendation |
| --- | --- | --- |
| Q1 | Repository placement and licence (separate repo vs nested workspace; FSL-1.1-ALv2 like Agentic Org, or a permissive licence for standalone adoption) | Separate repo; licence is a business call |
| Q2 | Ship `agent-memory` in Agentic Org release packages (a fifth executable next to the four in the architecture rules)? | Yes, as an optional plugin binary located by config; requires recording the decision under doc-7 |
| Q3 | Accept RC-3 (agents write facts with `agent` trust) | Accept |
| Q4 | Accept RC-14 (extracted rules need a person's confirmation) and `rules.auto_confirm_from_principal = false` | Accept |
| Q5 | Default build includes candle (bigger binary) or lexical-only default with `embed-http` | Candle in default, re-decide with P2 measurements |
| Q6 | Store location, backup and multi-office replication in Agentic Org (office durable dir; covered by `org-backup`? replicated in milestone three?) | Office durable dir; include in backups; no replication in v1 (export/import between offices) |
| Q7 | `memory.required` default for managed sessions | `false` while dogfooding, `true` once stable |
| Q8 | Which provider, model and budget category the office uses for extraction | A small, cheap model; its own budget line |
| Q9 | Relationship between Agentic Org processes and standards (standing instructions) and memory rules | Keep separate in v1: processes are curated documents, rules are atomic constraints; revisit after dogfooding |
| Q10 | Retention defaults and privacy (people's messages in memory; erasure requests) | 90-day episode retention; `forget` by person; legal review before external customers |
| Q11 | Postgres priority (P3 vs P4) | P4 unless a shared deployment is scheduled |
| Q12 | External benchmark use (licences, publishing results) | Run internally first; publish after baselines |

### 7. Disposition of the earlier documents

| Earlier document | Kept | Moved to | Dropped or deferred |
| --- | --- | --- | --- |
| Master specification | Concepts, primitives, taxonomy | [architecture](agent-memory-architecture.md) | Orchestrator, delegate pool, KPI claims |
| 00 SQL schema, RRF and prompts | Bi-temporal fields, RRF idea, bandit math, prompts | [storage](agent-memory-storage.md), [recall](agent-memory-recall.md), [ingestion](agent-memory-ingestion.md) | Single-statement four-way RRF, scene tables, architecture comparison table |
| 01 System architecture and topology | Scopes (as banks and views), trust table, Day-0 idea | [architecture](agent-memory-architecture.md), [ingestion §15](agent-memory-ingestion.md#15-manifest-indexer-day-0) | Ring buffer, crate matrix with unverified crates |
| 02 JSON schemas and query closers | Extraction and audit schemas (revised), closers 3-4 (revised) | [ingestion §7](agent-memory-ingestion.md#7-extraction), [recall §3, §13](agent-memory-recall.md) | Keyword intent routing, two-pass anchor SQL |
| 03 "Complete" Rust implementation | Type names, framer ordering, bandit transitions as test cases | [implementation plan](agent-memory-implementation-plan.md), [evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites) | All code listings |
| 04 CLI, validator, day-0 indexer | Validator intent, MinHash idea, CLI verbs | [interfaces](agent-memory-interfaces.md), [ingestion §10-11](agent-memory-ingestion.md#10-validator-the-write-choke-point-for-model-output) | Code listings, line-based manifest parser |
| 05 Storage extensions and daemon IPC | Episode queue, notes delta protocol, lease recovery | [ingestion §4-5](agent-memory-ingestion.md#4-capture-and-episodes), [interfaces §8.10](agent-memory-interfaces.md#810-notes-and-watchpoints), [server and CLI §4](agent-memory-server-and-cli.md#4-transports) | Cold blobs (deferred), detached auto-spawn, PID leases |
| 06 Benchmark harness | Metric definitions, virtual clock, trace idea | [evaluation](agent-memory-evaluation.md) | Absolute benchmark gates, edge-id ground truth |
