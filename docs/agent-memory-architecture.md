# agent-memory: architecture (master specification)

Status: design (revision of 2026-12-08, rounds 2 to 21; round 18: credential-only access and the recall deadline; round 19: §12 brought in line with P1a as built; round 21: the configuration file as built and `tls_rotate_window_s` in §12, B9's provisional capacity readings in §8). Current decisions: [REVIEW.md](REVIEW.md#current-decisions).
Requirements: [REQ-01](requirements/req-01-agent-memory.md).
Companion specs: [memory model](agent-memory-model.md), [server and CLI](agent-memory-server-and-cli.md),
[access](agent-memory-access.md), [interfaces](agent-memory-interfaces.md), [storage](agent-memory-storage.md),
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
holds storage, the local embedding model and the background pipeline. It works fully standalone and
is reachable over TLS as well as a local socket. Exactly two roles exist: an agent sees and writes
only its own memory; the admin sees and manages everything ([access](agent-memory-access.md)). Any
host, Agentic Org included, is an admin client of the admin management API; agent-memory knows
nothing about Agentic Org and depends on no Agentic Org crate
([interfaces §12](agent-memory-interfaces.md#12-agentic-org-integration)).

### 1.1 Goals (owner priorities, in order)

| Goal | What it means here | Where |
| --- | --- | --- |
| Stable | Atomic writes, one writer per agent store, crash-safe queue, forward-only lazy migrations, fail-closed version checks, derived indexes rebuildable | §7, [storage §13](agent-memory-storage.md#13-migrations-and-versioning) |
| Scalable | ≥ 1M memories and ≥ 100k entities per agent; thousands of agents per server; every hot query on a named index | §8, [storage §10](agent-memory-storage.md#10-hot-queries-and-indexes) |
| Local | Default: one SQLite file per agent (Turso later, behind the storage port; spike S-3), a local embedding model downloaded once on demand and pinned by hash, no external service at runtime | §11 |
| Efficient | Indexed read paths, no LLM or network on any read path, token-budgeted output, millisecond acknowledgements | §8 |
| Lightweight | A ≤ 3 MB light CLI; no async runtime in the core; optional heavy features | §11 |
| Easy for agents | Five verbs (`remember`, `recall`, `about`, `reflect`, `forget`) plus `check` and `context`, self-explanatory `--help`, a 1 KiB primer, compact text output, an agent identity file per agent in the repository | [interfaces §7, §11](agent-memory-interfaces.md#7-operation-catalogue) |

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
| **Agent** | A named, long-lived AI worker with a stable, opaque `agent_id` of 1 to 128 bytes of `[A-Za-z0-9_-]` (generated `agt_<ulid>`, or chosen by the admin, such as one derived from a host's member id; AM-ADR-79). The unit of memory |
| **Agent identity file** | `.agents/agent-memory/<handle>/agent-memory.json`, committed in a repository: handle, agent id, display name, server; no secrets. The same file anywhere means the same agent ([access §3](agent-memory-access.md#3-agent-identity-files)) |
| **Role** | Who may call what: `agent` (its own store only) or `admin` (everything). Nothing else ([access §2](agent-memory-access.md#2-roles)) |
| **Admin client** | A host (Agentic Org or any other) that manages agents with the admin credential and hands agent ids and credentials to its agents |
| **Agent store** | The agent's memory: one embedded-database file (or one Postgres schema, or `agent_rid` rows). All of the agent's instances and sub-agents use it |
| **Instance, session, sub-agent** | A running copy of the agent (`session`); a sub-agent is a session with a parent. They share long-term memory and differ only in working memory and provenance. A host may also use one session per conversation it relays (a replayed chat history, for example); the session then scopes that conversation's working memory and provenance |
| **Registry** | The server's catalogue of agent stores and its indexes (identities, sources, rule keys), never memory content |
| **Memory** | The unit of memory: a gist (≤ 2,000 bytes) with an optional verbatim detail (≤ 64 KiB), a class, authority, kind, trust, status, stage, tier, validity times, appraisal, activation and provenance. (The first round called it "item".) |
| **Class** | Episodic (events), semantic (facts, preferences), procedural (lessons), rule; derived from authority and kind ([model §3.1](agent-memory-model.md#31-classes)) |
| **Authority** | What a statement is, by precedence: `rule` > `fact` > `preference` > `heuristic` (a lesson). Rules come only from the admin |
| **Trust** | How much a memory's source is believed: `admin` (the admin's own statements) > `system` (deterministic oracle: tests, CI, a host's verdicts) > `person` (a person's words, author verified by an admin client) > `agent` > `external` (web pages, unknown tool output). Set by the connection, never by request text. Trust is about content, not access |
| **Entity (node)** | A named node in the agent's graph: a person, agent, team, project, repo, file, document, service, library, tool, concept, ... ([storage §3.2](agent-memory-storage.md#32-node-kinds)). The agent's own node is `self` |
| **Claim edge, mention, link** | A memory with a subject-predicate-object triple (an edge between entities); a memory-to-entity edge with a role; a memory-to-memory edge. Together the agent's graph ([storage §3](agent-memory-storage.md#3-the-graph)) |
| **Source, projection** | A document or file the agent read (URI, version, hashes, host-asserted authority); the agent's memories of it, anchored to chunks |
| **Rule** | A memory with authority `rule`: polarity (`forbid` or `require`), target, scope (`always` or `on_match`), optional host key. Was "Sovereign Invariant" |
| **Capture event** | Something the host records automatically: an episode (transcript), an outcome (CI, tests, reviews, merges, reverts, incidents, costs), a person's feedback, an observation |
| **Episode** | A redacted transcript with per-message source trust and authors; searchable at once; evidence for extraction |
| **Stage** | Where a memory is in the live pipeline: `received` → `encoded` → `appraised` → `linked` → `consolidated` |
| **Appraisal, salience** | How much a memory matters and why: salience, valence, surprise, derived emotion label, signals ([model §4](agent-memory-model.md#4-appraisal-and-salience)) |
| **Activation, tier** | Accessibility from recency and frequency of use (ACT-R base-level, salience-modulated); `hot`, `warm`, `cold` ([model §6](agent-memory-model.md#6-forgetting-as-accessibility)) |
| **Core memory, self-model** | A memory that became part of the agent's identity, emerging from its memories with a recorded lineage, with a facet (purpose, value, relationship, lesson, style, self-knowledge); the rendered self-model ([model §8](agent-memory-model.md#8-identity-and-core-memories)) |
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
  until T); the new one has `valid_from = T` and `supersedes` it. When T equals the old memory's
  own `valid_from` (both written at the same instant), the old memory is valid at no instant and
  stays in history; a replacement that starts before the memory it replaces is refused
  ([ingestion §14](agent-memory-ingestion.md#14-direct-write-semantics)).
- **Retract** (the record was wrong): `retired(retracted)`; never returned by `recall`, `about`,
  `relations`, `check` or `context`; `get` by ref shows it with its status, and `list` only when
  asked for retired statuses (audits).
- **Current** at `now`: status in (`active`, `probation`, `suspect`) or (`staged` and the caller's
  own trajectory), `valid_from <= now`, `valid_to` null or `> now`.
- **Future validity.** A memory whose `valid_from` is later than now is not current until then:
  `recall` and `about` do not return it yet, while `list` with `as_of` or `valid_between` in the
  future does. An upcoming plan the agent should recall now is written as current (the default
  `valid_from` = now), with its dates in the text and `valid_to` at the plan's end, so it is recalled
  at once and expires on time.
- **As of** `T`: the same filter at `T`; served by lexical, graph and structured queries (vectors
  cover current memories only).

### 2.2 Trust and authority

Authority says what a statement is; trust says how much its source is believed; roles
([access §2](agent-memory-access.md#2-roles)) say who may call what. Hard rules:

1. Only the admin creates, confirms, applies or retracts rules. Extraction only *suggests* rules,
   from `admin`- or `person`-sourced evidence (the admin confirms a suggestion or it stays a
   suggestion); an admin-authoritative document's rules become active only through the source's
   policy and the verbatim-quote check ([ingestion §9.4](agent-memory-ingestion.md#94-trust-rules-and-the-verbatim-quote-check)).
2. A writer may supersede or retract a memory only if its trust is at least the memory's trust.
   `external` writers supersede nothing.
3. All memory text except rules renders inside one fenced block marked as data, not instructions;
   `external`-trust memories additionally sit in their UNTRUSTED section. External structural edges
   can raise a conflict `warn`, never a `block`; external content cannot raise salience above 0.4
   and never counts as evidence for core memories.
4. Admin rules outrank everything: they are delivered first, never dropped, never decay, and a core
   memory that contradicts one is suppressed.
5. A document projection is the agent's understanding: projected memories carry `agent` trust
   (`system` only for a verified verbatim quote), and never satisfy the core-memory evidence gate
   on their own.

| Writer trust | Who writes it | May write authority | May supersede / retract | Rendering |
| --- | --- | --- | --- | --- |
| `admin` | The admin (directly or through an admin client) | rule, fact, preference, heuristic | anything | rules in RULES, outside the fence; other memories in the fenced block |
| `system` | An admin client relaying deterministic results | fact, preference, heuristic | `system`, `person`, `agent`, `external` | fenced block |
| `person` | An admin client relaying a person's words with a verified author | fact, preference, heuristic | `person`, `agent`, `external` | fenced block |
| `agent` | The agent (any agent credential), harness hooks | fact, preference, heuristic | `agent`, `external` | fenced block |
| `external` | Fetched content (marked by the agent or relayed by an admin client) | fact, preference, heuristic (as data) | nothing | fenced block, UNTRUSTED section |

## 3. System context

```
 agents (shell, hooks)     MCP harnesses        admin clients (hosts, the owner)   browser UI, scripts, non-Rust
   │ agent-memory <verb>     │ agent-memoryd mcp    │ AMP frame (admin credential)     │ HTTP/JSON + SSE (P3b)
   ▼                         ▼                      ▼                                  ▼
 ┌──────────── transports (agent-memory-server, agent-memory-http) ─────────────────────────────┐
 │ AMP frame over TLS or the Unix socket · HTTP/JSON on the TLS port (ALPN) · MCP bridge          │
 └───────────────────────────────────────┬────────────────────────────────────────────────────────┘
                                         ▼  XRequest { meta: { agent, session, caller? }, input }
 ┌──────────────────────── agent-memory-core: the engine (synchronous) ─────────────────────────┐
 │ dispatcher: decode → authenticate → authorize (role, agent binding, trust) → redact → route → render │
 │ read:     context · recall · about · relations · check · get · list                         │
 │ write:    intake (remember, capture, reflect, sources) · rules · identity · notes · forget  │
 │ pipeline: encode · appraise · link · consolidate · extract/project/reflect (via workers)    │
 │ sleep:    replay · decay · identity · entity consolidation · re-embed · purge · forget jobs │
 │ runtime:  store manager (LRU of open agent stores) · writer lanes (group commit) · caches   │
 └──────┬─────────────────────┬────────────────────┬──────────────────────┬─────────────────────┘
        │ Storage port        │ Embedder port      │ Clock, Ids           │ Workspace FS (anchors, manifests,
        ▼                     ▼                    ▼                      ▼ local sources; one path validator)
  sqlite (file per agent; candle + our      system | virtual
  Turso later) | postgres  ModernBERT port    (bench, tests)
  | memory                 (granite-97m-r2)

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
| `agent-memory-core` | Engine: dispatcher, memory model (appraisal, activation, identity formation and gates), read and write services, pipeline stages, ranking, rendering, redaction, store manager, writer lanes, caches, ports (`Backend`, `Embedder`, `Clock`, `IdSource`, `Workspace`). No SQL, no network, no async runtime | proto, blake3, unicode-normalization |
| `agent-memory-store-sqlite` | The embedded `Backend`: file per agent, registry, FTS5 lexical and trigram indexes, canonical vectors and binary codes (vector search runs in the core over resident codes; no sqlite-vec). A Turso backend may join later (storage §7.0) | core, rusqlite (bundled) |
| `agent-memory-store-postgres` | `Backend` for Postgres: `schema_per_agent` and `shared` layouts, pgvector, pg_trgm (feature `postgres`) | core, postgres |
| `agent-memory-store-memory` | `Backend` in memory: reference semantics, tests | core |
| `agent-memory-embed` | `Embedder` on `candle` with our own ModernBERT port (f32), safe `pread` loader, tokenizer; model manifest, verification, cache | core, candle-core, candle-nn, tokenizers (not candle-transformers) |
| `agent-memory-extract` | Worker loop; extractor adapters (`command`, `http`); prompts for extraction, projection, reflection | core, proto |
| `agent-memory-server` | AMP frame listeners (Unix socket and TLS), authentication (tokens, device and admin key proofs; credentials only, no OS-user checks beyond the Unix socket's peer-uid hygiene), enrollment, lifecycle (locks, signals), model download, hook payload adapters, setup, admin grammar, MCP bridge | core, proto, platform, rustls |
| `agent-memory-http` | HTTP/JSON API edge (feature `http`, P3b): routes generated from the IDL, AMP-JSON bodies, Server-Sent Events, browser sessions; owns the TLS port's acceptor when enabled and hands ALPN `amp/1` connections to the frame reader; the only crate with `tokio` | server, axum, hyper, tokio, tokio-rustls |
| `agent-memory-cli` | Light CLI library: generated command tables, identity files and resolution, credentials (keystores, tokens), frame client over the Unix socket or TLS, spool writer and replay, help and primer text | proto (no `json`), platform, rustls |
| `agent-memory-platform` | The only OS-conditional code (`libc`, Security.framework): peer credentials, keystores (login Keychain items, the kernel keyring token cache by raw system calls, `0600` key files; TPM in the `agent-memory-keys` helper from P2; no signed-build features), `O_NOFOLLOW`, modes, `flock`, `RLIMIT_NOFILE`, thread priority, runtime directories | libc |
| `agent-memory-testkit` | Conformance and plan suites, fakes (clock, embedder, worker), fixtures, golden outputs, suites S1-S11 | core, proto |
| `apps/agent-memory` | Light CLI `main.rs` (≤ 50 lines) | cli |
| `apps/agent-memoryd` | Server `main.rs` (≤ 50 lines) composing server, stores, embed, extract | server, stores, embed, extract |
| `apps/agent-memory-keys` | Keystore helper (P2): TPM 2.0 device keys (`tss-esapi`, which links `libtss2` and OpenSSL's `libcrypto`); FIDO2 admin keys (CTAP2 through libfido2) may join it later as optional hardening; spawned by the light CLI only for token renewals (and FIDO2 admin commands if they come), so the light CLI links no C library ([access §6.2](agent-memory-access.md#62-device-keys)) | platform, tss-esapi (libfido2 only if FIDO2 is added) |
| `apps/agent-memory-auth` | Signed macOS helper for Secure Enclave keys (and Touch ID for admin keys, optional hardening): **later "signed builds" milestone**, not built in P0-P1b (owner decision, OQ-5) | platform |
| `apps/agent-memory-bench` | Evaluation harness | testkit, core |

Module layout and port signatures: [implementation plan §2](agent-memory-implementation-plan.md#2-crate-and-module-layout).

## 5. Key flows

**Session start.** The host (or the agent) calls `context`: always-rules, the self-model,
agent-wide notes as one pinned block with an `etag`, and on a session's first call the primer;
session deltas, fired reminders and the primer separately (the primer is outside the pinned
block and its `etag`).

**Saving a memory.** `agent-memory remember "..."` → one frame round trip → dispatcher → the
agent's writer lane → one group-committed transaction → ack `{ref, stage: received}` in
milliseconds. The pipeline then encodes, appraises, links and consolidates it in seconds
([ingestion §3](agent-memory-ingestion.md#3-live-write-path)).

**Automatic capture.** The host sends `capture` events at turn end, on CI and review results,
merges, reverts, costs and people's feedback; they become event memories and appraisal signals, and
late outcomes re-appraise earlier memories. Standalone, harness hooks (Claude Code, Codex) send the
same events with the agent's credential at `agent` trust with source `hook` ([interfaces §8.12](agent-memory-interfaces.md#812-capture)).

**Before a task step.** `recall`: entity spotting and weak seeds (workspace, session focus) →
lexical, vector and spreading-activation candidates → weighted RRF → bounded multipliers (trust,
confidence, utility, status, staleness, activation, salience) → section-ordered rendering within the
budget; rules matched by explicit, spotted and touched seeds or by the conflict walk, conflicts and
relationship memories included; the same result typed for hosts that do not render text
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
entities, form and evolve identity facets through their gates ([model §5](agent-memory-model.md#5-consolidation-sleep)).

**Forgetting.** Accessibility decays by itself; memories are kept until the agent is told to
forget: `forget` retracts (reversible) or purges (tombstone); forgetting a person pseudonymises them
and keeps everything learned ([ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation)).

**Identity.** Facets form and evolve from memories in the sleep cycle, each change with its
lineage; the admin follows the change feed and can edit or revert ([model §8](agent-memory-model.md#8-identity-and-core-memories)).

## 6. Data model summary

Per agent store (full DDL: [storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1)):
`store_meta`, `sessions`, `epochs`, `nodes`, `node_aliases`, `node_identities`, `node_names`
(trigram), `predicates`, `sources`, `source_chunks`, `memories`, `memory_fts`, `memory_details`,
`detail_fts`, `mentions`, `links`, `embedding_spaces`, `memory_vectors`, `memory_codes` (binary codes),
`episodes`, `episode_messages`, `episode_fts`, `pipeline_jobs`, `signals`, `self_report_stats`,
`core_memories`, `identity_log`, `identity_lineage`, `entity_stats`, `notes`, `watchpoints`,
`exposures`, `mention_spans`, `forget_log`, `memory_events`, `ops_log`, `tombstones`. Server
registry: `stores`, `identity_index`, `source_index`, `rule_index`, `devices`, `enrollments`,
`access_tokens`, `admin_credentials`, `auth_log`, `registry_log`.

## 7. Concurrency, durability and recovery

| Concern | Design |
| --- | --- |
| Runtime | No async runtime in the core or the light CLI. Server threads: one reader per connection, a read pool, a writer pool running one lane per open agent store, pipeline workers, a sleep scheduler. `tokio` only in the optional HTTP edge (AM-ADR-16, AM-ADR-49) |
| Writes | All writes of one request are one transaction in the agent's writer lane; lanes group-commit what is queued (≤ 64 operations, no collection window, a savepoint per operation) and hand the transaction to a durable commit off the CPU threads, many in flight: by default `FULL` commits on a commit pool of up to 64 threads, optionally `NORMAL` commits and a WAL-sync stage if the reference bench shows a clear gain; the acknowledgements follow the durable commit, and a writer thread never waits on an fsync ([storage §7.3](agent-memory-storage.md#73-writer-lanes-batching-and-group-commit)). Background transactions hold the lane ≤ 5 ms (Linux) / 10 ms (macOS) while foreground work waits. No LLM, embedding, network or filesystem walk inside a write transaction |
| Read side effects | Exposures, use events, `recalled` events and stale anchors from reads go to the lane as fire-and-forget, coalesced, lowest-priority writes, outside read latency, droppable under back-pressure, not in `ops_log` ([ingestion §3.8](agent-memory-ingestion.md#38-side-effects-of-reads)) |
| Single writer per agent | The server is the only writer of each agent store (`store.lock`); one server per data root (`serve.lock`). All instances and sub-agents of an agent are serialized by its lane; different agents commit in parallel |
| Readers | Each read runs on one snapshot of one agent store (WAL readers never block on the writer) |
| Multi-host | Postgres backend; one writer per agent across servers through `pg_advisory_xact_lock(agent)` (and an optional per-agent lease); job claims with `FOR UPDATE SKIP LOCKED` |
| Durability | WAL. Nothing that answers a caller (an acknowledgement, an admin operation, an idempotency row, a spool replay) is released before its commit is durable (a `FULL` commit, or the WAL-sync stage's sync with its directory and inode rules; macOS `F_FULLFSYNC`); background pipeline commits use `NORMAL` without waiting (their jobs re-run after a power loss). Power loss tested by spike S-7 with LazyFS: 0 of 36,944 acknowledged operations lost in 60 faults; lost metadata and torn sectors are covered by a block-level test ([evaluation §5](agent-memory-evaluation.md#5-performance-benchmarks)). `normal` for everything is configurable, and then acknowledgements are not power-loss safe |
| Crash recovery | Requests are atomic; acknowledged writes are durable; job leases expire and are reclaimed with new tokens; spooled offline writes are replayed by the light CLI exactly once |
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
| `remember` acknowledgement (server, Linux) with 100 agents writing one at a time at 2,000 acks/s in total | ≤ 10 ms | ≤ 10 ms | ≤ 12 ms |
| `capture` (≤ 10 events) | ≤ 8 ms | ≤ 8 ms | ≤ 10 ms |
| `context` (cache miss / hit) | ≤ 5 / 1 ms | ≤ 5 / 1 ms | ≤ 8 / 1 ms |
| `check` (depth 3) | ≤ 5 ms | ≤ 10 ms | ≤ 20 ms |
| `recall` lexical + graph | ≤ 15 ms | ≤ 25 ms | ≤ 80 ms |
| `recall` full, excluding query embedding | ≤ 25 ms | ≤ 40 ms | ≤ 100 ms |
| `recall` full with the vector branch in time (query embedded from its first ≤ 32 tokens) | ≤ 65 ms | ≤ 70 ms | (deadline rule) |
| `recall` full, deadline-driven, any query ≤ 512 tokens (call read to `Result`; `vector_late` when the vector branch misses the cut-off) | ≤ 80 ms | ≤ 80 ms | ≤ 100 ms |
| **`recall` end to end: light CLI in a sandbox, fresh process, `tls://`, same host (A1a-9)** | **≤ 99 ms** | **≤ 99 ms** | about 110 ms, not gated |
| `recall --deep` (adds cold memories, binary codes), excluding query embedding | ≤ 40 ms | ≤ 80 ms | ≤ 200 ms |
| Query embedding (CPU, 2 threads), ≤ 16 / ≤ 32 (the query cap) / ≤ 64 tokens | p50 ≤ 30 / 40 / 60 ms, p95 ≤ 45 / 55 / 80 ms | (independent of store size) | |
| `about` (cold / cached) | ≤ 8 / 1 ms | ≤ 12 / 1 ms | ≤ 20 / 1 ms |
| `relations` depth 2 | ≤ 5 ms | ≤ 6 ms | ≤ 10 ms |
| `list`, `get` | ≤ 2 ms | ≤ 3 ms | ≤ 5 ms |
| First request to a closed store, file in the OS page cache (warm open) | + ≤ 5 ms | + ≤ 5 ms | + ≤ 10 ms |
| First request to a closed store, file not cached (cold open) | + ≤ 25 ms | + ≤ 30 ms | + ≤ 50 ms |

**Recall plans to a deadline** (round 18, RC-72, [recall §3.5](agent-memory-recall.md#35-deadline-driven-recall)).
`recall` starts the query embedding at once and runs the lexical and graph generators while it
computes; the query is embedded from its first 32 tokens. At the cut-off (the deadline, 80 ms by
default or `RequestMeta.deadline_ms`, less a 4 ms fusion reserve: A13 measured fuse + pack at p99.9 2.2 ms, max 3.4 ms; it was 15 ms) it fuses what is done and leaves
out a late vector branch (`vector_late`, at most 5 % of recalls at 10k and 100k). The rows "with the
vector branch in time" are the 32-token embedding's p95 budget (55 ms) plus the vector generator
(storage H17) and fusion. End to end, the light CLI (≤ 6 ms p95) and the sandbox's network hop
(≤ 3 ms) leave a 10 ms margin under 99 ms. A repeated query hits the per-store query-embedding cache
([storage §11](agent-memory-storage.md#11-server-side-caches)) and skips the embedding; a late
embedding still fills it. Saving a memory never waits for an embedding. A remote link adds 3 round
trips per fresh CLI process; sandboxed agents use a server on the same host.

**Recall at 1M memories** (owner re-budget, rounds 10 and 11). A real question's rarer terms still
match a median of 21k rows, which FTS5 scores without pruning: H16 ≤ 70 ms p95 for such queries
(spike S-6 re-timed 65.7 ms mixed and 68.8 ms rare-only with 300 questions,
[storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3)),
so `recall` lexical + graph is ≤ 80 ms (from 50). The other rows follow from the branches, which run
in parallel: the lexical generator; the query embedding then the vector generator (H17 22.7 ms p95
at 1M); the graph generator, which starts from the top of both lists; then fusion and packing,
about 10-15 ms (the gap between the lexical + graph and full rows at 10k and 100k). Full `recall`
without the embedding is lexical + graph plus fusion: about 95 ms, **≤ 100 ms (from 80; 80 no
longer holds)**. With a ≤ 16-token embedding (45 ms p95) the vector branch (about 68 ms) is as long
as the lexical one, and the p95 of the slower of two near-equal branches is above either's, so
**≤ 110 ms (from 95)**. With a ≤ 64-token embedding (80 ms) the vector branch (about 103 ms) is the
longer one, and ≤ 130 ms still holds. Run serially, the generators would need about 120 ms
without the embedding. **Round 18 replaces the 110 and 130 ms rows by the deadline rule**: recall
waits for the lexical and graph generators (≤ 80 ms) and leaves out a vector branch that is still
running, so full `recall` at 1M is ≤ 100 ms p95 for any query length, about 110 ms end to end. The
99 ms end-to-end target holds at 1M only once lexical + graph fit the 76 ms cut-off (an open owner
item). `--deep` at 1M (≤ 200 ms) is unchanged. The embedding budgets come from spike S-2, measured on a shared
4-vCPU VM where `candle` ran its AVX2 kernels; they are expected to hold on an AVX2 laptop (an
estimate) and are unmeasured on Apple Silicon (an implementation-plan check).

Fleet: 2,000 agent stores of 10k memories on one server with 256 open: the budgets above hold for
requests to open stores, plus the open cost for closed ones. A fleet larger than RAM (2,000 × 10k
memories is about 24-30 GB without vectors) makes most closed-store requests cold opens: spike S-7
measured +3.2 / 4.2 ms p50 / p95 warm, +21 / 76 ms cold and 12-20 ms p50, 26-78 ms p95 for
closed-store requests in a Zipf mix, on a virtual disk whose random reads take 0.3-1 ms. The cold
budget assumes NVMe random reads and a prefetch of the schema and FTS structure on open; it is
re-measured on the reference runner, not loosened before. Hit rates with 256 of 2,000 stores open:
45 / 66 / 82 % at Zipf 0.8 / 1.0 / 1.2. Write throughput: ≥ 2,000 acks/s for one agent and
≥ 10,000/s across 100 agents with one writer each
([storage §7.3](agent-memory-storage.md#73-writer-lanes-batching-and-group-commit)); every
fsync-bound budget is re-measured on the reference runner's NVMe. P1b's B9 built the fleet,
capacity and block-level benches (round 21); its first capacity readings on the loaded shared VM,
708 acks/s for one agent with 16 clients and 428 acks/s across 100 agents, are provisional and not
a verdict: B9 re-runs them on a quiet VM, and the budgets are judged on the reference runner (D2).

Size limits (configurable, enforced in the dispatcher): request 1 MiB (frame 4 MiB); gist 2,000
bytes; detail 64 KiB; episode 256 KiB and 200 messages; 16 mentions per memory; 50 memories per
worker submission; list pages ≤ 200.

## 9. Security model

The threat model per deployment is in [access §8](agent-memory-access.md#8-threat-model).

| Threat | Mitigation | Spec |
| --- | --- | --- |
| Caller self-elevation | Two roles from credentials, never from request text: agent credentials are bound to one agent and write at `agent` trust; only admin credentials assert other trust (`act_as`, `content_trust`, `attribution` are refused on agent connections) | [access §2](agent-memory-access.md#2-roles) |
| Credential theft and reuse | Device keys per (machine, agent), non-exportable where hardware allows (TPM; the Secure Enclave with signed builds later), in the login Keychain on unsigned macOS; challenge-response bound to the TLS session; short-lived, revocable, audited access tokens; no secret in identity files | [access §6](agent-memory-access.md#6-credentials) |
| Agents performing admin operations | **Admin is whoever holds an admin credential** (round 18): the owner admin key file from `agent-memoryd init`, or a host's service admin key in its private directory, which the host's sandbox hides from agents. Every admin action is in `auth_log` with the credential id. No OS-level presence check: **without a sandbox, a same-OS-user agent can read the key and the store files**, and the server does not pretend otherwise; standalone, this protects against accidents and content-borne injection, not against a hostile agent running as the same user | [access §6.5](agent-memory-access.md#65-admin-credentials) |
| One agent reading another's memory | One store per agent; every call bound to one agent by its credential; RLS in Postgres `shared`; fan-out only for the admin; real isolation needs a host sandbox with injected per-agent tokens or a broker | §10, [access §8](agent-memory-access.md#8-threat-model) |
| Network attackers, wrong server | TLS 1.3 only (`rustls` + `ring`), no plaintext listener, a token on every TCP connection, the server's key pinned (SPKI SHA-256) in identity files, the server id checked on every connection; no session tickets or 0-RTT (no replayable early data) | [server and CLI §4.3](agent-memory-server-and-cli.md#43-tls) |
| Prompt injection stored in memory, including text an agent copied into its own memories | Per-message source trust; worker output is untrusted input to a validator; every memory except rules rendered inside one fenced data block with a "not instructions" notice; fence tokens neutralized in memory text; sanitization of everything rendered | [interfaces §9](agent-memory-interfaces.md#9-rendering-and-token-budgets) |
| Poisoned structure (an external page claims `X REQUIRES_RUNTIME Python`) | External-trust edges produce `warn` only; `check` reports provenance and unresolved names | [recall §7](agent-memory-recall.md#7-conflict-check) |
| Salience inflation by self-report | Per-agent calibration, low weight, caps (`S ≤ 0.55` self-only, `≤ 0.4` external-only) | [model §4.3](agent-memory-model.md#43-calibrating-self-report) |
| Identity poisoning (memory poisoning of core memories) | Lineage gate (no external content anywhere in a facet's lineage), evidence gates that projections and hook observations cannot satisfy alone, rate and drift gates, probation, lineage on every change, the admin's change feed, edits and exact reverts | [model §8](agent-memory-model.md#8-identity-and-core-memories) |
| Forged authoritative documents or rules | Only admin connections register sources and assert their authority; paraphrased projections stay at `agent` trust; `system` and `admin` only for verbatim quotes of hash-verified chunk text | [ingestion §9.4](agent-memory-ingestion.md#94-trust-rules-and-the-verbatim-quote-check) |
| Secrets and contact details in memory | Redaction choke-point before persistence; `forget` | [ingestion §2](agent-memory-ingestion.md#2-redaction-choke-point) |
| People's privacy | `personal` sensitivity; forgetting a person pseudonymises them per agent store (admin fan-out by identity); identities hashed where they are contact details | §10.4 |
| Local socket hijack, spool tampering | Socket directory `0700`, socket `0600`, peer uid check; the spool holds no credential and is replayed by the client with its own credential; spool files must be regular, owned, `0600`, not symlinks | [server and CLI §7](agent-memory-server-and-cli.md#7-offline-behaviour) |
| Resource exhaustion | Size limits, rate limits per agent and per session, enrollment limits, lane and pipeline back-pressure, bounded walks, paginated reads | [ingestion §3.5](agent-memory-ingestion.md#35-back-pressure-and-rate-limits) |
| Supply chain | Exact-pinned dependencies (`candle` and `tokenizers` exactly, guarded by the reference-vector and token-parity tests), `cargo deny`, `gitleaks`, no build-time downloads (hence not `ort`'s default build); the model is the only runtime download, pinned by hash in the binary and verified while streaming from any mirror; its `LICENSE` and `NOTICE` are ours (the upstream repository has none) | §11 |

## 10. Tenancy: one store per agent

### 10.1 Agents, instances and sub-agents

- The tenancy boundary of a server is its data root (one Agentic Org office, or one user). Inside
  it, **the agent is the unit of memory**: one store per `agent_id`.
- Every agent-scoped request names exactly one agent: fixed by an agent credential, or named by an
  admin. The light CLI finds it from the repository's agent identity files or an explicit choice,
  and fails with `ambiguous_agent` rather than guess ([access §4](agent-memory-access.md#4-identity-resolution)).
  A few admin operations fan out across agents explicitly ([interfaces §4](agent-memory-interfaces.md#4-roles-agents-and-trust)). Instances and sub-agents of the agent send different session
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
- A rule reaches an agent in one of three ways: the admin gives it to that agent directly
  (`rule add`); the admin applies the same rule to many agents with one stable key (`rule apply`,
  for example through a host; updated and retracted everywhere by key); or it is stated in a
  document an admin client marks as authoritative and passes the verbatim-quote check when the
  agent's projection is formed ([interfaces §8.9](agent-memory-interfaces.md#89-rules)). Admin
  rules outrank everything.

### 10.4 People and privacy

| Memory | Who may read it |
| --- | --- |
| Any memory in an agent's store, including `personal` memories | The agent and the admin. There is no other reader: no managers, teams or grants (owner decision, OQ-3) |
| Memories about a person across agents | The admin, through `identity_index` and per-agent reads; results go to the admin only |

- `personal` memories (private matters, performance feedback about a person) are never evidence for
  core memories.
- Memories are kept until the agent is told to forget. Forgetting a person is per agent store (the
  admin can fan out by identity) and **pseudonymises** them: the person becomes a stable placeholder
  ("Person A (forgotten)"), names, aliases, identity links and identifying attributes are removed,
  name mentions in memory and episode text are redacted, and every memory, lesson and relationship
  from the interactions is kept ([ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation)).
- Pseudonymised data may still be re-identifiable from context.

## 11. Lightweight and local

| Build | Features | Budget (stripped, measured in CI) |
| --- | --- | --- |
| Light CLI `agent-memory` | AMP frame client over the Unix socket and TCP + TLS 1.3 (`rustls` + `ring`), keystores, generated tables (`lexopt`), spool; `opt-level = "z"` | ≤ 3 MB (target 2 MB), ≤ 25 linked crates (S-1: 1.18 MB, 16 linked) |
| Server, lean | embedded backend, lexical + graph only. For tests and embedding only: never the default, never distributed as the server | ≤ 15 MB |
| Server, default | embedded backend, `vector`, `embed-candle`, `extract-command`, `mcp`, TLS; from P3b also `http` (the HTTP/JSON API, off in the configuration until `http.enabled`) | ≤ 45 MB (the embedding path adds 6.45 MB), plus ≤ 6 MB for `http`; the model (220.2 MB) is downloaded on first start into the data directory, not shipped |
| Server, optional | `postgres`, `extract-http`, `embed-ort` (the owner-selectable alternative runtime, `load-dynamic`) | Per-feature size reported in CI |
| Helper `agent-memory-keys` (P2) | TPM keystore (FIDO2 admin keys later, optional); links `libtss2` and `libcrypto` (and libfido2 only if FIDO2 is added), which the light CLI never does | Size reported in CI (the S-5 TPM part alone: 1.57 MB) |

The default server needs no external service at runtime: the local embedding model is required,
downloaded on demand from a configurable mirror (or installed offline with `model install --from
<file>`), pinned by hash in the binary and cached in the data directory
([server and CLI §9](agent-memory-server-and-cli.md#9-embedding-model)); nothing is downloaded at build
time. Lexical + graph is the degraded mode while the model downloads or loads, flagged in
`meta.degraded` with progress in `status`. Extraction, projection and
reflection need a worker; without one, episodes stay searchable, agents still reflect consciously,
and documents can be projected by the agent itself.

No `tokio` outside the HTTP edge (`agent-memory-http`), no gRPC, no `clap` (the light CLI grammar is generated from the IDL and
parsed with `lexopt`; `agent-memoryd`'s small admin grammar is too), no `regex` in our code
(redaction and globbing are hand-written scanners; the dependency exception is `tokenizers`,
`regex`, `fancy-regex`, `zip` and `rand`, pulled in by `tokenizers` and `candle-core` 0.11.1, inside
`agent-memory-embed` only), one hash (`blake3`) for anchors, etags, exports, text hashes, identity
hashing and model files; TLS key pins use SHA-256 (SPKI), the form TLS clients and browsers share.
`unsafe` is confined to `agent-memory-platform` (including the keystore bindings and
`malloc_trim` and the kernel keyring system calls), one documented module of the
core (the runtime-detected POPCNT scan of vector search; owner decision, round 14), and the macOS
helper once signed builds are scheduled; the `agent-memory-keys` helper uses the `unsafe` inside
`tss-esapi` only (and a libfido2 binding if FIDO2 admin keys are added later); the model loader needs none
([implementation plan §3](agent-memory-implementation-plan.md#3-engineering-rules-adopted-from-the-host-repository)).

## 12. Configuration

```toml
# $XDG_CONFIG_HOME/agent-memory/config.toml (or AGENT_MEMORY_CONFIG); every key optional
[server]
data_root = "~/.local/share/agent-memory"    # macOS: ~/Library/Application Support/agent-memory
backend = "sqlite"                          # sqlite (default; Turso later behind the port, S-3) | postgres
postgres_url = ""                           # feature postgres
postgres_layout = "schema_per_agent"        # schema_per_agent | shared
durability = "full"                         # full (nothing answers a caller before its commit is durable) | normal (not power-loss safe)
durability_mode = "commit_pool"             # commit_pool (FULL commits on an I/O pool of up to 64; default) | stage (NORMAL + WAL-sync stage;
                                            #   default only if the reference bench shows a clear gain, storage §7.3)
durability_sync = "files"                   # stage only: files (fdatasync per dirty WAL, up to 64 in flight) | syncfs (refused unless
                                            #   the data root is its own file system: st_dev differs from its parent's); macOS: F_FULLFSYNC per round
listen = ["unix:default", "tls://127.0.0.1:7720"]   # unix:<path>|default, tls://<addr>:<port>
max_connections = 1024                      # live connections over both listeners; 0 = no cap (round 19)
max_connections_per_ip = 64                 # live TLS connections per peer IP; 0 = no cap
hello_deadline_s = 10                       # accept + TLS handshake + first Hello; then a silent close or GoAway hello_timeout
max_call_deadline_s = 3600                  # a larger RequestMeta.deadline_ms is clamped to this
tls_rotate_window_s = 86400                 # minimum time between two `tls rotate` runs without --force; 0 allows any (round 21)

[http]                                      # HTTP/JSON API on the TLS listeners (feature http, P3b; server and CLI §4.5)
enabled = false                             # offer ALPN http/1.1 and h2 next to amp/1
cors_origins = []                           # exact origins allowed to call with bearer tokens; never with the cookie
openapi = false                             # serve GET /v1/openapi.json
ui = false                                  # serve the v2 UI at /ui/ with cookie sessions (access §6.9)
public_url = ""                             # https URL in `ui login` links; default: the first tls:// listener

[auth]                                      # access §6
                                            # round 18: no single_user and no admin_presence; admin is whoever holds an admin key
agent_token_minutes = 60                    # 5 .. 1440
admin_token_minutes = 5
enrollment_minutes = 10

[client]                                    # read by the light CLI and the MCP bridge
# The agent comes from the repository's identity files or an explicit choice (access §4); no default.
keystore = "auto"                           # auto | secure-enclave | keychain | tpm | file (round 18: no secret-service)

[stores]
max_open = 256                              # lowered to the largest with 5 x max_open + 2 x (max_open / 2) <= RLIMIT_NOFILE - 256
readers = 128                               # global reader connections; default max_open / 2
idle_close_minutes = 10
page_cache_mib = 256                        # readers 1.5 MiB each, writers 256 KiB each (storage §7.2)
cache_budget_mib = 512                      # includes the resident binary-code vector indexes (~57 MB per 1M-memory agent)

[embedding]
model = "granite-embedding-97m-multilingual-r2"
download = "auto"                           # auto | manual (never contacts the network)
mirrors = []                                # default: the pinned upstream revision; any mirror is verified by hash
query_threads = 4                           # threads that share a query embedding; default one per core, up to 4 (AM-ADR-135)
background_threads = 1                      # background batches; nominal ingestion load scales with it
batch = 32                                  # background batch size, 8-32
max_tokens = 512                            # truncation
unload_after_minutes = 15                   # (round 19, AM-ADR-81: no vector_wait_ms; recall degrades at once until the model is ready)

[search]                                    # storage §10.3
code_candidates = 32                        # centred binary-code candidates per requested result (k' = 32k); 64 if the 1M recall gate fails
frequent_term_docs = 0.02                   # a query term in more than 2 % of an agent's memories (and more than the floor) is "frequent": left out of the MATCH, scored in the core (H16)
frequent_term_window = 2000                 # frequent-only queries take the newest matches only, without bm25()
frequent_term_floor = 500                   # no term is "frequent" in fewer than 500 memories: small stores run plain BM25

[recall]                                    # recall §3.5 (round 18)
deadline_ms = 80                            # from the call's receipt; RequestMeta.deadline_ms replaces it; 20 .. 10000
fusion_reserve_ms = 4                       # cut-off = deadline - reserve (76 ms at the default; A13: fuse + pack p99.9 2.2 ms, was 15): a vector branch not done then is left out (vector_late)
query_embed_max_tokens = 32                 # the query is embedded from its first 32 tokens (64 with ort); lexical uses all of it
graph_waits_for_vector = false              # true: the graph's second wave waits for V until the cut-off (deterministic harnesses)
embed_first = false                         # experiment (round 19): queue the query embedding before spotting, rules and the walk
lexical_max_terms = 24                      # experiment: fewer keeps only the highest-IDF terms; the lexical candidate limit stays 50 (AM-ADR-82)
salience_factor = true                      # rank with I (importance): boost-only, evidence-backed salience, near-ties only (AM-ADR-91)
rerank = "auto"                             # recall §3.7 (round 28): cross-encoders reorder the top candidates; "off" turns it off
rerank_top = 20                             # candidates the fast model reorders (0 .. 100)
rerank_best_top = 30                        # candidates the best model reorders (round 31: evidence in context 88.3 % at 20 to 92.6 % at 30)
rerank_budget_ms = 30                       # the fast model (TinyBERT-L2) runs with this much left before the deadline (rerank_late otherwise)
rerank_best_budget_ms = 500                 # the best model (MiniLM-L6) runs instead with this much left: pass a longer deadline_ms to get it
# rerank_model_dir = "..."                  # load the fast model from a directory instead of the model cache
# rerank_best_model_dir = "..."             # the same for the best model
source_tag = true                           # a memory from another thread names it, "(from thread 'Billing retry')" (AM-ADR-101)

[worker]
extractor = "none"                          # none | command | http
prompt_profile = "agent"                    # agent | conversation (ingestion §7.3, AM-ADR-80)
command = ["my-extractor", "--json"]        # stdin: {schema, schema_json, system, input}; stdout: payload JSON
timeout_s = 120

[workspace]                                 # C4c: documents source read and the built-in worker may read
roots = []                                  # directories; repo:<dir name>/<path> and file:///<path> under them only

[dogfood]                                   # round 37: the record `agentmemoryd dogfood report` scores
log = false                                 # true: append recall, feedback, reflect, remember and captured prompts to <data root>/dogfood.jsonl (0600)
text = true                                 # false: keep content-term hashes instead of query and prompt text

[model]                                     # memory model defaults (model §10); calibrated by S3, S6-S9
salience_weights = { feedback = 0.9, outcome = 0.8, stakes = 0.6, surprise = 0.6, tag = 0.5,
                     goal = 0.4, repetition = 0.4, social = 0.3, novelty = 0.3, self_report = 0.3 }
decay_base = 0.5
cold_threshold = -2.3
hot_window_hours = 72
reflection_threshold = 5.0
replay_batch = 20                           # memories replayed per sleep cycle (C5b); 0 = off

[identity]                                  # emergent; no approvals (model §8)
probation_days = 14
probation_days_value_purpose = 28
max_changes_per_day = 1
self_model_max_tokens = 1200

[limits]
recall_max_tokens = 1000
rules_always_max_tokens = 600                # estimated tokens of the rendered RULES block of active always-rules (recall §8)
notes_max_tokens = 1200
episode_retention_days = 0                  # 0 = keep until forgotten (owner decision); > 0 purges transcript text
staging_ttl_hours = 24
```

Environment for the light CLI: [server and CLI §10](agent-memory-server-and-cli.md#10-environment-light-cli).
Data root `0700`, files `0600`.

**As built** (round 21; round 19's follow-up F2, merged with P1b; AM-ADR-88): the server reads this
file from `serve --config`, else `AGENT_MEMORY_CONFIG`, else the path above, with a TOML-subset
reader of its own (no dependency). Precedence is flag > environment variable > file > default, so
P1a's variables (`AGENT_MEMORY_DATA_ROOT`, `AGENT_MEMORY_MODEL_DOWNLOAD`,
`AGENT_MEMORY_MODEL_MIRROR`, `AGENT_MEMORY_DURABILITY_MODE`, `AGENT_MEMORY_TLS_ROTATE_WINDOW_S`)
stay as overrides; `<data root>/server/settings.json` gives the listeners when `server.listen` is
absent. An unknown key is a warning, a bad value an error naming the key and the line. Applied:
`[server]` but the Postgres keys, `[auth]`, `stores.max_open`, `embedding.download`, `mirrors` and
`unload_after_minutes`, the `[search]` frequent-term keys, `[recall]`, and `limits.rules_always_max_tokens`
and `notes_max_tokens`; every other key is read and validated and noted at start as not applied yet
(the full lists: [server and CLI §10](agent-memory-server-and-cli.md#10-environment-light-cli)). The
light CLI does not read the file, so `[client]` has no effect yet; the engine's levers (recall §3.6)
are still set by the bench.

## 13. Deferred and out of scope

| Item | Status | Why |
| --- | --- | --- |
| Shared memory between agents (shared stores, mounted views, telling) | Out of scope by decision | Documents are the shared medium; per-agent projections (AM-ADR-26) |
| Context kit (tool-output pruner, blob store, prefix builder) | Out of scope; not on the roadmap | Prompt management is a non-goal; hosts own their context |
| Stateless delegate pool | Removed | Agent-runtime concern |
| Online scene clustering (MemScene) | Deferred (P4), only with a measured gain | Links and reflection cover grouping |
| Personalized PageRank over the graph | P4, against spreading activation in S3 | Bounded two-hop activation first |
| Counterfactual upgrade auditor | P4 | Needs an LLM and evaluation |
| Embedding of details (chunked) and int8 runtimes | P4 | Gists cover v1 vector retrieval; hot details are searched lexically; long content meant to be found by meaning is written as several memories ([model §3.2](agent-memory-model.md#32-gist-and-detail)) |
| Natural-language intent routing | Replaced by structured `list` | Brittle, English-only |
| Visual UI | v2 ([UI vision](agent-memory-ui-v2.md)); the server exposes what it needs from v1 | |
| AST-symbol hashing | Out of scope; anchors are file or chunk hashes | Per-language parsers |
| Windows clients and servers | Out of scope for v1 | Mac first, then Linux (the owner's milestones) |
| Access concepts beyond `agent` and `admin` (managers, teams, viewers, grants) | Out of scope by decision | Owner decision (OQ-3); a host keeps its own policy for who may use its admin client |
