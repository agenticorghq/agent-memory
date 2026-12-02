# agent-memory: architecture (master specification)

Status: design (revision of 2026-12-02, rounds 2 and 3). Current decisions: [REVIEW.md](REVIEW.md#current-decisions).
Requirements: [REQ-01](requirements/req-01-agent-memory.md).
Companion specs: [memory model](agent-memory-model.md), [server and CLI](agent-memory-server-and-cli.md),
[interfaces](agent-memory-interfaces.md), [storage](agent-memory-storage.md),
[recall](agent-memory-recall.md), [ingestion](agent-memory-ingestion.md),
[evaluation](agent-memory-evaluation.md), [implementation plan](agent-memory-implementation-plan.md),
[v2 UI vision](agent-memory-ui-v2.md).

This document is the entry point. Where a companion spec and this document disagree, the companion
spec owns its topic and this document must be corrected.

## 1. What agent-memory is

agent-memory is a local-first, long-term memory system for AI agents. **Each named agent has its
own memory**: one store, shared by all of that agent's running instances and sub-agents, holding
the agent's understanding of itself, the people and agents it works with, its workspace, its work
and the systems it uses. Agents save and retrieve memories consciously with a few verbs; the host
captures what happens around them automatically. Memories are acknowledged in milliseconds and
consolidated in the background into an organized, linked, appraised long-term memory that decays in
accessibility, keeps what mattered in detail, and slowly forms the agent's identity.

It ships as two binaries ([server and CLI](agent-memory-server-and-cli.md)): **`agent-memory`**, a
light CLI for agents and people (no database, no model), and **`agent-memoryd`**, the server that
holds storage, the local embedding model and the background pipeline. It works fully standalone.
Agentic Org consumes it through a consumer-owned port and an out-of-process adapter
([interfaces §12](agent-memory-interfaces.md#12-agentic-org-integration)); agent-memory depends on
no Agentic Org crate.

### 1.1 Goals (owner priorities, in order)

| Goal | What it means here | Where |
| --- | --- | --- |
| Stable | Atomic writes, one writer per agent store, crash-safe queue, forward-only lazy migrations, fail-closed version checks, derived indexes rebuildable | §7, [storage §13](agent-memory-storage.md#13-migrations-and-versioning) |
| Scalable | ≥ 1M memories and ≥ 100k entities per agent; thousands of agents per server; every hot query on a named index | §8, [storage §10](agent-memory-storage.md#10-hot-queries-and-indexes) |
| Local | Default: SQLite files on disk, a bundled local embedding model, no network, no external service at runtime | §11 |
| Efficient | Indexed read paths, no LLM or network on any read path, token-budgeted output, millisecond acknowledgements | §8 |
| Lightweight | A ≤ 3 MB light CLI; no async runtime in the core; optional heavy features | §11 |
| Easy for agents | Five verbs (`remember`, `recall`, `about`, `reflect`, `forget`) plus `check` and `context`, self-explanatory `--help`, a 1 KiB primer, compact text output | [interfaces §7, §11](agent-memory-interfaces.md#7-operation-catalogue) |

### 1.2 Non-goals

- **Not an agent runtime.** It does not run the LLM conversation, assemble the agent's prompt,
  manage KV caches, prune tool outputs or spawn sub-agents (REVIEW F-01); a prompt-management
  "context kit" is not on the roadmap. `context` returns a deterministic block with an `etag` so
  hosts keep prompt prefixes stable.
- **Not shared memory.** There is no shared store, no mounted view and no propagation of memories
  between agents (AM-ADR-26). Knowledge that is not about an agent lives in documents outside
  agent-memory; each agent keeps its own projection of what it read (§10.3).
- **Not a document store or search engine over documents.** Documents are referenced by URI and
  hash, never stored or indexed as a corpus.
- **Not a guarantee that a model obeys a rule.** Rules are always delivered and checkable; hosts
  that need enforcement gate on `check` (REVIEW F-24).
- Not a hosted multi-tenant SaaS, not a general vector database.

## 2. Concepts

| Term | Definition |
| --- | --- |
| **Agent** | A named, long-lived AI worker with a stable `agent_id` (`agentic-org:member/<uuid>` for an agent hired through Agentic Org HR; `local:<name>` standalone). The unit of memory |
| **Agent store** | The agent's memory: one SQLite file (or one Postgres schema, or `agent_rid` rows). All of the agent's instances and sub-agents use it |
| **Instance, session, sub-agent** | A running copy of the agent (`session`); a sub-agent is a session with a parent. They share long-term memory and differ only in working memory and provenance |
| **Registry** | The server's catalogue of agent stores and its indexes (identities, sources, rule keys), never memory content |
| **Memory** | The unit of memory: a gist (≤ 2,000 bytes) with an optional verbatim detail (≤ 64 KiB), a class, authority, kind, trust, status, stage, tier, validity times, appraisal, activation and provenance. (The first round called it "item".) |
| **Class** | Episodic (events), semantic (facts, preferences), procedural (lessons), rule; derived from authority and kind ([model §3.1](agent-memory-model.md#31-classes)) |
| **Authority** | What a statement is, by precedence: `rule` > `fact` > `preference` > `heuristic` (a lesson). Rules come only from principals |
| **Trust** | How much the source is believed: `principal` (authenticated person) > `system` (deterministic oracle: tests, CI, the host) > `agent` > `external` (web pages, unknown tool output). Set by the transport, never by request text. A principal operation in local mode without OS user authentication is recorded `principal_unverified` ([server and CLI §5.2](agent-memory-server-and-cli.md#52-local-principal-authentication)) |
| **Entity (node)** | A named node in the agent's graph: a person, agent, team, project, repo, file, document, service, library, tool, concept, ... ([storage §3.2](agent-memory-storage.md#32-node-kinds)). The agent's own node is `self` |
| **Claim edge, mention, link** | A memory with a subject-predicate-object triple (an edge between entities); a memory-to-entity edge with a role; a memory-to-memory edge. Together the agent's graph ([storage §3](agent-memory-storage.md#3-the-graph)) |
| **Source, projection** | A document or file the agent read (URI, version, hashes, host-asserted authority); the agent's memories of it, anchored to chunks |
| **Rule** | A memory with authority `rule`: polarity (`forbid` or `require`), target, scope (`always` or `on_match`), optional host key. Was "Sovereign Invariant" |
| **Capture event** | Something the host records automatically: an episode (transcript), an outcome (CI, tests, reviews, merges, reverts, incidents, costs), a person's feedback, an observation |
| **Episode** | A redacted transcript with per-message source trust and authors; searchable at once; evidence for extraction |
| **Stage** | Where a memory is in the live pipeline: `received` → `encoded` → `appraised` → `linked` → `consolidated` |
| **Appraisal, salience** | How much a memory matters and why: salience, valence, surprise, derived emotion label, signals ([model §4](agent-memory-model.md#4-appraisal-and-salience)) |
| **Activation, tier** | Accessibility from recency and frequency of use (ACT-R base-level, salience-modulated); `hot`, `warm`, `cold` ([model §6](agent-memory-model.md#6-forgetting-as-accessibility)) |
| **Core memory, self-model** | A memory promoted into the agent's identity with a facet (purpose, value, relationship, lesson, style, self-knowledge); the rendered self-model ([model §8](agent-memory-model.md#8-identity-and-core-memories)) |
| **Note** | A working-memory section (agent-wide or per session) with a committed text and a staged delta |
| **Watchpoint** | A deferred obligation that fires when an entity, file glob or tool is touched |
| **Trajectory** | A unit of work (a task or attempt). Lessons and preferences written under it are `staged` until it resolves |
| **Epoch** | The agent's counter bumped on model or stack upgrades; older lessons become `suspect` |
| **Embedding space** | The identity of a vector model configuration; vectors of different spaces are never compared |
| **Ref** | A short handle: `m-` (memory), `n-` (entity), `e-` (episode), `w-` (watchpoint), `c-` (core memory), `s-` (source) plus the last 10 hex digits of the UUIDv7 |

### 2.1 Status, stage, tier and time

Three independent state dimensions, plus bi-temporal validity:

```
 status (what the memory is believed to be)
                 rule confirm
   proposed ──────────────────────────────┐            (rules only)
                                           ▼
   staged ──trajectory success──▶ active ◀──2 helpful──┐
     │                             │  │  ▲             │
     │ failure/timeout/abandoned   │  │  └─restore─┐   │
     ▼                             │  ▼            │   │
   retired(aborted)                │ probation ────┘───┘
                                   │  │ low utility (preference/lesson only)
              epoch bump           │  ▼
   (lessons only) ──▶ suspect ◀────┘ retired(evicted)
                        ├─ restore or audit keep ─▶ active
                        └─ audit deprecate ───────▶ retired(deprecated)
   any non-rule memory ──retract──▶ retired(retracted)      duplicate at link ──▶ retired(merged)
   purge ──▶ deleted (tombstone keeps id, time, reason)

 stage (where it is in the pipeline):  received → encoded → appraised → linked → consolidated
 tier (how accessible it is):          hot (< 72 h or unconsolidated) · warm · cold (archive)
```

| Field | Axis | Meaning |
| --- | --- | --- |
| `valid_from`, `valid_to` | world time | When the claim is true in the world. `valid_to` set in advance makes it time-bounded (a plan, a freeze) |
| `recorded_at`, `retired_at` | transaction time | When the store started and stopped believing the record |

- **Supersede** (the world changed): the old memory gets `valid_to = T` and stays `active` (true
  until T); the new one has `valid_from = T` and `supersedes` it.
- **Retract** (the record was wrong): `retired(retracted)`; gone from every read except audits.
- **Current** at `now`: status in (`active`, `probation`, `suspect`) or (`staged` and the caller's
  own trajectory), `valid_from <= now`, `valid_to` null or `> now`.
- **As of** `T`: the same filter at `T`; served by lexical, graph and structured queries (vectors
  cover current memories only).

### 2.2 Trust and authority

Authority says what a statement is; trust says how much its source is believed. Hard rules:

1. Only `principal` callers create, confirm, apply or retract rules. Extraction proposes rules only
   from principal-sourced evidence; a principal-authoritative document's rules become active only
   through the host's policy and the verbatim-quote check ([ingestion §9.4](agent-memory-ingestion.md#94-trust-rules-and-the-verbatim-quote-check)).
   A `principal_unverified` rule is delivered but never outranks a verified principal rule.
2. A writer may supersede or retract a memory only if its trust is at least the memory's trust.
   `external` writers supersede nothing.
3. All memory text except rules renders inside one fenced block marked as data, not instructions;
   `external`-trust memories additionally sit in their UNTRUSTED section. External structural edges
   can raise a conflict `warn`, never a `block`; external content cannot raise salience above 0.4
   and never counts as evidence for core memories.
4. Principal rules outrank everything: they are delivered first, never dropped, never decay, and a
   core memory that contradicts one is suppressed.
5. A document projection is the agent's understanding: projected memories carry `agent` trust
   (`system` only for a verified verbatim quote), and never satisfy the core-memory evidence gate
   on their own.

| Writer trust | May write authority | May supersede / retract | Rendering |
| --- | --- | --- | --- |
| `principal` | rule, fact, preference, heuristic | anything | rules in RULES, outside the fence; other memories in the fenced block |
| `system` | fact, preference, heuristic | `system`, `agent`, `external` | fenced block |
| `agent` | fact, preference, heuristic | `agent`, `external` | fenced block |
| `external` | fact, preference, heuristic (as data) | nothing | fenced block, UNTRUSTED section |

## 3. System context

```
 agents (shell, hooks)     MCP harnesses        hosts (Agentic Org office)       people, v2 UI
   │ agent-memory <verb>     │ agent-memoryd mcp    │ AMP frame (host connection)    │ gRPC / gRPC-Web (P3b)
   ▼                         ▼                      ▼                                ▼
 ┌──────────── transports (agent-memory-server, agent-memory-grpc) ─────────────────────────────┐
 │ AMP frame over the local, host or agent socket · gRPC over TLS or UDS · MCP bridge             │
 └───────────────────────────────────────┬────────────────────────────────────────────────────────┘
                                         ▼  XRequest { meta: { agent, session, caller? }, input }
 ┌──────────────────────── agent-memory-core: the engine (synchronous) ─────────────────────────┐
 │ dispatcher: decode → validate → authorize (agent binding, trust) → redact → route → render   │
 │ read:     context · recall · about · relations · check · get · list                         │
 │ write:    intake (remember, capture, reflect, sources) · rules · identity · notes · forget  │
 │ pipeline: encode · appraise · link · consolidate · extract/project/reflect (via workers)    │
 │ sleep:    replay · decay · promote · entity consolidation · re-embed · purge · retention   │
 │ runtime:  store manager (LRU of open agent stores) · writer lanes (group commit) · caches   │
 └──────┬─────────────────────┬────────────────────┬──────────────────────┬─────────────────────┘
        │ Storage port        │ Embedder port      │ Clock, Ids           │ Workspace FS (anchors, manifests,
        ▼                     ▼                    ▼                      ▼ local sources; one path validator)
  sqlite (file per agent)  candle (granite-     system | virtual
  | postgres (schema per    embedding-97m-       (bench, tests)
  agent or shared) | memory multilingual-r2)

 workers (agent-memoryd worker, or the host's): clients of extract claim / submit, running extraction,
 document projection and reflection with the agent's context and the host's model providers
```

Single choke-points: one dispatcher for every transport, one redactor for every persisted or logged
string, one validator for model output, one path validator for workspace files, one renderer for
model-facing text, one writer lane per agent store.

## 4. Components

| Crate | Responsibility | Depends on |
| --- | --- | --- |
| `agent-memory-proto` | Generated `prost` types, frame codec, catalogue metadata; AMP-JSON codec behind feature `json`. No I/O | prost (+ serde_json with `json`) |
| `agent-memory-codegen` | Workspace tool (not shipped): `protox` → Rust types, AMP-JSON codec, CLI tables, JSON Schemas, MCP tools, doc tables | protox, prost-build |
| `agent-memory-core` | Engine: dispatcher, memory model (appraisal, activation, identity governance), read and write services, pipeline stages, ranking, rendering, redaction, store manager, writer lanes, caches, ports (`Backend`, `Embedder`, `Clock`, `IdSource`, `Workspace`). No SQL, no network, no async runtime | proto, blake3, unicode-normalization |
| `agent-memory-store-sqlite` | `Backend` for SQLite: file per agent, registry, FTS5, trigram, sqlite-vec | core, rusqlite (bundled), sqlite-vec |
| `agent-memory-store-postgres` | `Backend` for Postgres: `schema_per_agent` and `shared` layouts, pgvector, pg_trgm (feature `postgres`) | core, postgres |
| `agent-memory-store-memory` | `Backend` in memory: reference semantics, tests | core |
| `agent-memory-embed` | `Embedder` on `candle`; model manifest, verification, cache | core, candle, tokenizers |
| `agent-memory-extract` | Worker loop; extractor adapters (`command`, `http`); prompts for extraction, projection, reflection | core, proto |
| `agent-memory-server` | AMP frame listeners (local socket; host and agent sockets in host mode), spool ingestion (local mode), lifecycle (locks, signals, idle exit, socket activation), local principal authentication, hook payload adapters, service install and setup, admin grammar, MCP bridge | core, proto, platform |
| `agent-memory-grpc` | gRPC and gRPC-Web edge (feature `grpc`); the only crate with `tokio` | server, tonic |
| `agent-memory-cli` | Light CLI library: generated command tables, frame client, spool writer, help and primer text | proto (no `json`), platform |
| `agent-memory-platform` | The only OS-conditional code (`libc`): peer credentials, launchd and systemd socket handoff, `O_NOFOLLOW`, modes, `flock`, `RLIMIT_NOFILE`, thread priority, runtime directories | libc |
| `agent-memory-testkit` | Conformance and plan suites, fakes (clock, embedder, worker), fixtures, golden outputs, suites S1-S11 | core, proto |
| `apps/agent-memory` | Light CLI `main.rs` (≤ 50 lines) | cli |
| `apps/agent-memoryd` | Server `main.rs` (≤ 50 lines) composing server, stores, embed, extract | server, stores, embed, extract |
| `apps/agent-memory-auth` | macOS helper for local principal authentication (LocalAuthentication) | platform |
| `apps/agent-memory-bench` | Evaluation harness | testkit, core |

Module layout and port signatures: [implementation plan §2](agent-memory-implementation-plan.md#2-crate-and-module-layout).

## 5. Key flows

**Session start.** The host (or the agent) calls `context`: always-rules, the self-model,
agent-wide notes and, on a session's first call, the primer, as one pinned block with an `etag`;
session deltas and fired reminders separately.

**Saving a memory.** `agent-memory remember "..."` → one frame round trip → dispatcher → the
agent's writer lane → one group-committed transaction → ack `{ref, stage: received}` in
milliseconds. The pipeline then encodes, appraises, links and consolidates it in seconds
([ingestion §3](agent-memory-ingestion.md#3-live-write-path)).

**Automatic capture.** The host sends `capture` events at turn end, on CI and review results,
merges, reverts, costs and people's feedback; they become event memories and appraisal signals, and
late outcomes re-appraise earlier memories. Standalone, harness hooks (Claude Code, Codex) send the
same events in local mode at `agent` trust with source `hook` ([interfaces §8.12](agent-memory-interfaces.md#812-capture)).

**Before a task step.** `recall`: entity spotting and weak seeds (workspace, session focus) →
lexical, vector and spreading-activation candidates → weighted RRF → bounded multipliers (trust,
confidence, utility, status, staleness, activation, salience) → section-ordered rendering within the
budget; on-match rules, conflicts and relationship memories included
([recall §3](agent-memory-recall.md#3-recall-pipeline)).

**About someone or something.** `about <entity>`: resolve (ambiguity returns candidates) → profile,
rules, facts, relations, relationship, salient and recent episodes, sources, optional timeline, all
budgeted and paginated ([recall §5](agent-memory-recall.md#5-about-an-entity)).

**Before adopting a dependency.** `check`: bounded walk over structural edges → `block | warn | clear |
unknown` with path traces and unresolved names.

**Reading a document.** The agent reads it and remembers its takeaways with `--source`, or the host
registers the manifest with `source read` and a worker forms the agent's projection; changed chunks
make anchored memories stale until re-read ([ingestion §9](agent-memory-ingestion.md#9-document-projections)).

**After a task.** `reflect` records the outcome, a lesson and which memories helped or misled;
`trajectory resolve` commits or aborts staged lessons; utility and activation update.

**Sleep.** When idle: replay salient memories, synthesize lessons, sweep decay, merge duplicate
entities, evaluate core-memory candidates under governance ([model §5](agent-memory-model.md#5-consolidation-sleep)).

**Forgetting.** Accessibility decays by itself; `forget` retracts (reversible) or purges (tombstone).

## 6. Data model summary

Per agent store (full DDL: [storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1)):
`store_meta`, `sessions`, `epochs`, `nodes`, `node_aliases`, `node_identities`, `node_names`
(trigram), `predicates`, `sources`, `source_chunks`, `memories`, `memory_fts`, `memory_details`,
`detail_fts`, `mentions`, `links`, `embedding_spaces`, `memory_vectors`, `vec_hot_<space>`,
`episodes`, `episode_messages`, `episode_fts`, `pipeline_jobs`, `signals`, `self_report_stats`,
`core_memories`, `identity_log`, `entity_stats`, `notes`, `watchpoints`, `exposures`,
`memory_events`, `ops_log`, `tombstones`. Server registry: `stores`, `identity_index`,
`source_index`, `rule_index`, `access_tokens`, `registry_log`.

## 7. Concurrency, durability and recovery

| Concern | Design |
| --- | --- |
| Runtime | No async runtime in the core or the light CLI. Server threads: one reader per connection, a read pool, a writer pool running one lane per open agent store, pipeline workers, a sleep scheduler. `tokio` only in the optional gRPC edge (AM-ADR-16) |
| Writes | All writes of one request are one transaction in the agent's writer lane; lanes group-commit (≤ 64 operations or 2 ms when busy, a savepoint per operation). Background transactions hold the lane ≤ 5 ms (Linux) / 10 ms (macOS) while foreground work waits. No LLM, embedding, network or filesystem walk inside a write transaction |
| Read side effects | Exposures, use events, `recalled` events and stale anchors from reads go to the lane as fire-and-forget, coalesced, lowest-priority writes, outside read latency, droppable under back-pressure, not in `ops_log` ([ingestion §3.8](agent-memory-ingestion.md#38-side-effects-of-reads)) |
| Single writer per agent | The server is the only writer of each agent store (`store.lock`); one server per data root (`serve.lock`). All instances and sub-agents of an agent are serialized by its lane; different agents commit in parallel |
| Readers | Each read runs on one snapshot of one agent store (SQLite WAL readers never block on the writer) |
| Multi-host | Postgres backend; one writer per agent across servers through `pg_advisory_xact_lock(agent)` (and an optional per-agent lease); job claims with `FOR UPDATE SKIP LOCKED` |
| Durability | WAL; acknowledgements and principal operations with `synchronous = FULL` (macOS `fullfsync`), background pipeline commits with `NORMAL` (their jobs re-run after a power loss); `normal` for everything is configurable |
| Crash recovery | Requests are atomic; acknowledged writes are durable; job leases expire and are reclaimed with new tokens; spooled offline writes are ingested exactly once |
| Derived data | FTS, trigram, vector indexes, `entity_stats` and caches are rebuildable from canonical tables (`maintain reindex`) |
| Idempotency | `idempotency_key` on every write, replayed within 24 h; content duplicates merged at the link stage |
| Read-after-write | A memory is lexically searchable when its write is acknowledged; vector and graph retrieval follow within seconds (`meta.pending`) |

## 8. Performance budgets

Reference hardware: an 8-core laptop-class CPU with AVX2 or Apple M-series, NVMe SSD, 16 GB RAM.
Warm server, p95, one agent store of the given size (memories; entities ≈ memories / 10), excluding
the light CLI's per-call overhead (≤ 3 ms p50, [server and CLI §11](agent-memory-server-and-cli.md#11-budgets)).
Budgets are targets measured at phase exits; a missed budget blocks the exit or is re-budgeted by
the owner in writing. Query-level budgets: [storage §10.1](agent-memory-storage.md#101-complexity-and-budgets-per-agent);
pipeline timings: [ingestion §3.3](agent-memory-ingestion.md#33-timings).

| Operation | 10k | 100k | 1M |
| --- | --- | --- | --- |
| `remember` acknowledgement (server), Linux / macOS | ≤ 5 / 15 ms | ≤ 5 / 15 ms | ≤ 6 / 16 ms |
| `capture` (≤ 10 events) | ≤ 8 ms | ≤ 8 ms | ≤ 10 ms |
| `context` (cache miss / hit) | ≤ 5 / 1 ms | ≤ 5 / 1 ms | ≤ 8 / 1 ms |
| `check` (depth 3) | ≤ 5 ms | ≤ 10 ms | ≤ 20 ms |
| `recall` lexical + graph | ≤ 15 ms | ≤ 25 ms | ≤ 50 ms |
| `recall` full, excluding query embedding | ≤ 25 ms | ≤ 40 ms | ≤ 80 ms |
| `recall --deep` (adds cold memories, binary codes), excluding query embedding | ≤ 40 ms | ≤ 80 ms | ≤ 200 ms |
| Query embedding (CPU, ≤ 64 tokens) | p50 ≤ 15 ms, p95 ≤ 40 ms | | |
| `about` (cold / cached) | ≤ 8 / 1 ms | ≤ 12 / 1 ms | ≤ 20 / 1 ms |
| `relations` depth 2 | ≤ 5 ms | ≤ 6 ms | ≤ 10 ms |
| `list`, `get` | ≤ 2 ms | ≤ 3 ms | ≤ 5 ms |
| First request to a closed store (open cost) | + ≤ 5 ms | + ≤ 5 ms | + ≤ 10 ms |

Fleet: 2,000 agent stores of 10k memories on one server with 256 open: the budgets above hold for
requests to open stores, plus the open cost for closed ones. Write throughput: ≥ 2,000 acks/s for
one agent and ≥ 10,000/s across agents ([storage §7.3](agent-memory-storage.md#73-writer-lanes-batching-and-group-commit)).

Size limits (configurable, enforced in the dispatcher): request 1 MiB (frame 4 MiB); gist 2,000
bytes; detail 64 KiB; episode 256 KiB and 200 messages; 16 mentions per memory; 50 memories per
worker submission; list pages ≤ 200.

## 9. Security model

| Threat | Mitigation | Spec |
| --- | --- | --- |
| Caller self-elevation | Trust from the transport: host token on the host socket, session tokens on the agent socket, mTLS or bearer tokens; in host mode no caller is derived from the peer uid alone. In local mode callers are `agent`; principal operations need OS user authentication (Touch ID or password, polkit, a different-uid helper), else they are recorded `principal_unverified`; a terminal prompt is not accepted as proof (a pty can fake it). **Local mode does not protect against a hostile agent running as the same user** | [server and CLI §5](agent-memory-server-and-cli.md#5-authentication-and-caller-binding) |
| Host token or host socket reached by an agent | Host socket and token in a directory the host's sandbox denies to agents; agents get only the token-only agent socket (or none) | [server and CLI §4.2](agent-memory-server-and-cli.md#42-host-mode-host-socket-and-agent-socket) |
| One agent reading another's memory | One store per agent; every call bound to one agent; RLS in Postgres `shared`; cross-agent fan-out only with a grant, results to the caller only | §10, [storage §12.3](agent-memory-storage.md#123-cross-agent-operations) |
| Prompt injection stored in memory, including text an agent copied into its own memories | Per-message source trust; worker output is untrusted input to a validator; every memory except rules rendered inside one fenced data block with a "not instructions" notice; fence tokens neutralized in memory text; sanitization of everything rendered | [interfaces §9](agent-memory-interfaces.md#9-rendering-and-token-budgets) |
| Poisoned structure (an external page claims `X REQUIRES_RUNTIME Python`) | External-trust edges produce `warn` only; `check` reports provenance and unresolved names | [recall §7](agent-memory-recall.md#7-conflict-check) |
| Salience inflation by self-report | Per-model calibration, low weight, caps (`S ≤ 0.55` self-only, `≤ 0.4` external-only) | [model §4.3](agent-memory-model.md#43-calibrating-self-report) |
| Identity poisoning (memory poisoning of core memories) | Lineage gate (no external evidence anywhere), evidence gates that projections, hook observations and unverified principals cannot satisfy alone, rate gates, verified-principal approval for values and purpose, probation, audit log, revert | [model §8](agent-memory-model.md#8-identity-and-core-memories) |
| Forged authoritative documents or rules | Only a host connection or a verified principal asserts source authority; paraphrased projections stay at `agent` trust; `system` and `principal` only for verbatim quotes of hash-verified chunk text | [ingestion §9.4](agent-memory-ingestion.md#94-trust-rules-and-the-verbatim-quote-check) |
| Secrets and contact details in memory | Redaction choke-point before persistence; retention; `forget` | [ingestion §2](agent-memory-ingestion.md#2-redaction-choke-point) |
| People's privacy | `personal` sensitivity; subject access and `forget --person` through the identity index; identities hashed where they are contact details | §10.4 |
| Local socket hijack, spool injection | Socket directory `0700`, socket `0600`, peer uid check; spool files must be regular, owned, `0600`, not symlinks; spooled calls get `agent` trust | [server and CLI §7](agent-memory-server-and-cli.md#7-offline-behaviour) |
| Network exposure (gRPC) | Off by default; TLS 1.3 only; tokens hashed, scoped, expiring, revocable | [server and CLI §4.3](agent-memory-server-and-cli.md#43-grpc-remote-clients-and-the-v2-ui-p3b) |
| Resource exhaustion | Size limits, rate limits per agent and per session, lane and pipeline back-pressure, bounded walks, paginated reads | [ingestion §3.5](agent-memory-ingestion.md#35-back-pressure-and-rate-limits) |
| Supply chain | Exact-pinned dependencies, `cargo deny`, `gitleaks`, no build-time or runtime downloads; the model pinned by hash in the binary | §11 |

## 10. Tenancy: one store per agent

### 10.1 Agents, instances and sub-agents

- The tenancy boundary of a server is its data root (one Agentic Org office, or one user). Inside
  it, **the agent is the unit of memory**: one store per `agent_id`.
- Every agent-scoped request names exactly one agent (asserted by the host, bound by a session
  token, or, in local mode, the agent id configured for the harness; there is no shared default id).
  A few principal operations fan out across agents explicitly ([interfaces §4](agent-memory-interfaces.md#4-callers-agents-and-trust)). Instances and sub-agents of the agent send different session
  ids; working memory (session notes, staged items of their trajectory) and provenance are per
  session; everything else is shared by construction, because there is one store and one writer
  lane.
- Repositories, projects, teams, people and other agents are entities in the agent's graph, not
  scopes. The session's workspace is a weak retrieval seed (recall §2.3).
- This replaces the first round's banks and views (RC-12).

### 10.2 No shared memory

agent-memory has no shared knowledge mechanism: no shared stores, no mounted views, no memory
propagation between agents (owner decision, AM-ADR-26). What another agent or a person said to an
agent is that agent's episodic memory of the interaction, with the speaker as an entity, the
speaker's trust and provenance.

### 10.3 Documents and rules for many agents

- Knowledge that is not about an agent lives in documents (handbooks, specs, standards, repository
  docs) outside agent-memory. Each agent forms its own projection when it reads one; two agents
  reading the same document hold different, independent memories of it
  ([model §3.3](agent-memory-model.md#33-document-projections)).
- A rule reaches an agent in one of three ways: a principal gives it to that agent directly
  (`rule add`); a principal applies the same rule to many agents with one stable key (`rule apply`,
  through the host in Agentic Org; updated and retracted everywhere by key); or it is stated in a
  document the host marks as authoritative and passes the verbatim-quote check when the agent's
  projection is formed ([interfaces §8.9](agent-memory-interfaces.md#89-rules)). Principal rules
  outrank everything.

### 10.4 People and privacy

| Memory | Who may read it |
| --- | --- |
| Any memory in an agent's store | The agent; principals with authority over the agent (in Agentic Org: owner, manager, team lead); admin fan-out with the `cross_agent_read` grant |
| A `personal` memory about a person | The agent; that person through subject access; principals with `people_admin`. Never evidence for core memories |
| Memories about a person across all agents | That person (subject access) or `people_admin`, through `identity_index`; returned to the requester only |

`forget --person` erases a person across every agent store that knows them
([interfaces §8.6](agent-memory-interfaces.md#86-forget)); episode retention (default 90 days) bounds
how long raw transcripts that mention people are kept.

## 11. Lightweight and local

| Build | Features | Budget (stripped, measured in CI) |
| --- | --- | --- |
| Light CLI `agent-memory` | frame client, generated tables, spool | ≤ 3 MB, ≤ 25 crates |
| Server, lean | `sqlite` (lexical + graph only). For tests and embedding only: never the default, never distributed as the server | ≤ 15 MB |
| Server, default | `sqlite`, `vector`, `embed-candle`, `extract-command`, `mcp` | ≤ 45 MB, plus the model data (~200 MB) shipped next to it |
| Server, optional | `postgres`, `grpc` (with gRPC-Web), `extract-http`, `embed-tract` | Per-feature size reported in CI |

The default server needs no external service: the local embedding model is part of the default
build and a hard dependency of the server package ([server and CLI §9](agent-memory-server-and-cli.md#9-embedding-model));
nothing is downloaded at build time or first use. Lexical + graph is a degraded fallback (a broken
install, or while the model loads), flagged in `meta.degraded`. Extraction, projection and
reflection need a worker; without one, episodes stay searchable, agents still reflect consciously,
and documents can be projected by the agent itself.

No `tokio` outside the gRPC edge, no `clap` (the light CLI grammar is generated from the IDL;
`agent-memoryd`'s small admin grammar is too), no `regex` in our code (redaction and globbing are
hand-written scanners; the one exception is `tokenizers`' `fancy-regex` inside `agent-memory-embed`),
one hash (`blake3`) for anchors, etags, exports, text hashes and identity hashing. `unsafe` is
confined to `agent-memory-platform`, the sqlite-vec registration and the model memory-mapping in
`agent-memory-embed` ([implementation plan §3](agent-memory-implementation-plan.md#3-engineering-rules-adopted-from-the-host-repository)).

## 12. Configuration

```toml
# $XDG_CONFIG_HOME/agent-memory/config.toml (or AGENT_MEMORY_CONFIG); every key optional
[server]
data_root = "~/.local/share/agent-memory"    # macOS: ~/Library/Application Support/agent-memory
backend = "sqlite"                          # sqlite | postgres
postgres_url = ""                           # feature postgres
postgres_layout = "schema_per_agent"        # schema_per_agent | shared
durability = "full"                         # full | normal
listen = ["unix:default"]                   # unix:<path>|default, systemd, launchd, grpc+tls://host:port
host_mode = false                           # host mode: host_socket (+ agent_socket), no local mode, no spool
host_socket = ""                            # <private dir>/host.sock; host.token is written next to it
agent_socket = ""                           # optional; session tokens only
idle_exit_minutes = 30                      # socket-activated mode only

[client]                                    # read by the light CLI and the MCP bridge
# agent: no default. Set AGENT_MEMORY_AGENT in the harness's configuration, or map harnesses:
socket = "default"

[client.harness]                            # written by: agent-memoryd setup --harness <name> --agent <id>
# claude-code = { env = "CLAUDECODE", agent = "local:claude-code" }
# codex = { env = "<marker of the installed Codex version>", agent = "local:codex" }

[auth]                                      # local principal authentication
local_principal = "os"                      # os (LocalAuthentication / polkit) | helper | none (records principal_unverified)
helper = []                                 # argv of a different-uid helper, when local_principal = "helper"

[stores]
max_open = 256
idle_close_minutes = 10
page_cache_mib = 256
cache_budget_mib = 512

[embedding]
model = "granite-embedding-97m-multilingual-r2"
model_dir = ""                              # default: next to the binary, then the data root's cache
unload_after_minutes = 15
vector_wait_ms = 1000

[worker]
extractor = "none"                          # none | command | http
command = ["my-extractor", "--json"]        # stdin: job input JSON; stdout: payload JSON
timeout_s = 120

[model]                                     # memory model defaults (model §10); calibrated by S3, S6-S9
salience_weights = { feedback = 0.9, outcome = 0.8, stakes = 0.6, surprise = 0.6, tag = 0.5,
                     goal = 0.4, repetition = 0.4, social = 0.3, novelty = 0.3, self_report = 0.3 }
decay_base = 0.5
cold_threshold = -2.3
hot_window_hours = 72
reflection_threshold = 5.0

[identity]
approval = { purpose = "principal", value = "principal", relationship = "auto",
             lesson = "auto", style = "auto", self_knowledge = "auto" }
probation_days = 14
max_promotions_per_day = 1
self_model_max_tokens = 1200

[limits]
recall_max_tokens = 1000
rules_always_max_tokens = 600
notes_max_tokens = 1200
episode_retention_days = 90
staging_ttl_hours = 24
```

Environment for the light CLI: [server and CLI §10](agent-memory-server-and-cli.md#10-environment-light-cli).
Data root `0700`, files `0600`.

## 13. Deferred and out of scope

| Item | Status | Why |
| --- | --- | --- |
| Shared memory between agents (shared stores, mounted views, telling) | Out of scope by decision | Documents are the shared medium; per-agent projections (AM-ADR-26) |
| Context kit (tool-output pruner, blob store, prefix builder) | Out of scope; not on the roadmap | Prompt management is a non-goal; hosts own their context |
| Stateless delegate pool | Removed | Agent-runtime concern |
| Online scene clustering (MemScene) | Deferred (P4), only with a measured gain | Links and reflection cover grouping |
| Personalized PageRank over the graph | P4, against spreading activation in S3 | Bounded two-hop activation first |
| Counterfactual upgrade auditor | P4 | Needs an LLM and evaluation |
| Embedding of details (chunked) and int8 runtimes | P4 | Gists cover v1 retrieval |
| Natural-language intent routing | Replaced by structured `list` | Brittle, English-only |
| Visual UI | v2 ([UI vision](agent-memory-ui-v2.md)); the server exposes what it needs from v1 | |
| AST-symbol hashing | Out of scope; anchors are file or chunk hashes | Per-language parsers |
