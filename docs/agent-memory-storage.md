# agent-memory: storage

Status: design (revision of 2026-12-08, rounds 2 to 22, see [REVIEW.md](REVIEW.md#current-decisions); round 19: the port, the registry v2 columns, the fleet plan, design B, the job payloads and export and import as P1a built them, the I3 predicates; round 21: the port, `store_meta` keys, emotion columns and caches as P1b built them, AM-ADR-89; round 22: the P1b export records).
Owner questions answered here: *where does an agent's memory live, what is the graph, how are
backends swapped, and how do lookups stay fast at scale?* Concepts:
[architecture §2](agent-memory-architecture.md#2-concepts); memory model:
[model](agent-memory-model.md).

## 1. Decision

| Topic | Decision |
| --- | --- |
| Unit of storage | The **agent store**: one named agent's memory. Every instance and sub-agent of the agent uses it. There is no shared store of any kind; a small **registry** lists agent stores and server-side indexes |
| Embedded backend (default) | **SQLite: one database file per agent** (`agents/<dir>/memory.db`) plus `registry.db` (rusqlite with bundled SQLite and FTS5). The server is the only writer of each file: one writer lane per open store, group commit, an LRU of open stores. **Turso later, behind the storage port**: the owner's preferred engine, deferred, not dropped, until it meets the entry criteria of §7.0 (spike S-3) |
| Vector search | In the core, over **centred binary codes resident in memory** per open store (the sign of the vector minus a fixed per-model mean), 32 candidates per result, then an exact rerank by primary key in SQL; the codes live in their own small table (`memory_codes`), so building the index on open reads about 60 MB at 1M memories; no vector index in the database, no sqlite-vec and no libSQL index (§10.3) |
| Lexical search | FTS5 with the frequent-term shape: terms in more than max(2 % of the store, 500 rows) are left out of candidate generation but scored in the core, so small stores run plain BM25; terms that occur in no memory are dropped and reported (§10.3); a pruning lexical engine is a later option behind the port |
| Postgres (optional) | Two layouts behind the same port: **`schema_per_agent`** (default, up to 1,000 agents per database) and **`shared`** (`agent_rid` on every row, row-level security, optional hash partitioning) for large fleets. Database-per-agent is rejected (§8.1) |
| Memory backend | In-process reference implementation for conformance tests and ephemeral use |
| Graph | A **property graph inside each agent store**: entity nodes, claim edges (memories with a subject-predicate-object triple), mention edges (memory to entity), memory links (memory to memory), source anchors. No graph database (§3.1) |
| Documents | Not stored. A store keeps the agent's projection of a document (its own memories) plus the source reference and content hashes (§3.6) |
| Logic placement | Backends implement storage primitives and candidate generators; ranking, fusion, graph walks, trust policy and rendering stay in the core, so every backend gives the same answers |
| Scale target | One agent with ≥ 1M memories and ≥ 100k entities; thousands of agents per server. Every hot query (H1-H32) has a named index (§10) checked by a plan test |

## 2. Stores and layout

### 2.1 Agent stores and the registry

| Store | Holds | Writers | Read by |
| --- | --- | --- | --- |
| Agent store | Everything the agent experienced, read, learned and decided; its rules from the admin; its core memories and self-model | The agent (all instances and sub-agents), the admin (directly or through an admin client) | The agent and the admin (§12.3) |
| Registry | Agent catalogue; identity, source and rule-key indexes (which stores reference what); credentials (devices, enrollments, tokens, admin keys) and the auth log | The server | The server |

A request is bound to exactly one agent store. Nothing in a store comes from another agent's store.

### 2.2 Directory layout (embedded backend)

```
<data root>/                         0700   default $XDG_DATA_HOME/agent-memory (macOS: ~/Library/Application Support/agent-memory)
  registry.db                        0600   agent catalogue and indexes (§7.5)
  agents/
    coder--3f9a1c2b7d0e/             0700   one directory per agent: <slug>--<hash12>
      memory.db  memory.db-wal  memory.db-shm   0600
      store.lock                     0600   flock held while the store is open (single writer)
      backups/                       0700   VACUUM INTO copies
    ana-reviewer--77c0de21aa41/
  trash/                             0700   archived (deleted) agents, kept 30 days: trash/<location>
                                            (trash/<location>.<created_at> when that name is taken)
  uploads/                           0700   `agent upload`: <up_id>.part while chunks arrive, <up_id>.export when complete
  imports/                           0700   `agent import` checkpoints (one JSON file per stream and agent)
  models/<blake3-hex>/               0500   embedding model cache by content hash, downloaded on demand (§11.1)
  models/.partial/                   0700   downloads in progress (resumable)
  server/                            0700   server id, TLS key and its successor (access §9); settings.json
  run/serve.lock                     0600   one server per data root
```

- `<slug>`: the agent's display name folded to `[a-z0-9-]`, at most 32 characters; `<hash12>`:
  the first 12 hex digits of blake3 of the canonical `agent_id`. The registry maps `agent_id → dir`,
  and `store_meta.agent_id` inside the file is checked on every open: a mismatch refuses to open,
  so no store can be swapped in under another agent's name.
- A host chooses the data root (Agentic Org: `<office durable dir>/private/agent-memory/`, so
  office backups include it).

### 2.3 Agent identity in storage

| Concept | Stored as | Notes |
| --- | --- | --- |
| `agent_id` | Registry `stores.agent_id`; `store_meta.agent_id` | Opaque to the engine, with one grammar (round 19, AM-ADR-79): 1 to 128 bytes of `[A-Za-z0-9_-]`, because it names key and device files on clients and the store directory's hash; generated `agt_<ulid>`, or chosen by the admin at creation (a host may derive it from its own member id, such as `agentic-org-member-<uuid>`). Immutable; repositories name it in agent identity files ([access §3](agent-memory-access.md#3-agent-identity-files)) |
| Instance or session | `sessions` row | Host or client session id; started, last seen, ended; model label |
| Sub-agent | `sessions.parent_rid` and `label` | Uses its parent agent's store; distinguished only by session for working memory and provenance |
| Self | The one `nodes` row with `is_self = 1` (kind `agent`) | Center of the agent's graph; identities may link it to a host's member id |

## 3. The graph

### 3.1 What it is

The memory graph is a **property graph stored in the same tables as the memories**, inside each
agent store:

| Element | Table | Endpoints | Time | Used by |
| --- | --- | --- | --- | --- |
| Entity node | `nodes` (+ `node_aliases`, `node_identities`, `node_names` trigram index) | n/a | created, updated | Resolution, `about`, spotting |
| Claim edge | `memories` rows with `subject_rid`, `predicate`, `object_rid` | node → node | Bi-temporal (`valid_from/to`, `recorded_at/retired_at`), trust, provenance | `check`, `about`, `relations`, recall graph generator |
| Mention edge | `mentions` | memory → node, with role (`subject`, `object`, `mention`, `author`, `source`); a rule's `target` is its `object` mention and its `applies_to` its `subject` mention, written by `rule add` in the same transaction (rules have no target columns) | Denormalized event time and salience | `about` (recent and salient memories of an entity), spreading activation, entity stats, the rules cache and `check` (rules by node) |
| Memory link | `links` | memory → memory, typed | Created at; removed with the memories | Provenance (`DERIVED_FROM`), corroboration, contradiction, event sequences, lessons |
| Source anchor | `memories.source_rid`, `source_anchor`, `source_hash` → `sources`, `source_chunks` | memory → document or file section | Hash at read time; `stale` flag | Document projections, staleness, "what do I know from X" |
| Lineage pointer | `nodes.merged_into` | node → node | n/a | Canonicalization after entity merges |
| Identity link | `node_identities` | node → external id | n/a | People and agents across systems (§3.5) |

Traversal happens in the core: one indexed `edges` (or `mentions`, `links`) call per hop with an
`IN` list of at most 64 nodes, bounded depth (2 for `about`, `relations` and recall; 3 for `check`),
bounded fan-out (≤ 32 edges per node by default for recall, `about` and `relations`; no per-node
cap for `check`, which reports `check_truncated` and answers `unknown` when its visit or edge cap is
hit) and a visit cap. Each hop is served by a covering index (§10).

**Why no graph database.** Every traversal we need is at most three hops from known seeds, and each
hop is one covering-index range scan, budgeted at tens to hundreds of microseconds in SQLite (a
target that spike S-3 and the bench measure, §10.1). A
separate graph engine (a graph server or an embedded graph library) would add a second consistency
domain, a second backup, and a second set of trust, bi-temporal and isolation filters that must
agree with the first, against the "local, lightweight, one file per agent" goal. The same tables
map one-to-one onto Postgres (§8), so both backends give identical graph answers. Personalized
PageRank (HippoRAG) is a P4 option and runs in the core over a subgraph fetched with the same
primitives.

### 3.2 Node kinds

Built-in kinds (custom kinds are allowed as `x-<name>`):

| Kind | Meaning | Example |
| --- | --- | --- |
| `agent` | An AI agent, including the self node | `Rex_Reviewer`, self |
| `person` | A human | `Ana_Ruiz` |
| `team` | A team or group | `Team_Backend` |
| `organization` | A company or org unit | `Acme` |
| `project` | A body of work with goals | `Project_Atlas` |
| `repo` | A source repository (workspace root) | `agent-memory` |
| `file` | A workspace file or directory | `billing/rounding.rs` |
| `document` | A spec, handbook, standard, ADR, ticket (a source the agent read) | `Engineering_Handbook` |
| `service` | A running system or API | `Billing_Service` |
| `library` | A dependency | `Docling` |
| `tool` | A tool or command the agent uses | `GitHub_Actions`, `cargo` |
| `runtime` | A language runtime or platform | `Python_Runtime` |
| `database` | A data store | `Prod_Postgres` |
| `protocol` | A protocol or format | `Server_Sent_Events` |
| `concept` | Anything else (default) | `Rounding_Mode` |
| `place` | A physical or logical location | `Lisbon_Office` |

Time is not a node kind: it is an attribute of memories (bi-temporal validity, event time) and is
queried with `list --mode timeline` and `about --section timeline`.

### 3.3 Predicate registry

Predicates are upper snake case (≤ 48 characters). The registry (`predicates` table, seeded with the
built-ins, extendable per store) gives each one a family, cardinality, inverse name and allowed
kinds. Unknown predicates are accepted as family `custom`, cardinality `many`, not used by `check`.

| Predicate | Family | Card. | Inverse | Subject → object kinds | Example | In `check` |
| --- | --- | --- | --- | --- | --- | --- |
| `IS_A` | structural | many | — | any → concept | `Docling IS_A PDF_Parser` | yes |
| `CONTAINS` | structural | many | `PART_OF` | any → any | `Monorepo CONTAINS Billing_Service` | yes |
| `DEPENDS_ON` | structural | many | `DEPENDED_ON_BY` | repo, service, library → library, service | `Doc_Ingest DEPENDS_ON Docling` | yes |
| `REQUIRES_RUNTIME` | structural | many | — | library, service → runtime | `Docling REQUIRES_RUNTIME Python_Runtime` | yes |
| `USES_PROTOCOL` | structural | many | — | service, library → protocol | `Agent_Memory USES_PROTOCOL Server_Sent_Events` | yes |
| `MERGED_INTO`, `RENAMED_TO`, `SPLIT_INTO` | lineage | one / one / many | — / `RENAMED_FROM` / — | any → any | `Auth_Svc RENAMED_TO Auth_Service` | yes |
| `MEMBER_OF` | social | many | `HAS_MEMBER` | person, agent → team, organization | `Ana_Ruiz MEMBER_OF Team_Backend` | no |
| `LEADS` | social | many | `LED_BY` | person, agent → team, project | `Ana_Ruiz LEADS Project_Atlas` | no |
| `REPORTS_TO` | social | one | `MANAGES` | person, agent → person | `self REPORTS_TO Ana_Ruiz` | no |
| `COLLABORATES_WITH` | social | many | (symmetric) | person, agent → person, agent | `self COLLABORATES_WITH Rex_Reviewer` | no |
| `WORKS_ON` | work | many | `WORKED_ON_BY` | person, agent → project, repo, service | `self WORKS_ON Project_Atlas` | no |
| `OWNS` | work | many | `OWNED_BY` | person, team, agent → project, repo, service | `Team_Backend OWNS Billing_Service` | no |
| `REVIEWS` | work | many | `REVIEWED_BY` | person, agent → repo, service | `Rex_Reviewer REVIEWS agent-memory` | no |
| `DECIDED` | work | many | `DECIDED_BY` | person, agent → document, concept | `Ana_Ruiz DECIDED ADR-12` | no |
| `DESCRIBES` | work | many | `DESCRIBED_IN` | document → any | `Engineering_Handbook DESCRIBES Deploy_Process` | no |
| `PREFERS` | attribute | many | — | person, agent → concept | `Ana_Ruiz PREFERS Small_PRs` | no |
| `HAS_ROLE` | attribute | many | — | person, agent → concept | `Ana_Ruiz HAS_ROLE Tech_Lead` | no |
| `STATUS` | attribute | one | — | any → concept | `Billing_V1 STATUS Deprecated` | no |
| `VERSION` | attribute | one | — | library, service, runtime → concept | `Svelte VERSION 5` | no |
| `USES_ALGORITHM` | attribute | one | — | service → concept | `Auth_Service USES_ALGORITHM EdDSA` | no |
| `LOCATED_IN` | attribute | one | — | any → place, repo, file | `Rounding_Logic LOCATED_IN billing/rounding.rs` | no |
| `LIVES_IN` | attribute | one | — | person, agent → place | `User LIVES_IN Lisbon` | no |
| `WORKS_AT` | attribute | one | — | person, agent → organization | `User WORKS_AT Wells_Fargo` | no |
| `WORKS_AS` | attribute | one | — | person, agent → concept | `User WORKS_AS Data_Analyst` | no |

Cardinality `one` drives supersession at link time (a new current value supersedes the old one when
the writer's trust allows; a claim with the same object is the same value, not a new one, and
supersedes nothing: dedupe and recall's collapse handle such twins) and collapse in recall. The supersession time is the new memory's
`valid_from`, not the time the link stage runs: of two current values, the one with the later
`valid_from` wins (on a tie, the later `recorded_at`) and the other gets `valid_to` = that
`valid_from`, so `as_of` answers do not depend on pipeline lag, and a back-dated value never cuts a
newer one short ([ingestion §14](agent-memory-ingestion.md#14-direct-write-semantics)). Inverse names
are used only for rendering (`Project_Atlas LED_BY Ana_Ruiz`, and `RENAMED_FROM` when `check` walks a
`RENAMED_TO` edge backwards); one row stores each fact.

`LIVES_IN`, `WORKS_AT` and `WORKS_AS` (I3, round 19) are what a person's life holds one value of at a
time: the I2 extraction proposed them as free verbs (`LIVES_IN` 89, `WORKS_AT` 65, `WORKS_AS` 19 times
in 46k triples), as cardinality `many`, so an outdated value stayed current next to the new one.
Past states (`LIVED_IN`, `WORKED_AT`) and plans (`MOVED_TO`, `PLANS_TO_WORK_AT`) are different
claims and stay `custom`. **Synonyms** an extractor tends to write are read as the registered
predicate by the validator ([ingestion §10](agent-memory-ingestion.md#10-validator-the-write-choke-point-for-model-output),
V12): `RESIDES_IN`, `LIVING_IN`, `LIVES_AT`, `RESIDES_AT` → `LIVES_IN`; `WORKS_FOR`, `WORKING_AT`,
`EMPLOYED_BY`, `EMPLOYED_AT` → `WORKS_AT`; `WORKING_AS`, `EMPLOYED_AS`, `HAS_JOB_TITLE`,
`HAS_OCCUPATION`, `HAS_PROFESSION` → `WORKS_AS`. `NAMED` and `HAS_BIRTHDAY` were tried and left
out: a person has several named things and several birthdays to remember, so a new value is not a
replacement. Every other free verb stays `custom`, `many`.

Allowed kinds are **advisory**: they are never enforced (a mismatched claim is stored as given) and
never change an existing node. When the link stage creates a node without a kind hint and the
predicate allows exactly one kind at that end (`REQUIRES_RUNTIME` → `runtime`, `REPORTS_TO` →
`person`), the node gets that kind; otherwise `concept` ([ingestion §11](agent-memory-ingestion.md#11-entity-resolution)).
Kind hints come from the write (`remember`'s `entity_kinds`, capture authors, `entity link`).

### 3.4 Memory link types

| Type | Meaning | Created by |
| --- | --- | --- |
| `DERIVED_FROM` | Extracted claim, reflection or lesson → its evidence | Extraction, reflection, `reflect --from` |
| `SUPPORTS`, `CONTRADICTS` | Corroboration or conflict between memories | Link stage, replay |
| `SUPERSEDES` | New version → old version (mirror of `supersedes_rid`) | Revise, link stage, re-reading a source |
| `SAME_EVENT` | Two memories of one event (the agent's own note and the host capture), or from a wish that has ended to the one that tells it again | Link stage, background review |
| `FOLLOWED_BY` | Sequence inside a trajectory | Link stage |
| `EXEMPLIFIES` | Episode or event → the lesson it illustrates | Reflection |
| `RELATED` | Semantic neighbour (cosine ≥ 0.85, at most 8 per memory) | Link stage |

### 3.5 People and other agents

- People (`person`) and agents (`agent`) are first-class nodes. A host links them to its own
  identities through `node_identities` (`acme:member/<uuid>`, `github:alice`); the host's
  capture events carry author identities, so "who said it" becomes an `author` mention and the
  author of each captured message is recorded (`episode_messages.author_rid`).
- What another agent or a person said is this agent's episodic memory of the interaction, with the
  speaker's trust; it never changes the speaker's memory.
- Email addresses and other contact details are never stored in clear text; an `email` identity
  stores the blake3 of the normalized address.
- Two people with the same display name are two nodes: `disambig` holds the identity hash and the
  unique key is `(name_key, disambig)`. Resolution returns candidates when a name is ambiguous.
- Person and agent entities are merged only when they share an external identity or the admin
  merges them (`entity merge`); a similar name is never enough, so personal memories never
  attach to the wrong person ([ingestion §11](agent-memory-ingestion.md#11-entity-resolution)).
- Memories may carry `sensitivity = personal` (private matters, performance feedback about a
  person): readable by the agent and the admin only, like everything else, and never evidence for
  core memories.
- The registry's `identity_index` records which stores know an identity, so the admin's per-person
  reads and `forget --person` fan-out reach every agent store without scanning all of them (§12.3).
- `mention_spans` records where each name or alias of an entity occurs in memory, detail and episode
  text (byte offsets, never the text), so forgetting a person can redact exactly those places
  ([ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation)).

### 3.6 Sources and anchors

A **source** is external content the agent read: a document (handbook, spec, standard, ADR,
ticket, web page) or a workspace file. agent-memory keeps only the reference and hashes:

| Record | Fields | Notes |
| --- | --- | --- |
| `sources` | node (a `document` or `file` entity), `uri` (normalized: `https://…`, `repo:<repo>/<path>`, `acme:doc/<id>`), version label, content hash, `authority` asserted by an admin client (`none`, `system`, `admin`) and rule policy (`ignore`, `propose`, `adopt`), last read, state (`current`, `changed`, `gone`) | One row per source the agent has read |
| `source_chunks` | anchor (section path, heading slug, or byte-range id), chunk hash, version first seen, state | The manifest of the version last read; no text |
| `memories.source_*` | `source_rid`, `source_anchor`, `source_hash` (chunk hash at read time), `stale` | Every projected memory points at the chunk it came from; whole-document memories use anchor `#` |

As built (C4a, round 33): `remember --source` upserts the row by URI and fills
`memories.source_*`; `source_chunks`, `state` and `authority` other than `none` wait for
`source read` (C4a2). The memory backend keeps sources as `kv` entries (`src:<rid>`,
`srcuri:<uri>`, `srcseq`). C4a2 (round 34) fills `source_chunks` from `source read` (memory backend: `srcch:<rid>:<anchor>`
kv entries) and exports each source with its manifest as a `source` record after the nodes
(`{id, node, uri, kind, version, content_hash, authority, rule_policy, asserted_by, state, reads,
first_read_at, last_read_at, chunks}`). Export also carries the anchor inside the memory record (`source: {id, node,
uri, kind, version, anchor, hash}`), and import recreates a missing source from it with authority
`none`.

Content-hash anchors for code (a memory about `billing/rounding.rs`) use the same columns with a
`file` source. A changed chunk or file hash marks anchored memories `stale`
([ingestion §9](agent-memory-ingestion.md#9-document-projections)).

## 4. Logical schema

Backend-neutral entities of one agent store. Names match the SQLite DDL (§7.4). Enumerations are
integers in storage and words on the wire; the mapping lives only in `agent-memory-core::model`.
Internal foreign keys are integer `rid`s; public ids are UUIDv7 with short refs (`m-` memory,
`n-` node, `e-` episode, `w-` watchpoint, `c-` core memory, `s-` source).

| Entity | Purpose |
| --- | --- |
| `store_meta` | Schema version, store id, agent id, active embedding space |
| `sessions` | Instances and sub-agents of the agent (provenance, working-memory scope) |
| `epochs` | Model and stack epochs |
| `nodes`, `node_aliases`, `node_identities`, `node_names` | Entities, aliases, external identities, trigram name index |
| `predicates` | Predicate registry |
| `sources`, `source_chunks` | Documents and files the agent read: references and hashes, no text |
| `memories` | All memories: gist, authority, class, trust, status, stage, tier, triple, validity, appraisal, activation, utility, provenance, source anchor |
| `memory_fts`, `memory_details`, `detail_fts`, `memory_link_hints` | Lexical index of gists; details (verbatim after redaction) and their index; the `about` names and kind hints awaiting the link stage |
| `mentions`, `links` | Mention edges and memory links |
| `embedding_spaces`, `memory_vectors`, `memory_codes` | Spaces, canonical vectors, and their binary codes with tier and status flags in a table of their own (the resident code index is built from it) |
| `episodes`, `episode_messages`, `episode_fts` | Captured transcripts with authors |
| `episode_message_memories`, `memory_evidence` (schema version 2) | Which memories a captured message was also written as; the messages an extracted memory cites |
| `sessions` thread columns, `episode_messages.injected` and `.hash` (schema version 4, T1) | A session's kind, title, link and fork point; host-injected messages; the hash a fork's capture checks |
| `pipeline_jobs` | Background work queue |
| `signals`, `self_report_stats` | Appraisal evidence log; self-report calibration |
| `core_memories`, `identity_log` | Identity layer and its audit trail |
| `entity_stats` | Derived per-entity aggregates (interactions, valence trend, emotions, feedback) |
| `notes`, `note_deltas`, `watchpoints`, `exposures` | Working memory (committed text, per-session staged deltas), prospective memory, recall exposures |
| `memory_events` | Outbox of state changes (the v2 UI stream and audits) |
| `ops_log`, `tombstones` | Operations, idempotent responses, deletion records |

## 5. Storage port

```rust
/// A storage driver: an embedded data root (SQLite, or Turso per S-3), a Postgres database (either layout), or memory.
pub trait Backend: Send + Sync + 'static {
    fn capabilities(&self) -> Capabilities;
    fn registry(&self) -> &dyn Registry;
    /// Opens one agent store. The store manager (§7.2) owns caching of open handles.
    fn open(&self, id: &StoreId) -> Result<Arc<dyn Store>, StoreError>;
    fn create(&self, spec: &NewStore) -> Result<StoreId, StoreError>;   // spec.store_id: a UUIDv7 from the core's IdSource
    fn archive(&self, id: &StoreId, mode: ArchiveMode) -> Result<(), StoreError>; // archive | purge
    // P1a (round 17): file-level moves between data roots (§12)
    fn detach(&self, id: &StoreId) -> Result<PathBuf, StoreError>;                    // drain, checkpoint, close, registry `detached`
    /// From `trash/`, another root or a detached store here; verifies `store_meta` and the schema
    /// version, registers or reactivates the agent and returns its record (round 19: as built, the
    /// record rather than its id, since the caller needs the agent and display name too).
    fn attach(&self, path: &Path, agent: Option<&AgentId>) -> Result<StoreRecord, StoreError>;
}

pub trait Registry: Send + Sync {
    fn store_by_agent(&self, agent: &AgentId) -> Result<Option<StoreRecord>, StoreError>;
    /// `agent list`: stores ordered by agent id, after the given one (round 13).
    fn stores(&self, after: Option<&AgentId>, limit: u32) -> Result<Vec<StoreRecord>, StoreError>;
    /// P1b B5 (round 21, as built): agent ids, not store ids, since every caller needs the agent.
    fn stores_knowing(&self, identity: &ExternalId) -> Result<Vec<AgentId>, StoreError>;
    fn stores_reading(&self, source: &SourceUriHash) -> Result<Vec<StoreId>, StoreError>;
    fn stores_with_rule(&self, key: &RuleKey) -> Result<Vec<AgentId>, StoreError>;
    fn token(&self, hash: &TokenHash) -> Result<Option<AccessToken>, StoreError>;      // with its credential's state
    fn credential(&self, id: &CredentialId) -> Result<Option<Credential>, StoreError>; // device or admin key
    fn enrollment(&self, code_hash: &CodeHash) -> Result<Option<Enrollment>, StoreError>;
    fn apply(&self, change: RegistryChange) -> Result<(), StoreError>; // stores, indexes, credentials, auth log
    // P1b: RegistryChange::RuleKey and ::Identities keep rule_index and identity_index (written before
    // the store, so they may over-approximate and never miss); ::Compact (VACUUM, then a truncated
    // WAL) after a person was forgotten, so deleted index rows leave no bytes (round 21)
}

pub trait Store: Send + Sync {
    fn id(&self) -> &StoreId;
    fn agent(&self) -> &AgentId;
    fn schema_version(&self) -> Result<SchemaVersion, StoreError>;
    fn migrate(&self, plan: &MigrationPlan) -> Result<MigrationReport, StoreError>;
    /// A consistent snapshot of this store for the life of the transaction.
    fn read(&self) -> Result<Box<dyn ReadTxn + '_>, StoreError>;
    /// Called only by the store's writer lane (§7.3).
    fn write(&self, opts: WriteOpts) -> Result<Box<dyn WriteTxn + '_>, StoreError>;
    fn checkpoint(&self, mode: CheckpointMode) -> Result<(), StoreError>;
    fn secure_cleanup(&self) -> Result<CleanupReport, StoreError>;     // rule 8
    // P1a (round 17): `maintain` (§12, §13)
    fn check(&self, scope: CheckScope) -> Result<CheckReport, StoreError>;   // quick_check or integrity_check, foreign_key_check
    fn backup_into(&self, dir: &Path) -> Result<BackupReport, StoreError>;  // VACUUM INTO, the store online
    fn vacuum(&self) -> Result<(), StoreError>;                              // FTS optimize, then VACUUM
    fn close(&self) -> Result<(), StoreError>;
}

pub trait ReadTxn {
    fn revision(&self) -> Result<Revision, StoreError>;
    // memories
    fn memories(&self, rids: &[MemRid]) -> Result<Vec<Memory>, StoreError>;
    fn by_ref(&self, short: &ShortRef) -> Result<Vec<MemRid>, StoreError>;   // several on a short-ref collision
    fn by_id(&self, id: &Uuid) -> Result<Option<MemRid>, StoreError>;         // inputs take a ref or an id (interfaces §3.3)
    /// H23: live rows (staged, active, probation, suspect) with this gist hash, for the link stage's dedupe.
    fn by_text_hash(&self, hash: u64) -> Result<Vec<MemRid>, StoreError>;
    /// Details by memory (`get --detail`, packing); `memories` never loads them.
    fn details(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, String)>, StoreError>;
    /// `about` names and kind hints awaiting the link stage (`memory_link_hints`).
    fn link_hints(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, LinkHints)>, StoreError>;
    fn query(&self, q: &MemoryQuery) -> Result<Page<Memory>, StoreError>;     // list, as_of, timelines, by source
    fn count(&self, q: &MemoryQuery, by: GroupBy) -> Result<Vec<(String, u64)>, StoreError>;
    fn rules(&self, scope: Option<RuleScope>) -> Result<Vec<Memory>, StoreError>;
    fn rule_by_key(&self, key: &RuleKey) -> Result<Option<Memory>, StoreError>;
    fn recent(&self, f: &MemoryFilter, since: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError>;
    fn salient(&self, f: &MemoryFilter, min: f32, limit: u32) -> Result<Vec<MemRid>, StoreError>;
    // lexical search (§10.3, H16): the core chooses the shape, the backend runs it
    fn lexical_stats(&self, index: LexIndex) -> Result<LexStats, StoreError>;          // indexed rows and tokens (avgdl)
    fn term_docs(&self, index: LexIndex, stems: &[String]) -> Result<Vec<u64>, StoreError>; // fts5vocab `term = ?`
    /// One method for gists and details (`q.index`): the candidates of an OR-ed `MATCH` of `q.terms`.
    /// `Ranked`: the top `4 × limit` by FTS5's BM25, retried at 16× and 64× while fewer than `limit`
    /// pass the filter. `Newest(n)`: the newest `n` matches, without `bm25()`. A hit carries the
    /// row id, FTS5's score (0 for `Newest`) and the indexed text columns the core scores frequent
    /// terms on; the core reads full rows only for the candidates it keeps (round 15).
    fn lexical(&self, f: &MemoryFilter, q: &LexQuery, limit: u32) -> Result<Vec<LexHit>, StoreError>;
    fn lexical_episodes(&self, q: &LexQuery, authors: &[NodeRid], limit: u32) -> Result<Vec<EpisodeHit>, StoreError>;
    /// `Err(Unsupported)` without a vector capability.
    fn vector(&self, f: &MemoryFilter, space: SpaceId, v: &[f32], k: u32) -> Result<Vec<Hit>, StoreError>;
    // vectors and codes: the embedded backend leaves vector search to the core (§10.3)
    fn spaces(&self) -> Result<Vec<EmbeddingSpace>, StoreError>;
    /// The whole code table of a space, one sequential read: the resident index's source.
    fn codes(&self, space: SpaceId) -> Result<Vec<CodeRow>, StoreError>;
    /// The code rows of the given memories (to refresh resident flags after a change).
    fn codes_of(&self, space: SpaceId, memories: &[MemRid]) -> Result<Vec<(MemRid, CodeRow)>, StoreError>;
    /// Canonical vectors by primary key: the exact rerank of H17.
    fn vectors(&self, space: SpaceId, rids: &[VecRid]) -> Result<Vec<VectorRow>, StoreError>;
    // graph
    /// `per_node_limit: None` returns every edge (used by `check`; the caller bounds the walk).
    fn edges(&self, f: &MemoryFilter, nodes: &[NodeRid], preds: Option<&[Predicate]>,
             dir: Direction, per_node_limit: Option<u32>) -> Result<Vec<Edge>, StoreError>;
    /// H8 recent / H9 salient: an entity's mentions whose memories pass the read's filter, at most
    /// `limit`; the page's total is the node's fan under that filter (recall §3.1; round 15).
    fn mentions_of(&self, node: NodeRid, order: MentionOrder, f: &MemoryFilter, limit: u32)
        -> Result<Page<Mention>, StoreError>;
    fn mentions_in(&self, memories: &[MemRid]) -> Result<Vec<Mention>, StoreError>;
    fn links(&self, memories: &[MemRid], dir: Direction, types: Option<&[LinkType]>,
             per_memory_limit: u32) -> Result<Vec<Link>, StoreError>;
    // entities and sources
    fn nodes(&self, rids: &[NodeRid]) -> Result<Vec<Node>, StoreError>;
    fn nodes_by_key(&self, keys: &[NameKey]) -> Result<Vec<Node>, StoreError>;      // names and aliases
    fn node_by_ref(&self, short: &ShortRef) -> Result<Vec<Node>, StoreError>;      // n- refs; several on a collision
    fn node_by_identity(&self, id: &ExternalId) -> Result<Option<Node>, StoreError>;
    fn nodes_fuzzy(&self, key: &NameKey, limit: u32) -> Result<Vec<(Node, f32)>, StoreError>; // trigram Jaccard
    fn self_node(&self) -> Result<Option<Node>, StoreError>;
    fn alias_delta(&self, since: Option<Revision>) -> Result<AliasDelta, StoreError>;
    fn entity_stats(&self, node: NodeRid) -> Result<Option<EntityStats>, StoreError>;
    fn source(&self, s: SourceSel) -> Result<Option<Source>, StoreError>;           // by rid, uri or node
    fn source_chunks(&self, source: SourceRid) -> Result<Vec<SourceChunk>, StoreError>;
    // identity, working memory, pipeline, events
    fn core_memories(&self, statuses: &[CoreStatus]) -> Result<Vec<CoreMemory>, StoreError>;
    fn relationship(&self, counterpart: NodeRid) -> Result<Option<CoreMemory>, StoreError>;
    fn notes(&self, scope: NoteScope, session: SessionRid) -> Result<Vec<Note>, StoreError>; // committed + this session's deltas
    fn watchpoints(&self, active_only: bool) -> Result<Vec<Watchpoint>, StoreError>;
    fn episode(&self, rid: EpisodeRid) -> Result<Option<(Episode, Vec<EpisodeMessage>)>, StoreError>;
    fn episode_by_id(&self, id: &Uuid) -> Result<Option<EpisodeRid>, StoreError>;
    fn evidence_of(&self, memories: &[MemRid]) -> Result<Vec<Evidence>, StoreError>;   // memory_evidence, by memory
    fn evidence_in(&self, episode: EpisodeRid) -> Result<Vec<Evidence>, StoreError>;   // and by episode
    fn message_rows(&self, episode: EpisodeRid) -> Result<Vec<(u32, u64)>, StoreError>; // seq and row id, for rewrite_texts
    fn leased_job(&self, job: JobRid) -> Result<Option<Lease>, StoreError>;           // the worker protocol's lease check
    /// The payload stored with a leased job by `set_job_payload` (an extraction claim's ref mapping,
    /// §7.4); `None` once the job was finished, released or claimed again (round 19, audit finding 3).
    fn job_payload(&self, job: JobRid) -> Result<Option<String>, StoreError>;
    fn pipeline_depth(&self) -> Result<PipelineDepth, StoreError>;
    // P1b (round 17): appraisal and decay
    fn signals_of(&self, memories: &[MemRid]) -> Result<Vec<Signal>, StoreError>;   // re-appraisal reads the append-only log
    fn self_report_stats(&self, model: &str, dimension: &str) -> Result<Option<SelfReportStats>, StoreError>; // model §4.3
    fn tier_due(&self, now: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError>;  // the decay sweep (`mem_tier_check`)
    fn events_since(&self, seq: EventSeq, limit: u32) -> Result<Vec<MemoryEvent>, StoreError>;
    fn idempotent_response(&self, caller: &CredentialId, key: &str) -> Result<Option<StoredResponse>, StoreError>;
    // pseudonymisation (ingestion §14.1)
    fn spans_of(&self, node: NodeRid) -> Result<Vec<MentionSpan>, StoreError>;
    /// Candidate rows whose text may contain one of `forms` (lexical indexes, then exact verification by the core).
    fn texts_containing(&self, forms: &[&str], since: Option<Revision>, page: PageReq) -> Result<Page<TextRow>, StoreError>;
    fn identity_lineage(&self, change: IdentityChangeId) -> Result<Vec<LineageRow>, StoreError>;
    // P1a (A11, round 19 as built): export (§14) is written by the core from these enumerations, page
    // by page in row-id order, so both backends produce the same records; `export` is one page from
    // `opts.cursor` (a new read snapshot per page, so a large store never holds one long read).
    fn export_rids(&self, table: ExportTable, after: u64, limit: u32) -> Result<Vec<u64>, StoreError>;
    fn session_rows(&self, rids: &[SessionRid]) -> Result<Vec<(SessionRid, SessionRec)>, StoreError>;
    fn node_by_id(&self, id: &Uuid) -> Result<Option<NodeRid>, StoreError>;
    fn signals_in(&self, memories: &[MemRid]) -> Result<Vec<SignalWrite>, StoreError>;  // in the order written
    fn spans_in(&self, target: SpanTarget, rids: &[u64]) -> Result<Vec<MentionSpan>, StoreError>;
    fn vector_rows(&self, space: SpaceId, after: VecRid, limit: u32) -> Result<Vec<VectorRow>, StoreError>;
    fn tombstones(&self, offset: u64, limit: u32) -> Result<Vec<TombstoneRec>, StoreError>; // by id
    fn tombstone(&self, id: &str) -> Result<Option<TombstoneRec>, StoreError>;
    fn export(&self, opts: &ExportOpts, sink: &mut dyn RecordSink) -> Result<ExportStats, StoreError>;
}

pub trait WriteTxn: ReadTxn {
    fn savepoint(&mut self) -> Result<Savepoint, StoreError>;       // per-op isolation inside a batch
    fn rollback_to(&mut self, sp: Savepoint) -> Result<(), StoreError>;
    fn put_session(&mut self, s: &SessionWrite) -> Result<SessionRid, StoreError>;
    fn insert_memories(&mut self, m: &[NewMemory]) -> Result<Vec<MemRid>, StoreError>; // NewMemory.link_hints written when non-empty
    fn clear_link_hints(&mut self, rids: &[MemRid]) -> Result<(), StoreError>;        // by the link stage, in its applying transaction
    fn update_memories(&mut self, c: &[MemoryChange]) -> Result<u64, StoreError>;     // stage, tier, appraisal, status, activation, stale
    fn delete_memories(&mut self, rids: &[MemRid], t: &Tombstone) -> Result<u64, StoreError>;
    fn put_details(&mut self, d: &[DetailWrite]) -> Result<(), StoreError>;
    fn put_nodes(&mut self, n: &[NewNode]) -> Result<Vec<NodeRid>, StoreError>;      // idempotent by (name_key, disambig)
    fn set_node_kind(&mut self, node: NodeRid, kind: &str, at: Millis) -> Result<(), StoreError>; // a hint upgrades a `concept` node
    fn put_aliases(&mut self, a: &[Alias]) -> Result<(), StoreError>;
    fn put_identities(&mut self, i: &[IdentityLink]) -> Result<(), StoreError>;
    fn merge_node(&mut self, from: NodeRid, into: NodeRid) -> Result<(), StoreError>;
    fn put_mentions(&mut self, m: &[MentionWrite]) -> Result<(), StoreError>;
    fn put_links(&mut self, l: &[LinkWrite]) -> Result<(), StoreError>;
    fn put_source(&mut self, s: &SourceWrite, chunks: &[ChunkWrite]) -> Result<SourceDiff, StoreError>;
    fn put_signals(&mut self, s: &[SignalWrite]) -> Result<(), StoreError>;
    fn put_space(&mut self, s: &EmbeddingSpace) -> Result<SpaceId, StoreError>;
    /// Retires a space and deletes up to `max` of its vectors, then the space itself; true once it is gone.
    fn drop_space(&mut self, space: SpaceId, max: u32) -> Result<bool, StoreError>;
    /// Vectors with their codes, computed by the core (one implementation of centring for every
    /// backend); replaces a memory's vector in the space; returns the new rows' ids for the resident index.
    fn put_vectors(&mut self, space: SpaceId, rows: &[VectorWrite]) -> Result<Vec<VecRid>, StoreError>;
    fn set_hot(&mut self, space: SpaceId, rids: &[MemRid], hot: bool) -> Result<(), StoreError>;
    fn put_episode(&mut self, e: &NewEpisode) -> Result<EpisodeRid, StoreError>;
    fn set_episode_state(&mut self, rid: EpisodeRid, state: EpisodeState, extracted_at: Option<Millis>) -> Result<(), StoreError>;
    fn put_evidence(&mut self, memory: MemRid, episode: EpisodeRid, seqs: &[u32]) -> Result<(), StoreError>;
    fn enqueue(&mut self, jobs: &[NewJob]) -> Result<(), StoreError>;                // coalesces duplicates
    fn claim(&mut self, w: &WorkerId, kinds: &[JobKind], now: Millis, lease: Millis, max: u32)
        -> Result<Vec<Lease>, StoreError>;
    /// The new expiry, or `None` when the lease was lost.
    fn renew_lease(&mut self, job: JobRid, token: &LeaseToken, now: Millis, lease: Millis) -> Result<Option<Millis>, StoreError>;
    /// False when the lease was lost: the caller must apply nothing.
    fn finish(&mut self, job: JobRid, token: &LeaseToken, outcome: &JobOutcome) -> Result<bool, StoreError>;
    /// Stores a payload with a job leased under `token`, in the transaction; false when the lease is
    /// not held. Cleared on finish, re-claim, lease release, requeue and purge (round 19).
    fn set_job_payload(&mut self, job: JobRid, token: &LeaseToken, payload: &str) -> Result<bool, StoreError>;
    /// Every job leased by `worker` back to ready (start-up reclaim, graceful shutdown; P1a A2).
    fn release_leases(&mut self, worker: &WorkerId) -> Result<u64, StoreError>;
    fn put_core(&mut self, c: &CoreWrite) -> Result<(), StoreError>;
    fn log_identity(&mut self, e: &IdentityLogEntry, lineage: &[LineageRow]) -> Result<(), StoreError>;
    fn put_spans(&mut self, s: &[SpanWrite]) -> Result<(), StoreError>;              // replaces the spans of the given texts
    /// Rewrites gist, detail or message texts (pseudonymisation only): updates hashes and lexical
    /// rows, deletes the texts' vectors, bumps row_version.
    fn rewrite_texts(&mut self, t: &[TextRewrite]) -> Result<u64, StoreError>;
    fn repoint_node(&mut self, from: NodeRid, into: NodeRid) -> Result<RepointReport, StoreError>; // mentions, claims, authors, counterparts, merged_into
    fn erase_node(&mut self, node: NodeRid, t: &Tombstone) -> Result<(), StoreError>;  // names, aliases, identities, attributes, trigram rows
    fn log_forget(&mut self, e: &ForgetLogEntry) -> Result<(), StoreError>;
    fn put_entity_stats(&mut self, s: &[EntityStatsDelta]) -> Result<(), StoreError>;
    fn put_note_delta(&mut self, d: &NoteDelta) -> Result<(), StoreError>;          // per session, never shared
    fn commit_notes(&mut self, scope: NoteScope, session: SessionRid, now: Millis)
        -> Result<NoteCommitReport, StoreError>;                                    // only this session's deltas
    fn put_watchpoint(&mut self, w: &NewWatchpoint) -> Result<WatchRid, StoreError>;
    fn finish_watchpoint(&mut self, w: WatchRid, now: Millis) -> Result<bool, StoreError>;
    fn log_exposures(&mut self, scope: &ExposureScope, rows: &[(MemRid, u32)], now: Millis) -> Result<(), StoreError>; // trajectory or session
    fn append_events(&mut self, e: &[NewEvent]) -> Result<EventSeq, StoreError>;      // same transaction as the change
    fn append_ops(&mut self, e: &OpsEntry) -> Result<Revision, StoreError>;
    // P1a (round 17): `maintain reindex` and the hourly purge
    fn rebuild_derived(&mut self, what: DerivedSet) -> Result<u64, StoreError>;     // FTS, memory_codes, trigram, entity_stats
    fn purge_expired(&mut self, p: &PurgePolicy) -> Result<PurgeReport, StoreError>; // keys > 24 h, events > 30 days, expired `mentions.current`
    // P1a (A10, round 19 as built)
    fn clear_idempotency(&mut self, caller: &CredentialId, key: &str) -> Result<(), StoreError>; // a key past its 24 h window, before reuse
    fn requeue_dead(&mut self, now: Millis) -> Result<u64, StoreError>;               // `maintain requeue`
    /// `forget --agent-wide`: memories, episodes (messages and their FTS rows), nodes but the self
    /// node (aliases, identities), sources, notes and deltas, watchpoints, jobs and job payloads;
    /// tombstones for memories, episodes and watchpoints; sessions, `ops_log` and events remain.
    fn purge_all_content(&mut self, now: Millis, reason: &str) -> Result<u64, StoreError>;
    // P1b (round 17)
    fn put_self_report_stats(&mut self, s: &SelfReportStats) -> Result<(), StoreError>;
    // P1a (A11): import (§14)
    fn put_tombstone(&mut self, t: &TombstoneRec) -> Result<(), StoreError>;          // an import's tombstones
    fn import(&mut self, r: &ExportRecord, policy: ConflictPolicy) -> Result<ImportEffect, StoreError>;
    fn commit(self: Box<Self>) -> Result<Revision, StoreError>;                       // drop = rollback
    /// Design A (§7.3): everything but the durable `COMMIT` runs here, on the lane thread; a
    /// foreground batch returns `CommitStep::Durable` for the commit pool, a background batch commits
    /// here with `NORMAL` and returns `CommitStep::Committed`.
    fn prepare_commit(self: Box<Self>) -> Result<CommitStep, StoreError>;
}

pub enum CommitStep {
    Committed(Revision),                                                   // background, or a non-durable backend
    Durable(Box<dyn FnOnce() -> Result<Revision, StoreError> + Send>),     // run on the commit pool
}

/// Typed storage failures; messages never carry row content.
pub enum StoreErrorKind {
    NotFound, Conflict, Unsupported, Io, Integrity,
    Busy,               // no connection within the wait (§7.2); retryable
    VersionUnsupported, // the store's schema is newer than this build (§13): never written to
}

pub struct LexQuery {
    pub index: LexIndex,                      // Memories (gist and search_extra) | Details
    pub terms: Vec<String>,                   // unicode61 tokens, quoted and OR-ed; FTS5 stems them
    pub shape: LexShape,                      // Ranked | Newest(n)
    pub exclude_rules: bool,                  // recall never ranks rules
}

/// Inputs of the link stage recorded at intake (`memory_link_hints`; rounds 13 and 14). The memory backend
/// may keep them on its memory record; the link stage clears them either way.
pub struct LinkHints {
    pub about: Vec<String>,                   // names, n- refs and identities as written (interfaces §8.1)
    pub entity_kinds: Vec<(String, String)>,  // name -> kind hint
    pub triple: Option<RawTriple>,            // the claim as written, until its nodes are resolved
}

pub struct MemoryFilter {
    pub at: TimeSel,                    // Current(now) | AsOf(t) (valid time) | BeliefAsOf(t) | Any (audit only)
    pub statuses: StatusSet,            // a fixed set per query shape, emitted as SQL literals (§10)
    pub own_trajectory: Option<TrajectoryId>,
    pub authorities: AuthoritySet,
    pub min_trust: Option<Trust>,
    pub tiers: TierSet,                 // default all; the search by meaning reads the cold ones, too (AM-ADR-173)
    pub include_personal: bool,         // the agent and the admin may; false for derived uses (identity evidence)
    pub source: Option<SourceRid>,      // "which memories came from this source"
}
```

Rules for every backend:

1. A read or write touches exactly one agent store; no method crosses stores. Fan-out across
   agents (admin only, §12.3) is a loop in the core over separate store handles.
8. Physical erasure is part of the contract: after `rewrite_texts` and `erase_node`, the backend's
   `secure_cleanup` (zeroing freed pages, merging lexical index segments, truncating the log) leaves
   no copy of the old bytes in the store's files (§7.0, [ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation)).
2. Every method applies `MemoryFilter` exactly; storage failures are typed and never turned into
   empty results.
3. Text arrives redacted; backends never log row content.
4. Write transactions are short: no embedder, extractor, network or filesystem walk while a
   `WriteTxn` is open; only the store's writer lane opens one.
5. Idempotent where named (`put_*`, `enqueue`, `import` with a policy, `finish` keyed by lease).
6. Object-safe traits (`Arc<dyn Backend>`), no generic methods.
7. Filters that a partial index depends on (status sets, `salience >= 0.3`, `subject_rid IS NOT
   NULL`) are emitted as SQL literals matching the index predicate, never as bound parameters, so
   the planner can use the partial index; other shapes (an own trajectory's staged rows, a lower
   minimum salience) run as separate query shapes with their own index (§10).

**The port as P1b built it** (round 21; `agent-memory-core/src/storage.rs`, one block per package).
Where the listing above differs, this is what exists:

| Package | `ReadTxn` | `WriteTxn`, `Store`, `Registry` |
| --- | --- | --- |
| B2 appraisal | `self_report_stats(model, dimension)`, `trajectory_window(trajectory, from, to, limit)` (behavioural tagging, the first-success row), `meta_value(key)`; the signal log is read with `signals_in` (no `signals_of`) | `put_self_report_stats(model, dimension, stats)`, `set_meta_value(key, value)`: generic `store_meta` access, no migration |
| B3 activation | `activations`, `tier_due`, `pinned` (rules, current time-bounded memories, core memories, memories of an entity under an open watchpoint), `exposures_of`, `archive_due`, `detail_archived` | `put_activation` (no `row_version` bump: activation is bookkeeping), `log_exposures`, `set_archive` |
| B5 entity links | | `put_aliases`, `put_identities` (an identity another node holds answers `conflict`), `set_node_name`; `Registry::stores_with_rule` and `stores_knowing` return agent ids |
| B6 identity | `core_memories`, `cores`, `core_by_ref`, `relationship`, `identity_log` (the change feed, filtered and paged) and `identity_change` besides `identity_lineage`, `entity_stats` | `put_core`, `update_cores`, `log_identity` (returns its `seq`), `put_lineage` (import), `put_entity_stats` (additive deltas) |
| B7 forgetting a person | `texts_containing(forms, kind, after, limit)`: an exhaustive scan of one text kind in row order, case- and separator-insensitive, the core verifying word boundaries (not lexical-index candidates); `forget_log`, `forget_logs` | `rewrite_texts`, `repoint_node(from, into, limit)` (batched), `erase_node`, `log_forget`; `Store::secure_cleanup`; `RegistryChange::Compact` |
| B11 episodes | `lexical_episodes(q, authors, limit)` | `set_message_authors(episode, [(seq, node)])` (round 22) |

Not built: `alias_delta` and the entity dictionary it fed (AM-ADR-89: spotting runs indexed
lookups), and an evidence field on `SignalWrite` (the schema's `signals.evidence` column stays
empty; a captured outcome's evidence goes in the event memory's detail).

## 6. Capability matrix

| Capability | SQLite (default) | Postgres | Memory |
| --- | --- | --- | --- |
| Agent isolation | File per agent | Schema per agent, or `agent_rid` + RLS (§8) | Instance per agent |
| Lexical | FTS5 BM25, `porter unicode61`; frequent terms left out of the `MATCH` and scored in the core with an FTS5-compatible tokenizer (§10.3) | `tsvector` + GIN, `ts_rank_cd` | Core BM25, no stemming |
| Fuzzy names | FTS5 `trigram` tokenizer + Jaccard in core | `pg_trgm` GIN + Jaccard in core | Core trigram index |
| Vector | Core-resident centred binary codes (popcount scan, k' = 32k) + exact f32 rerank by `memory_vectors` primary key (§10.3) | pgvector: HNSW per schema (`schema_per_agent`); binary scan + rerank (`shared`); the core-resident path also works | Exact |
| Graph hop | Covering index range scan | Index-only scan | Maps |
| As-of reads | Lexical, graph, structured | Same | Same |
| Vector as-of | No (current only) | No | Yes (not relied on) |
| Concurrent writers per agent | Serialized by the server's writer lane | The writer lane, plus `pg_advisory_xact_lock(agent)` across servers (§8.5) | Serialized |
| Multi-host | No | Yes | No |
| Durable | Yes | Yes | No |
| Physical erasure (rule 8) | `secure_delete`, FTS `optimize`, `VACUUM`, WAL truncate | `VACUUM` of touched tables (`VACUUM FULL` of the agent's schema in `schema_per_agent` when configured) | Immediate |

Degradation: a missing generator is skipped and named in `meta.degraded` (`vector_unavailable`,
`stemming`, `fuzzy`; the closed list is in [interfaces §3.2](agent-memory-interfaces.md#32-response)). Fusion uses ranks only, so backend-specific scores do not change the arithmetic; the
conformance suite asserts sets and rank bands, not exact order.

## 7. SQLite backend (default)

### 7.0 Turso: the owner's choice, deferred behind the port (spike S-3)

The owner asked for Turso (`tursodatabase/turso`, an in-process, SQLite-compatible engine written in
Rust) as the embedded engine. Spike S-3 ([results](../spikes/turso/RESULTS.md)) ran the design's DDL,
query shapes, write path and crash test on Turso 0.8.4 (probes also on 0.9.0-pre.7) against SQLite
3.54.1 (rusqlite 0.43.0 bundled, FTS5, sqlite-vec 0.1.9), at 100k and 1M memories, on a shared
4-vCPU VM with a virtual disk (read the ratios more than the absolute numbers). **Verdict: SQLite
now, Turso later behind the storage port.** The owner's preference stands: Turso is **deferred, not
dropped**, and a Turso backend is an unscheduled milestone with entry criteria
([implementation plan §4](agent-memory-implementation-plan.md#4-phases)).

What already works on Turso: plain SQL, triggers, UPSERT, `RETURNING`, savepoints, foreign keys
with actions, JSON, WAL with `FULL` and `NORMAL`, snapshot readers, `VACUUM INTO`, the SQLite file
format; point lookups and graph hops within budget (1.5 to 4.5× slower than SQLite); 50 `kill -9`
during writes without a lost or partial write.

What blocks it today:

| Gap | S-3 evidence |
| --- | --- |
| No FTS5 | No virtual-table or extension API. Its own tantivy-based FTS is experimental, has no stemming or diacritics folding, cannot be contentless or partial, and publishes a segment per write statement: 386 one-row inserts/s into an FTS-indexed table; a durable one-row acknowledgement 18.5 ms p95 at 100k and 36.4 ms at 1M (SQLite 1.3 and 0.9 ms); group commit with a savepoint per operation 173 and 65 acks/s (target ≥ 2,000) |
| `WITHOUT ROWID` is insert-only | `UPDATE`, `DELETE`, UPSERT, secondary indexes and foreign keys are refused; 12 of our tables use `WITHOUT ROWID` |
| No vector index | Exact KNN is a full scan with a sort: 1,227 ms p95 at 1M |
| Maturity | Pre-1.0; FTS, generated columns and `WITHOUT ROWID` are experimental; WAL crash-loss fixes landed in 0.8.0 (committed data surviving a crash before the first checkpoint); behaviour changes between minors (0.9.0-pre.7 refuses SQLite files with FTS5 or vec0 tables that 0.8.4 opens); a failed fsync panics by default |
| Footprint | 2.2 MiB RSS per open store before any query (SQLite 0.35 MiB); the first FTS query after opening a 1M store 212 to 337 ms |

**libSQL, also measured (spike S-8, [results](../spikes/libsql/RESULTS.md)).** The owner asked about
libSQL as well: Turso's C fork of SQLite (crates `libsql-rusqlite` / `libsql-ffi`), not the Rust
rewrite above. **Verdict: keep SQLite.** libSQL 0.10.0 is SQLite 3.47.0 with additions; it accepted
the whole design DDL, every pragma and FTS5 option unchanged, with identical query plans and file
sizes, and gave no gain: frequent-term FTS5 ranking was 13-23 % slower, everything else equal within
noise. Its one distinctive feature, the DiskANN vector index, loses to the core-resident codes (§10.3):
recall@50 0.773 with `float1bit` neighbours, 0.958 only with `search_l = 1000` at 184 ms, and 0.994
with `float8` at 26.6 KB per row (about 27 GB at 1M) and 8-14 ms per inserted row, too slow for
the writer lane; a store with that index fails `integrity_check`, writes and `VACUUM` in stock SQLite
tools and cannot live in a `STRICT` table. It sits 7 SQLite minor versions behind, and the public
record shows no backport of the WAL-reset corruption fix (3.51.3) or of the 2025-2026 FTS5, FTS3 and
R-Tree CVE fixes; its README now sends new projects to Turso, the Rust rewrite. Its encryption build (AES-256-CBC, no
HMAC) corrupted bulk writes with `mmap_size` = 64 MiB. Crate trap: `libsql-rusqlite` 0.33.0, the
highest version number, bundles an older SQLite (3.45.1). If encryption at rest is ever needed,
SQLCipher or SQLite3MultipleCiphers over a current SQLite do not require libSQL.

**Entry criteria for a Turso backend** (all of them): Turso 1.0; its FTS stable, with stemming,
diacritics folding and acknowledgement throughput within our budgets; `WITHOUT ROWID` with `UPDATE`,
`DELETE`, secondary indexes and foreign keys; an fsync failure reported as an error, not a panic; a
power-loss test passed. The S-3 harness reruns against a new version by changing one line.

Design changes a Turso backend would need (S-3 §11): rowid tables with composite primary keys for
the `WITHOUT ROWID` tables (until they support DML); FTS indexes `USING fts` on `memories`,
`memory_details` and `episode_messages` and `ngram` indexes for names, with retired rows filtered in
SQL, a tantivy query dialect in the `LexQuery` builder and `meta.degraded: ["stemming"]` until a
stemmer exists; the acknowledgements of a group commit folded into one multi-row `INSERT` per table
(2,317 and 1,840 acks/s at 100k and 1M) with validation before the batch instead of a savepoint per
operation; every partial-index predicate term repeated literally in queries (Turso does not infer
`IS NOT NULL` from equality: H5 without it was a 105 ms full scan at 1M) and no `a = ? AND b IN
(...)` composite seeks (2.8 s at 1M); no `mmap_size`, `journal_size_limit` or `trusted_schema`; a
per-lane catch of the fsync panic; about 2 MiB per open store in the store manager's budget. The
core-resident vector search (§10.3) already removes the need for a vector index in either engine.

**Findings that changed the SQLite design now** (§10.3): FTS5 ranks every match of a frequent term
(122 ms p95 at 1M against 25 ms), and sqlite-vec scans miss the vector budgets (714 ms for exact
top-50 at 1M), so lexical search gets a frequent-term shape and vector search moves to resident
binary codes. The crash test (50 `kill -9` per engine, 0 failures) supports the durability design
with the OS page cache intact. **Power loss** was then tested by spike S-7
([results](../spikes/fleet-durability/RESULTS.md)) with LazyFS, which discards every write not yet
synced: 60 faults during savepoint-per-operation group commits with `synchronous = FULL` lost 0 of
36,944 acknowledged operations, left no partial batch, and `integrity_check`, foreign keys and FTS
stayed consistent every time; the negative control with `NORMAL` lost 1,666 acknowledged operations
in 17 of 20 faults (never atomicity). Not covered: lost metadata (the directory fsync, WAL creation
and truncation) and torn sectors, which need the block-level test of
[evaluation §5](agent-memory-evaluation.md#5-performance-benchmarks). A Turso backend meets its
power-loss entry criterion by passing the same harness with its schema.

### 7.1 Files and pragmas

- Per store file: `journal_mode = WAL`, `synchronous = FULL` (or `NORMAL` by configuration), on
  macOS `fullfsync = ON` and `checkpoint_fullfsync = ON` when durability is `full`,
  `foreign_keys = ON`, `busy_timeout = 5000`, `trusted_schema = OFF`, `temp_store = MEMORY`,
  `wal_autocheckpoint = 1000`, `journal_size_limit = 67108864`, `application_id = 0x414d454d`,
  `user_version = <schema_version>`. Cache and mmap sizes are set by the store manager (§7.2).
- Durability per transaction class. **An acknowledgement, an admin operation's answer, an
  idempotency (`ops_log`) row or a spool replay's answer is never released on a `NORMAL` commit
  alone**: its batch is durable first, by a `FULL` commit (design A of §7.3, the registry,
  one-shot commands) or by the WAL-sync stage of design B. Pipeline, maintenance and
  read-side-effect batches commit with `NORMAL` and nothing waits for their sync: in WAL mode a crash
  loses no committed data, and a power loss drops the last such commits as a whole, never part of
  one (S-7), so their jobs simply run again. A later synced commit of the same WAL covers every
  earlier frame. Under design A these batches commit on the lane thread with `NORMAL`, and only
  foreground batches go to the commit pool with `FULL` (confirmed in round 14). Nothing derived from
  a background commit may be handed out as permanent before it is durable: the event stream (P3b)
  serves events only up to the last durable sequence, so a resume token never names an event a
  power loss could take back.
- Term statistics come from `fts5vocab` tables (`row` mode) that each connection creates in its
  own `temp` schema on open (`temp.memory_fts_vocab`, `temp.detail_fts_vocab`), so the store's
  schema is unchanged and nothing is persisted for them.
- No SQLite extension is loaded or registered: vector search runs in the core (§10.3), so
  sqlite-vec is not a dependency. Bundled SQLite ≥ 3.45 (FTS5 `contentless_delete` and `trigram`,
  generated columns, `STRICT`); S-3 used 3.54.1.

### 7.2 Store manager: open handles, pools, idle close

The store manager (in `agent-memory-core::runtime`) keeps an LRU of open agent stores.

| Setting | Default | Notes |
| --- | --- | --- |
| `stores.max_open` | 256 | File descriptors (S-7): a writer uses 3 (`memory.db`, `-wal`, `-shm`), with design B the stage 1 (its `-wal` descriptor, kept until the store closes), each open reader 2 more (the `-shm` mapping is shared per process), plus at most 1 deferred `memory.db` descriptor per store (SQLite keeps a closed reader's descriptor while the writer is open, because POSIX locks are per process). `max_open` is lowered to the largest value whose stores and `max_open / 2` readers fit: `5 × max_open + 2 × (max_open / 2) ≤ RLIMIT_NOFILE − reserve` (reserve 256 for sockets, listeners, logs and the model files; the formula first written, `(RLIMIT_NOFILE − reserve − 2 × readers) / 5`, was circular because the readers depend on `max_open`; round 19, as built in `FleetPlan`). The server raises `RLIMIT_NOFILE` to its hard limit at start and refuses to start when not even one store fits. S-7 measured about 1,080 descriptors with 256 stores and 64 readers |
| Per open store | 1 writer connection (owned by its lane) + up to 6 reader connections, opened lazily | Readers are `SQLITE_OPEN_READ_ONLY`, `query_only = 1`. One of them is left for reads that are not Recalls. With 2, four sandboxes recalling on one agent at once got `busy` in about 6.5 % of calls (P1a A13), with 4 none did (round 20). With 6, fewer answers of 8 clients at 1M memories go out unchecked (round 75, AM-ADR-163). Recalls that wait go in the order they came |
| Global readers | `max_open / 2` connections (128 by default) | Kept with the most recently used stores and LRU-evicted, so most reads of an open store find a reader (with 64 readers for 256 stores, 22-57 % of S-7's hits had to open one). The per-store cap does not change the formula: the process still holds at most `max_open / 2` readers whatever the cap, so `5 × max_open + 2 × (max_open / 2)` stands (a store can hold up to 6 of the pool, taking idle ones from the least recently used other stores). A read waits ≤ 100 ms for a reader and a Recall ≤ 1 s for its turn (five run at once in a store; AM-ADR-136, AM-ADR-163), then it answers `busy` with its own message, "no read connection came free in time; retry" (not the writer lane's "full") |
| Page cache | 256 MiB global: readers 1.5 MiB each (192 MiB at 128), writers 256 KiB each (64 MiB at 256) | A fixed split, not "divided across open connections": 2 MiB for each of 256 writers and 64 readers would need 640 MiB |
| Parsed schema | About 0.5 MiB per connection (schema v1: 33 tables, 91 indexes, 4 FTS5 tables) | In the RSS budget: about 190 MiB for 256 writers and 128 readers, on top of the page cache; `malloc_trim` after evictions, because freed heap is otherwise kept (S-7: 559 MiB after closing 256 stores) |
| mmap | 16 MiB per connection for the 32 most recently used stores, off for the rest | Granted on a store's **second** use. Each SQLite connection maps the file independently. Six readers and a writer can map up to 112 MiB per hot store. Explicit tuning still sets the size per connection. |
| Idle close | 10 minutes without requests and no pending jobs | `wal_checkpoint(TRUNCATE)`, close, release `store.lock`, on the closer thread. The server's housekeeping thread checks every 30 s (and runs the background migrator one step at a time, §13); an open handle never touched since it opened gets its idle clock from the first sweep that sees it |
| Eviction | LRU when `max_open` is reached; a store with queued writes, a commit in flight, unsynced batches or leased jobs is never evicted | **Off the request path**: a closer thread checkpoints and closes (0.8 ms p50 but up to 16 ms p95, S-7); the store manager keeps a few slots free so an open never waits for a close |
| Open cost (open, pragmas, schema check) | Warm (file in the OS page cache): 1.3 / 1.7 ms p50 / p95; **cold: 7.6 / 20.6 ms** (S-7, 10k memories, a virtual disk) | The entity dictionary loads lazily (§11). The first request to a closed store measured +3.2 / 4.2 ms warm and **+21 / 76 ms cold**; the cold case is the normal one for a fleet larger than RAM, and its budget is stated separately ([architecture §8](agent-memory-architecture.md#8-performance-budgets)). On open the manager prefetches the schema and FTS structure pages (`posix_fadvise(WILLNEED)`, through a hook the server passes in from `agent-memory-platform`, since `store-sqlite` has no `unsafe`), to be measured on the reference runner |

SQLite retains its automatic checkpoint at 1,000 WAL pages. With the default FULL
writer, a background pipeline worker can start a passive checkpoint earlier. At most
once a second per store it probes an idle writer for the number of uncheckpointed
frames. At 512 frames it releases the writer and tries to borrow a spare connection
from the process budget, leaving at least one free slot. A busy store, a directory
move or a full pool skips the attempt. The temporary handle checks the store ID.
No worker waits for readers to release a snapshot. Inline calls, explicit drains
and the separate WAL sync stage bypass this optimization.

Idle close and graceful shutdown request a truncating checkpoint. A blocked
truncation returns a busy error, including during physical erasure and detach.
SQLite applies its WAL size limit when it resets a log.

### 7.3 Writer lanes, batching and group commit

The server is the only writer of each store file (`store.lock` is held while open, and
`run/serve.lock` allows one server per data root). Every instance and sub-agent of an agent sends
its writes to that agent's **writer lane**:

- One lane per open store: a queue plus an in-progress flag. A shared pool of writer threads
  (`min(cores, 8)`) runs lanes; a lane is run by at most one thread at a time, so one store has
  exactly one writer and different agents commit in parallel.
- **Group commit.** A lane thread drains what is queued, up to 64 operations or 256 KiB of payload,
  with no collection window (operations that arrive while a batch commits form the next batch; S-7
  found that a 2 ms window only added latency), and runs them in one transaction with a `SAVEPOINT`
  per operation (a refused or failing operation rolls back alone). **A lane thread (the CPU work)
  never waits on an fsync**: the durable commit runs off the CPU threads, with many in flight, by one
  of the two designs below, and only then are the batch's operations answered, so an acknowledgement
  still means durable. Why: with the fsync held by a lane thread, at most `min(cores, 8)` fsyncs are
  in flight; S-7's 100 agents writing one at a time got 730 acks/s with an ack p50 of 110 ms and p95
  of 292 ms, while 16 parallel fsyncs on 16 files reached 8,494/s against 242/s from one thread.
- **Design A, the default: `FULL` commits on a commit pool.** The lane thread prepares the batch
  (`BEGIN IMMEDIATE`, the savepoints and statements) and hands the open transaction to a commit pool
  sized for I/O concurrency (up to 64 threads blocked in `COMMIT`), which commits with
  `synchronous = FULL` and answers the batch; the lane thread takes another lane at once. A store's
  next batch forms while its commit is in flight and starts when it returns (its one writer
  connection). This relies entirely on SQLite's own durability logic, including its directory sync
  when a new `-wal` file is first synced, and touches no WAL internals.
- **Design B, an optional optimisation: `NORMAL` commits and a WAL-sync stage.** The lane thread
  commits with `synchronous = NORMAL` and hands the batch to a durability stage, which makes the
  store's `-wal` durable and then releases the batch's acknowledgements in commit order. Its
  advantages over A: a store's next batch commits while the previous sync is in flight and one
  `fdatasync` covers several batches of one store, and `syncfs` or `F_FULLFSYNC` rounds cover every
  store at once. Modes: on Linux `files` (`fdatasync` of each dirty `-wal`, up to 64 in flight, one
  per store at a time; a sync started after a batch's commit covers it and every earlier frame of
  that WAL) or `syncfs` (one `syncfs()` per round for all stores); on macOS one `F_FULLFSYNC` per
  round (a device-wide flush). Because SQLite then never syncs the WAL itself, the stage owns three
  rules that SQLite's `FULL` path would otherwise cover:
  1. **The WAL's directory entry.** Store connections set `SQLITE_FCNTL_PERSIST_WAL`, so the `-wal`
     file is created once and survives close (idle close and eviction would otherwise delete it and
     every reopen create a new one); `journal_size_limit` and `wal_checkpoint(TRUNCATE)` still
     bound it by truncating, not deleting. Whenever the stage sees a WAL inode it has not synced the
     directory for (the first after open, or any new one), it `fsync`s the store's directory before
     releasing any acknowledgement that depends on that WAL: otherwise a power cut can leave a
     freshly created WAL, holding acknowledged commits, missing from the directory.
  2. **No stale descriptor.** The stage opens its `-wal` descriptor only after SQLite has created
     the file (the store's open sequence does), never with `O_CREAT`, and keeps it while the store
     is open. It compares the descriptor's `(st_dev, st_ino)` with the path's when the store opens,
     after every `wal_checkpoint(TRUNCATE)` and after any close and reopen of a store connection; on a
     mismatch (the file was deleted and recreated: a reopen, an external tool, a restore) it reopens
     the descriptor, syncs it and the directory, and only then releases anything, so it never
     syncs an unlinked inode in place of the real WAL. With `PERSIST_WAL` and the store's
     connections held open while it is open the inode is stable; the check is the safety net.
  3. **`syncfs` only on a file system of its own.** `syncfs()` flushes metadata too, so rule 1 does
     not apply in that mode, but it flushes every dirty page of the file system, other tenants'
     included. The server therefore accepts `syncfs` only when the data root is the root of its own
     file system, checked at startup by comparing the data root's `st_dev` with its parent's, and
     refuses to start otherwise. On macOS rule 1 applies to `F_FULLFSYNC` rounds as on Linux.

  An idempotent replay that finds its stored response waits until that row's batch is durable.
  Readers may see a batch before it is durable (before its acknowledgement); a power cut in that
  window removes it as if never written.
- **How the design is chosen.** A is the default. B becomes the default only if the reference
  runner's bench ([evaluation §5](agent-memory-evaluation.md#5-performance-benchmarks)) shows a clear
  gain over A: at least 25 % more acknowledgements per second within the ack p95 budget, or a 25 %
  lower ack p95 at the same offered load, in the 100-agent case, with no loss in the one-agent
  case. Otherwise B stays an optional optimisation (`durability_mode = "stage"`). **As built in P1a
  (A4, round 19)**: B runs in `files` mode (on macOS each dirty `-wal` gets `F_FULLFSYNC` through
  `sync_data`, one per file; the device-wide `F_FULLFSYNC` rounds are not built) or `syncfs` mode
  (refused at start unless the data root is its own file system); until the server reads the
  configuration file (architecture §12) the mode is `AGENT_MEMORY_DURABILITY_MODE` = `commit`
  (design A, the default), `stage` (B, `files`) or `stage-syncfs` (B, `syncfs`). The decision bench
  on the shared VM did not show B meeting the rule, so **A stays the default**; the numbers are
  provisional until the reference runner (owner decision D2, deferred until after P1). Whichever design
  runs must pass the LazyFS power-loss suite **and** the block-level metadata test, with the cases
  of WAL creation (the first write after open), reopen after eviction, `wal_checkpoint(TRUNCATE)`
  followed by writes, and `journal_size_limit` truncation. S-7 measured only B's `syncfs` form
  (+43 to +131 % over FULL commits held by 4 lane threads); A with a large pool was not measured.
- **Priorities inside a lane**: acknowledgements of new memories and admin operations first,
  then other foreground writes, then pipeline stage commits, then maintenance, then **read side
  effects** (exposures, use events, `recalled` events, anchor staleness), which are fire-and-forget,
  coalesced per memory, outside any read's latency, dropped (and counted) under back-pressure, and
  never recorded in `ops_log` or idempotency ([ingestion §3.8](agent-memory-ingestion.md#38-side-effects-of-reads)).
- **Background transactions are short**: while a foreground operation is queued, a background
  transaction holds the lane for at most 5 ms of work on Linux (10 ms on macOS) and commits early
  (the lane thread checks the foreground queue between background operations); with no foreground
  work waiting, maintenance batches may run up to 50 ms. A foreground acknowledgement therefore
  waits at most about one short batch.
- **Back-pressure**: lane queue ≤ 4,096 operations; beyond it writes answer `busy` with
  `retry_after_ms` (pipeline thresholds and rate limits: [ingestion §3.5](agent-memory-ingestion.md#35-back-pressure-and-rate-limits)).
- Acknowledgement budget (server side, p95): ≤ 5 ms on Linux NVMe, ≤ 15 ms on macOS
  (`F_FULLFSYNC`); with 100 agents writing one at a time at the nominal 2,000 acks/s in total
  (20/s each), ≤ 10 ms on Linux NVMe.
- Engine capacity targets (P1b bench on the reference runner's NVMe, **with the per-agent rate
  limits raised**, because the defaults of [ingestion §3.5](agent-memory-ingestion.md#35-back-pressure-and-rate-limits)
  deliberately cap a single agent far lower): ≥ 2,000 `remember` acks/s for one agent from 16
  concurrent clients; ≥ 10,000/s across 100 agents **with one writer per agent** (no batching
  inside a lane: the case that needs many durable commits in flight). The full `remember` path of
  [ingestion §3.1](agent-memory-ingestion.md#31-intake-and-acknowledgement) costs about 0.4 ms of CPU
  per operation on S-7's VM, which caps one lane at about 2,600 operations/s before any fsync.
- S-7 measured these budgets on a shared VM whose virtual disk had a bare fsync p95 of 5.5 ms: one
  agent with 16 writers reached 1,501 acks/s with an ack p95 of 19 ms. **Every fsync-bound number is
  re-measured on the reference runner's NVMe** before a budget is accepted or re-budgeted; the
  budgets stand until then.

### 7.4 DDL (store schema version 1)

```sql
CREATE TABLE store_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
-- schema_version, store_id, agent_id, engine_version, active_space, created_at

CREATE TABLE sessions (
  rid           INTEGER PRIMARY KEY,
  id            TEXT NOT NULL UNIQUE CHECK (length(id) <= 128),
  parent_rid    INTEGER REFERENCES sessions(rid) ON DELETE SET NULL,  -- sub-agent of this session
  label         TEXT,                                   -- instance or sub-agent label
  model         TEXT,                                   -- model label reported by the host or client
  workspace_rid INTEGER,                                -- the repo node of the session (nodes.rid)
  started_at    INTEGER NOT NULL,
  last_seen_at  INTEGER NOT NULL,
  ended_at      INTEGER
) STRICT;

CREATE TABLE epochs (
  epoch INTEGER PRIMARY KEY, label TEXT NOT NULL, stack TEXT, created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE nodes (
  rid         INTEGER PRIMARY KEY,
  id          TEXT NOT NULL UNIQUE,                     -- UUIDv7
  ref         TEXT NOT NULL,                            -- 'n-' + last 10 hex
  name        TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
  name_key    TEXT NOT NULL,                            -- NFKC, lower case, runs of whitespace, - and _ folded to one _, trimmed (recall §2.1)
  disambig    TEXT NOT NULL DEFAULT '',                 -- '' or identity hash
  kind        TEXT NOT NULL,
  is_self     INTEGER NOT NULL DEFAULT 0 CHECK (is_self IN (0,1)),
  merged_into INTEGER REFERENCES nodes(rid) ON DELETE SET NULL,
  summary     TEXT,
  trust       INTEGER NOT NULL CHECK (trust BETWEEN 0 AND 4),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
) STRICT;
CREATE UNIQUE INDEX nodes_key  ON nodes(name_key, disambig) WHERE merged_into IS NULL;
CREATE INDEX        nodes_ref  ON nodes(ref);
CREATE UNIQUE INDEX nodes_self ON nodes(is_self) WHERE is_self = 1;

CREATE TABLE node_aliases (
  alias_key TEXT NOT NULL,
  node_rid  INTEGER NOT NULL REFERENCES nodes(rid) ON DELETE CASCADE,
  alias     TEXT NOT NULL,
  PRIMARY KEY (alias_key, node_rid)
) STRICT, WITHOUT ROWID;
CREATE INDEX node_aliases_node ON node_aliases(node_rid);

CREATE TABLE node_identities (
  namespace   TEXT NOT NULL CHECK (length(namespace) BETWEEN 1 AND 32),
  external_id TEXT NOT NULL CHECK (length(external_id) BETWEEN 1 AND 128),
  node_rid    INTEGER NOT NULL REFERENCES nodes(rid) ON DELETE CASCADE,
  asserted_by TEXT NOT NULL,
  trust       INTEGER NOT NULL CHECK (trust BETWEEN 0 AND 4),
  created_at  INTEGER NOT NULL,
  PRIMARY KEY (namespace, external_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX node_identities_node ON node_identities(node_rid);

-- Trigram index over each node's name and aliases (rowid = nodes.rid): fuzzy and substring search.
CREATE VIRTUAL TABLE node_names USING fts5(names, content = '', contentless_delete = 1,
                                           tokenize = 'trigram');

CREATE TABLE predicates (
  name          TEXT PRIMARY KEY CHECK (length(name) BETWEEN 2 AND 48),
  family        TEXT NOT NULL CHECK (family IN ('structural','lineage','social','work','attribute','custom')),
  cardinality   TEXT NOT NULL CHECK (cardinality IN ('one','many')),
  inverse       TEXT,
  symmetric     INTEGER NOT NULL DEFAULT 0 CHECK (symmetric IN (0,1)),
  subject_kinds TEXT NOT NULL DEFAULT '*',
  object_kinds  TEXT NOT NULL DEFAULT '*',
  in_check      INTEGER NOT NULL DEFAULT 0 CHECK (in_check IN (0,1)),
  builtin       INTEGER NOT NULL DEFAULT 0 CHECK (builtin IN (0,1)),
  description   TEXT NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE sources (
  rid           INTEGER PRIMARY KEY,
  id            TEXT NOT NULL UNIQUE,
  ref           TEXT NOT NULL,                          -- 's-' + last 10 hex
  node_rid      INTEGER NOT NULL REFERENCES nodes(rid) ON DELETE CASCADE, -- the document or file entity
  uri           TEXT NOT NULL UNIQUE CHECK (length(uri) <= 1024),
  kind          TEXT NOT NULL CHECK (kind IN ('document','file','web','other')),
  version       TEXT,                                   -- host or client version label
  content_hash  TEXT NOT NULL,                          -- blake3 of the version last read
  authority     INTEGER NOT NULL DEFAULT 0 CHECK (authority IN (0,1,2)),  -- none system admin (asserted by an admin client)
  rule_policy   INTEGER NOT NULL DEFAULT 1 CHECK (rule_policy IN (0,1,2)), -- ignore propose adopt
  asserted_by   TEXT,
  state         INTEGER NOT NULL DEFAULT 0 CHECK (state IN (0,1,2)),       -- current changed gone
  reads         INTEGER NOT NULL DEFAULT 0,
  first_read_at INTEGER NOT NULL,
  last_read_at  INTEGER NOT NULL
) STRICT;
CREATE INDEX sources_node ON sources(node_rid);

CREATE TABLE source_chunks (
  source_rid    INTEGER NOT NULL REFERENCES sources(rid) ON DELETE CASCADE,
  anchor        TEXT NOT NULL CHECK (length(anchor) BETWEEN 1 AND 256),   -- '#' = whole document
  hash          TEXT NOT NULL,                          -- blake3 of the chunk text at last read
  seen_version  TEXT,
  state         INTEGER NOT NULL DEFAULT 0 CHECK (state IN (0,1,2)),      -- current changed removed
  PRIMARY KEY (source_rid, anchor)
) STRICT, WITHOUT ROWID;

CREATE TABLE memories (
  rid            INTEGER PRIMARY KEY,                   -- FTS and vector rowid
  id             TEXT NOT NULL UNIQUE,                  -- UUIDv7
  ref            TEXT NOT NULL,                         -- 'm-' + last 10 hex
  authority      INTEGER NOT NULL CHECK (authority IN (1,2,3,4)),   -- heuristic preference fact rule
  kind           INTEGER NOT NULL CHECK (kind IN (1,2,3,4,5)),      -- world experience opinion observation procedure
  class          INTEGER GENERATED ALWAYS AS (CASE WHEN authority = 4 THEN 4
                   WHEN authority = 1 THEN 3 WHEN kind IN (2,4) THEN 1 ELSE 2 END) VIRTUAL,
  row_version    INTEGER NOT NULL DEFAULT 0,            -- bumped on every change; stage processors check it
                                                        -- 1 episodic 2 semantic 3 procedural 4 rule
  origin         INTEGER NOT NULL CHECK (origin BETWEEN 1 AND 8),
                   -- 1 remember 2 capture 3 extracted 4 reflection 5 projection 6 import 7 manifest 8 admin (rules, identity edits)
  trust          INTEGER NOT NULL CHECK (trust BETWEEN 0 AND 4),       -- 0 admin 1 system 2 person 3 agent 4 external
  status         INTEGER NOT NULL CHECK (status IN (0,1,2,3,4,5)),  -- proposed staged active probation suspect retired
  retired_reason TEXT CHECK (retired_reason IN
                   ('retracted','aborted','evicted','deprecated','rewritten','merged')),
  stage          INTEGER NOT NULL DEFAULT 0 CHECK (stage BETWEEN 0 AND 4),
                   -- 0 received 1 encoded 2 appraised 3 linked 4 consolidated
  tier           INTEGER NOT NULL DEFAULT 0 CHECK (tier IN (0,1,2)),    -- hot warm cold
  sensitivity    INTEGER NOT NULL DEFAULT 0 CHECK (sensitivity IN (0,1)), -- normal personal
  polarity       INTEGER NOT NULL DEFAULT 0 CHECK (polarity IN (-1,0,1)),
  rule_scope     INTEGER CHECK (rule_scope IN (1,2)),                   -- always on_match
  rule_key       TEXT CHECK (length(rule_key) <= 128),                  -- host-stable key for applied rules
  text           TEXT NOT NULL CHECK (length(text) BETWEEN 1 AND 2000), -- the gist
  text_hash      INTEGER NOT NULL,                      -- 64-bit blake3 of the normalized gist
  search_extra   TEXT NOT NULL DEFAULT '',              -- entity names, split identifiers, tags
  subject_rid    INTEGER REFERENCES nodes(rid),
  predicate      TEXT,
  object_rid     INTEGER REFERENCES nodes(rid),
  confidence     REAL NOT NULL DEFAULT 1.0 CHECK (confidence BETWEEN 0.0 AND 1.0),
  stack          TEXT,
  epoch          INTEGER NOT NULL DEFAULT 1,
  session_rid    INTEGER REFERENCES sessions(rid) ON DELETE SET NULL,
  trajectory_id  TEXT,
  supersedes_rid INTEGER REFERENCES memories(rid) ON DELETE SET NULL,
  valid_from     INTEGER NOT NULL,
  valid_to       INTEGER,
  time_bounded   INTEGER NOT NULL DEFAULT 0 CHECK (time_bounded IN (0,1)),
  recorded_at    INTEGER NOT NULL,
  retired_at     INTEGER,
  salience       REAL NOT NULL DEFAULT 0 CHECK (salience BETWEEN 0 AND 1),
  valence        REAL NOT NULL DEFAULT 0 CHECK (valence BETWEEN -1 AND 1),
  surprise       REAL NOT NULL DEFAULT 0 CHECK (surprise BETWEEN 0 AND 1),
  emotion        INTEGER NOT NULL DEFAULT 0 CHECK (emotion BETWEEN 0 AND 6),
  emotion2       INTEGER NOT NULL DEFAULT 0 CHECK (emotion2 BETWEEN 0 AND 6),
                   -- 0 neutral 1 joy 2 sadness 3 fear 4 anger 5 disgust 6 surprise; the wire's
                   -- Emotion is this + 1 (0 unspecified): neutral and "no label" are both 0 here
  act_events     BLOB,                                  -- last 8 (i64 ms, f32 weight) use events
  act_old_n      REAL NOT NULL DEFAULT 0,               -- folded older uses (Petrov approximation)
  act_old_first  INTEGER,
  decay          REAL NOT NULL DEFAULT 0.5,
  tier_check_at  INTEGER,                               -- when activation next crosses a tier threshold
  u_alpha        REAL NOT NULL DEFAULT 2.0,
  u_beta         REAL NOT NULL DEFAULT 1.0,
  u_obs          INTEGER NOT NULL DEFAULT 0,
  u_probation_wins INTEGER NOT NULL DEFAULT 0,
  support_count  INTEGER NOT NULL DEFAULT 1,
  contradiction_count INTEGER NOT NULL DEFAULT 0,
  source_episode_rid INTEGER,                           -- episodes.rid (transcript evidence)
  source_rid     INTEGER REFERENCES sources(rid) ON DELETE SET NULL, -- document or file it came from
  source_anchor  TEXT,                                  -- chunk anchor, '#' for whole document, or symbol
  source_hash    TEXT,                                  -- chunk or file hash when read
  stale          INTEGER NOT NULL DEFAULT 0 CHECK (stale IN (0,1)),
  extractor      TEXT,
  created_by     TEXT NOT NULL,                         -- credential id (dev_…, tok_…, adm_…) or worker id
  tags           TEXT NOT NULL DEFAULT '',
  CHECK ((subject_rid IS NULL) = (predicate IS NULL) AND (predicate IS NULL) = (object_rid IS NULL)),
  CHECK (valid_to IS NULL OR valid_to >= valid_from),   -- equal: superseded at the instant it began, valid at no instant, kept in history
  CHECK (authority <> 4 OR trust = 0),
  CHECK (authority = 4 OR (polarity = 0 AND rule_scope IS NULL AND rule_key IS NULL)),
  CHECK ((status = 5) = (retired_at IS NOT NULL)),
  CHECK (status <> 0 OR authority = 4),
  CHECK (source_rid IS NULL OR source_anchor IS NOT NULL)
) STRICT;

CREATE INDEX mem_ref        ON memories(ref);
CREATE INDEX mem_recent     ON memories(recorded_at DESC) WHERE status IN (1,2,3,4);
CREATE INDEX mem_session    ON memories(session_rid, recorded_at DESC);
CREATE INDEX mem_salient    ON memories(salience DESC, recorded_at DESC)
                            WHERE status IN (2,3,4) AND salience >= 0.3;
CREATE INDEX mem_class_time ON memories(class, valid_from) WHERE status IN (2,3,4);
CREATE INDEX mem_edges_out  ON memories(subject_rid, predicate, valid_to, valid_from, object_rid, trust, status)
                            WHERE subject_rid IS NOT NULL AND status IN (2,3,4);
CREATE INDEX mem_edges_in   ON memories(object_rid, predicate, valid_to, valid_from, subject_rid, trust, status)
                            WHERE object_rid IS NOT NULL AND status IN (2,3,4);
CREATE INDEX mem_rules      ON memories(rule_scope, status) WHERE authority = 4;
CREATE UNIQUE INDEX mem_rule_key ON memories(rule_key)
                            WHERE rule_key IS NOT NULL AND status IN (0,2) AND valid_to IS NULL;
CREATE INDEX mem_staged     ON memories(trajectory_id) WHERE status = 1;
CREATE INDEX mem_pending    ON memories(stage) WHERE stage < 4;
CREATE INDEX mem_tier_check ON memories(tier_check_at) WHERE tier_check_at IS NOT NULL;
CREATE INDEX mem_dedupe     ON memories(text_hash) WHERE status IN (1,2,3,4);
CREATE INDEX mem_valid_to   ON memories(valid_to) WHERE valid_to IS NOT NULL AND status IN (2,3,4);
CREATE INDEX mem_source     ON memories(source_rid, source_anchor) WHERE source_rid IS NOT NULL;
CREATE INDEX mem_episode    ON memories(source_episode_rid) WHERE source_episode_rid IS NOT NULL;
CREATE INDEX mem_supersedes ON memories(supersedes_rid) WHERE supersedes_rid IS NOT NULL;  -- the foreign key's child column

-- Contentless FTS keyed by memories.rid: O(log n) maintenance; covers superseded memories for as-of.
-- Round 42 (migration 0007, AM-ADR-126): the insert trigger queues the memory in
-- memory_lex_pending instead, the pipeline indexes the queue in batches, and the update and delete
-- triggers leave memory_fts alone for a queued memory (§10.3).
CREATE VIRTUAL TABLE memory_fts USING fts5(text, search_extra, content = '', contentless_delete = 1,
                                           tokenize = 'porter unicode61 remove_diacritics 2');
CREATE TRIGGER memory_fts_ai AFTER INSERT ON memories WHEN new.status <> 5 BEGIN
  INSERT INTO memory_fts(rowid, text, search_extra) VALUES (new.rid, new.text, new.search_extra);
END;
CREATE TRIGGER memory_fts_au AFTER UPDATE OF text, search_extra, status ON memories BEGIN
  DELETE FROM memory_fts WHERE rowid = old.rid;
  INSERT INTO memory_fts(rowid, text, search_extra)
    SELECT new.rid, new.text, new.search_extra WHERE new.status <> 5;
END;
CREATE TRIGGER memory_fts_ad AFTER DELETE ON memories BEGIN
  DELETE FROM memory_fts WHERE rowid = old.rid;
END;

CREATE TABLE memory_link_hints (                       -- inputs of the link stage, recorded at intake; sparse
  memory_rid   INTEGER PRIMARY KEY REFERENCES memories(rid) ON DELETE CASCADE,
  about        TEXT NOT NULL DEFAULT '[]',              -- JSON array: the `about` names and refs as written
  entity_kinds TEXT NOT NULL DEFAULT '{}',              -- JSON object: name -> kind hint (interfaces §8.1)
  triple       TEXT                                     -- JSON [subject, predicate, object] as written (round 14)
) STRICT;
-- The claim columns of memories must be all set or all null, so a written triple waits here until
-- the link stage resolves its nodes; until then `Memory.triple` reports it as written, afterwards
-- the claim's node names (canonical, after merges), on every backend.
-- Written in the intake transaction only when `about`, `entity_kinds` or `triple` is given; the link stage
-- reads it and deletes the row in its applying transaction (a re-run after a lost lease finds it
-- again). Identities and n- refs in `about` are checked at intake; names wait for the link stage.

CREATE TABLE memory_details (
  memory_rid INTEGER PRIMARY KEY REFERENCES memories(rid) ON DELETE CASCADE,
  detail     TEXT NOT NULL CHECK (length(detail) <= 65536),
  archived   INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0,1)),
  archive_at INTEGER                                    -- set by the salience rule (model §4.6)
) STRICT;
CREATE VIRTUAL TABLE detail_fts USING fts5(detail, content = '', contentless_delete = 1,
                                           tokenize = 'porter unicode61 remove_diacritics 2');
CREATE TRIGGER detail_fts_ai AFTER INSERT ON memory_details BEGIN
  INSERT INTO detail_fts(rowid, detail) VALUES (new.memory_rid, new.detail);
END;
CREATE TRIGGER detail_fts_au AFTER UPDATE OF detail ON memory_details BEGIN
  DELETE FROM detail_fts WHERE rowid = old.memory_rid;
  INSERT INTO detail_fts(rowid, detail) VALUES (new.memory_rid, new.detail);
END;
CREATE TRIGGER detail_fts_ad AFTER DELETE ON memory_details BEGIN
  DELETE FROM detail_fts WHERE rowid = old.memory_rid;
END;

CREATE TABLE mentions (
  node_rid   INTEGER NOT NULL REFERENCES nodes(rid) ON DELETE CASCADE,
  memory_rid INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  role       INTEGER NOT NULL CHECK (role BETWEEN 1 AND 5),   -- subject object mention author source
  at         INTEGER NOT NULL,       -- event time: valid_from for episodic, else recorded_at
  salience   REAL NOT NULL,          -- copied from memories; refreshed on re-appraisal
  class      INTEGER NOT NULL,       -- copied from memories
  current    INTEGER NOT NULL CHECK (current IN (0,1)),  -- status in (2,3,4) and not superseded
  sensitive  INTEGER NOT NULL DEFAULT 0 CHECK (sensitive IN (0,1)),
  PRIMARY KEY (node_rid, memory_rid, role)
) STRICT, WITHOUT ROWID;
CREATE INDEX mentions_recent  ON mentions(node_rid, current, at DESC);
CREATE INDEX mentions_salient ON mentions(node_rid, current, salience DESC);
-- Round 44 (migration 0008, AM-ADR-128): both carry their reads' tie breaks, so a read at now
-- walks `current = 1` in order and stops at its LIMIT:
--   mentions_recent  (node_rid, current, at DESC, memory_rid DESC, role)
--   mentions_salient (node_rid, current, salience DESC, at DESC, memory_rid DESC, role)
CREATE INDEX mentions_memory  ON mentions(memory_rid);
-- `current` and `salience` follow the memory in the same transaction. `current` is an index filter,
-- not the truth: a time-bounded memory's own `valid_to` does not clear it (readers re-check validity
-- on the rows they fetch, and the hourly purge clears it once the memory has expired).
CREATE TRIGGER memory_mentions_au AFTER UPDATE OF status, valid_to, salience ON memories BEGIN
  UPDATE mentions SET
    current  = (new.status IN (2,3,4) AND (new.valid_to IS NULL OR new.time_bounded = 1)),
    salience = new.salience
  WHERE memory_rid = new.rid;
END;

CREATE TABLE mention_spans (                            -- where a name or alias occurs; offsets only, never the text
  node_rid   INTEGER NOT NULL REFERENCES nodes(rid) ON DELETE CASCADE,
  target     INTEGER NOT NULL CHECK (target IN (1,2,3)), -- 1 memory gist 2 memory detail 3 episode message
  target_rid INTEGER NOT NULL,                          -- memories.rid (1, 2) or episode_messages.rid (3)
  start      INTEGER NOT NULL CHECK (start >= 0),       -- byte offset in the stored text
  len        INTEGER NOT NULL CHECK (len > 0),
  PRIMARY KEY (node_rid, target, target_rid, start)
) STRICT, WITHOUT ROWID;
CREATE INDEX spans_target ON mention_spans(target, target_rid);
-- Written by the link stage (gists, details) and at capture (episode messages, authors and spotted
-- names); recomputed whenever a text is rewritten; deleted by triggers with their memory (below) or
-- message (episode_fts_ad).
CREATE TRIGGER memory_spans_ad AFTER DELETE ON memories BEGIN
  DELETE FROM mention_spans WHERE target IN (1, 2) AND target_rid = old.rid;
END;

CREATE TABLE links (
  from_rid   INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  type       INTEGER NOT NULL CHECK (type BETWEEN 1 AND 8),
             -- 1 DERIVED_FROM 2 SUPPORTS 3 CONTRADICTS 4 SUPERSEDES 5 SAME_EVENT
             -- 6 FOLLOWED_BY 7 EXEMPLIFIES 8 RELATED
  to_rid     INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  weight     REAL NOT NULL DEFAULT 1.0,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (from_rid, type, to_rid)
) STRICT, WITHOUT ROWID;
CREATE INDEX links_in ON links(to_rid, type);

CREATE TABLE embedding_spaces (
  id            INTEGER PRIMARY KEY,
  name          TEXT NOT NULL UNIQUE,                   -- 'granite-embedding-97m-multilingual-r2@<hash12>/384/c<center8>' (weights and centre hash prefixes)
  model         TEXT NOT NULL,
  weights_hash  TEXT NOT NULL,                          -- blake3 of the weights file
  dims          INTEGER NOT NULL CHECK (dims BETWEEN 8 AND 4096),
  metric        TEXT NOT NULL DEFAULT 'cosine',
  pooling       TEXT NOT NULL,                          -- cls | mean
  query_prefix  TEXT NOT NULL DEFAULT '',
  doc_prefix    TEXT NOT NULL DEFAULT '',
  truncate_dims INTEGER,
  max_tokens    INTEGER NOT NULL,
  code_center   BLOB NOT NULL,                          -- f32 little-endian, dims values: the space's code centre, from the model manifest (§10.3)
  center_hash   TEXT NOT NULL,                          -- blake3 of code_center; a new centre is a new space
  state         TEXT NOT NULL CHECK (state IN ('building','active','retiring')),
  created_at    INTEGER NOT NULL
) STRICT;

CREATE TABLE memory_vectors (                           -- canonical copy: rebuilds, rerank, export
  rid        INTEGER PRIMARY KEY,                       -- rowid table: rows are ~1.5 KB (too large for WITHOUT ROWID)
  space_id   INTEGER NOT NULL REFERENCES embedding_spaces(id),
  memory_rid INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  vec        BLOB NOT NULL,                             -- f32 little-endian, unit L2 norm
  UNIQUE (space_id, memory_rid)
) STRICT;

CREATE TABLE memory_codes (                             -- derived: the resident code index's source, read whole on open (§10.3)
  space_id   INTEGER NOT NULL,                          -- the active space's codes are one contiguous range
  rid        INTEGER NOT NULL REFERENCES memory_vectors(rid) ON DELETE CASCADE,
  code       BLOB NOT NULL,                             -- 1-bit code (dims / 8 bytes = 48 B): sign of each dimension of vec - code_center
  flags      INTEGER NOT NULL,                          -- bits 0-1 tier, 2-4 status, 5 has valid_to: what H17 and H32 filter on
  PRIMARY KEY (space_id, rid)
) STRICT, WITHOUT ROWID;                                -- about 60 B per row: an open reads about 60 MB at 1M, not the 2 GB of memory_vectors
-- No vector index in the database. The core keeps the active space's codes resident per open store
-- (§10.3): a popcount scan picks k' = 32k candidates, reranked exactly by `memory_vectors.rid` here.
-- Child-column indexes for the foreign keys: a memory's delete cascades to its vectors and codes,
-- and the flags trigger finds the codes by vector rid.
CREATE INDEX memory_vectors_memory ON memory_vectors(memory_rid);
CREATE INDEX memory_codes_rid      ON memory_codes(rid);
-- Round 45 (migration 0009, AM-ADR-129): the change log behind the code snapshot files (§10.3).
-- Only a space with a snapshot (its store_meta key `codes_snapshot:<space>` holds the file's
-- sequence number) logs its code updates and deletions; new codes are not logged (they sort above
-- the file's top rid).
CREATE TABLE memory_codes_log (
  seq      INTEGER PRIMARY KEY AUTOINCREMENT,           -- never reused after the log is pruned
  space_id INTEGER NOT NULL,
  rid      INTEGER NOT NULL
);
CREATE INDEX memory_codes_log_space ON memory_codes_log(space_id, seq);
-- Triggers memory_codes_log_au / memory_codes_log_ad: AFTER UPDATE / DELETE ON memory_codes, WHEN
-- the space has a snapshot, insert (space_id, rid).
-- The codes' flags mirror the memory in the same transaction as the change.
CREATE TRIGGER memory_codes_au AFTER UPDATE OF status, tier, valid_to ON memories BEGIN
  UPDATE memory_codes SET flags = (new.tier | (new.status << 2) | ((new.valid_to IS NOT NULL) << 5))
  WHERE rid IN (SELECT rid FROM memory_vectors WHERE memory_rid = new.rid);
END;

CREATE TABLE episodes (
  rid           INTEGER PRIMARY KEY,
  id            TEXT NOT NULL UNIQUE,
  ref           TEXT NOT NULL,                          -- 'e-' + last 10 hex
  session_rid   INTEGER REFERENCES sessions(rid),
  trajectory_id TEXT,
  created_by    TEXT NOT NULL,
  min_trust     INTEGER NOT NULL CHECK (min_trust BETWEEN 0 AND 4),
  bytes         INTEGER NOT NULL,
  occurred_at   INTEGER NOT NULL,
  recorded_at   INTEGER NOT NULL,
  state         INTEGER NOT NULL CHECK (state IN (0,1,2,3)),   -- stored queued done dead
  extracted_at  INTEGER,
  purged_at     INTEGER                                 -- message text removed by an opted-in retention
) STRICT;
CREATE INDEX episodes_recent  ON episodes(recorded_at DESC);
CREATE INDEX episodes_session ON episodes(session_rid, recorded_at DESC);

CREATE TABLE episode_messages (
  rid         INTEGER PRIMARY KEY,
  episode_rid INTEGER NOT NULL REFERENCES episodes(rid) ON DELETE CASCADE,
  seq         INTEGER NOT NULL,
  role        TEXT NOT NULL CHECK (role IN ('user','assistant','tool','system')),
  source      INTEGER NOT NULL CHECK (source BETWEEN 0 AND 4),
  author_rid  INTEGER REFERENCES nodes(rid) ON DELETE SET NULL, -- the person or agent who said it
  name        TEXT,                                     -- tool name, or how the host calls the person who said it
  text        TEXT NOT NULL,
  UNIQUE (episode_rid, seq)
) STRICT;
CREATE INDEX episode_messages_author ON episode_messages(author_rid, episode_rid) WHERE author_rid IS NOT NULL;
CREATE VIRTUAL TABLE episode_fts USING fts5(text, content = '', contentless_delete = 1,
                                            tokenize = 'porter unicode61 remove_diacritics 2');
CREATE TRIGGER episode_fts_ai AFTER INSERT ON episode_messages BEGIN
  INSERT INTO episode_fts(rowid, text) VALUES (new.rid, new.text);
END;
CREATE TRIGGER episode_fts_au AFTER UPDATE OF text ON episode_messages BEGIN
  DELETE FROM episode_fts WHERE rowid = old.rid;
  INSERT INTO episode_fts(rowid, text) VALUES (new.rid, new.text);
END;
CREATE TRIGGER episode_fts_ad AFTER DELETE ON episode_messages BEGIN
  DELETE FROM episode_fts WHERE rowid = old.rid;
  DELETE FROM mention_spans WHERE target = 3 AND target_rid = old.rid;
END;

-- Schema version 2 (I2, extraction; additive: tables only, migration 0002_episode_evidence).
CREATE TABLE episode_message_memories (                -- which memories a captured message was also written as
  episode_rid INTEGER NOT NULL REFERENCES episodes(rid) ON DELETE CASCADE,
  seq         INTEGER NOT NULL,
  memory_rid  INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  PRIMARY KEY (episode_rid, seq, memory_rid)
) STRICT, WITHOUT ROWID;
CREATE INDEX episode_message_memories_memory ON episode_message_memories(memory_rid);
CREATE TABLE memory_evidence (                          -- the messages an extracted memory cites (its provenance, V14)
  memory_rid  INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  episode_rid INTEGER NOT NULL REFERENCES episodes(rid) ON DELETE CASCADE,
  seq         INTEGER NOT NULL,
  PRIMARY KEY (memory_rid, episode_rid, seq)
) STRICT, WITHOUT ROWID;
CREATE INDEX memory_evidence_episode ON memory_evidence(episode_rid, seq);

-- Schema version 4 (T1, round 27: threads and provenance; additive: columns and indexes, migration
-- 0004_threads). A session records what kind of thread it is, a title, the host's link to reopen
-- it and the parent message it was forked from (set once); a captured message records whether the
-- host injected it (never extracted) and a hash of role and text that a forked session's capture
-- checks against its fork lineage (`model::thread::message_hash`).
ALTER TABLE sessions ADD COLUMN kind INTEGER CHECK (kind IN (0,1,2,3));   -- main thread subagent task
ALTER TABLE sessions ADD COLUMN title TEXT CHECK (length(title) <= 128);
ALTER TABLE sessions ADD COLUMN link TEXT CHECK (length(link) <= 512);
ALTER TABLE sessions ADD COLUMN fork_rid INTEGER REFERENCES sessions(rid) ON DELETE SET NULL;
ALTER TABLE sessions ADD COLUMN fork_episode TEXT;                       -- the parent's episode ref
ALTER TABLE sessions ADD COLUMN fork_seq INTEGER;
ALTER TABLE episode_messages ADD COLUMN injected INTEGER NOT NULL DEFAULT 0 CHECK (injected IN (0,1));
ALTER TABLE episode_messages ADD COLUMN hash INTEGER;
CREATE INDEX episode_messages_hash ON episode_messages(hash) WHERE hash IS NOT NULL;
CREATE INDEX episodes_ref ON episodes(ref);

-- Schema version 5 (P2 C4c, round 36, migration 0005_project_workspace): job kind 16,
-- `project_workspace`; the jobs table is rebuilt (same columns, rows and indexes) to widen its CHECK.
CREATE TABLE pipeline_jobs (
  rid              INTEGER PRIMARY KEY,
  kind             INTEGER NOT NULL CHECK (kind BETWEEN 1 AND 16),
    -- 1 encode 2 appraise 3 link 4 extract 5 reappraise 6 replay 7 reflect
    -- 8 consolidate_entities 9 decay 10 identity 11 reembed 12 purge 13 project 14 forget_person
    -- 15 consolidate (the fourth stage, ingestion §6; numbered last so 1-14 keep their values)
    -- 16 project_workspace (a projection of a workspace document the server read itself)
  target           TEXT NOT NULL,                       -- 'm:<rid>' | 'e:<rid>' | 's:<source rid>' | 't:<trajectory>' | '*'
  priority         INTEGER NOT NULL,                    -- higher first; model §4.6
  state            INTEGER NOT NULL CHECK (state IN (0,1,3)),  -- ready leased dead (done rows are deleted)
  attempts         INTEGER NOT NULL DEFAULT 0,
  next_attempt_at  INTEGER NOT NULL,
  lease_token      TEXT,
  lease_owner      TEXT,
  lease_expires_at INTEGER,
  last_error       TEXT,                                -- redacted, <= 1 KiB
  created_at       INTEGER NOT NULL
) STRICT;
CREATE INDEX jobs_ready ON pipeline_jobs(state, priority DESC, next_attempt_at) WHERE state IN (0,1);
CREATE UNIQUE INDEX jobs_once ON pipeline_jobs(kind, target) WHERE state = 0;
-- Schema version 12 (migration 0012_jobs_ready_by_kind).
CREATE INDEX jobs_ready_by_kind ON pipeline_jobs(kind, state, next_attempt_at) WHERE state IN (0,1);
-- Coalescing only merges into a *ready* job. When a job for the same target is leased, a new ready
-- job is enqueued behind it, so updates that arrive during processing are never lost.

CREATE TABLE signals (                                  -- appraisal evidence, append-only
  rid          INTEGER PRIMARY KEY,
  memory_rid   INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  channel      INTEGER NOT NULL CHECK (channel BETWEEN 1 AND 10),
    -- 1 feedback 2 outcome 3 stakes 4 surprise 5 tag 6 goal 7 repetition 8 social 9 novelty 10 self_report
  value        REAL NOT NULL CHECK (value BETWEEN 0 AND 1),
  valence      REAL CHECK (valence BETWEEN -1 AND 1),
  tags         TEXT NOT NULL DEFAULT '',                -- success failure loss near_miss blocked rejected praised corrected
  source_kind  TEXT NOT NULL,                           -- ci test review merge revert incident cost person admin hook agent engine
  source_trust INTEGER NOT NULL CHECK (source_trust BETWEEN 0 AND 4),
  evidence     TEXT,                                    -- ref of the capture event, episode message or memory
  at           INTEGER NOT NULL
) STRICT;
CREATE INDEX signals_memory ON signals(memory_rid);

CREATE TABLE self_report_stats (                        -- calibration per reporting model and dimension
  model TEXT NOT NULL, dimension TEXT NOT NULL,
  n INTEGER NOT NULL, mean REAL NOT NULL, m2 REAL NOT NULL, updated_at INTEGER NOT NULL,
  PRIMARY KEY (model, dimension)
) STRICT, WITHOUT ROWID;

CREATE TABLE core_memories (
  rid             INTEGER PRIMARY KEY,
  id              TEXT NOT NULL UNIQUE,
  ref             TEXT NOT NULL,                        -- 'c-' + last 10 hex
  memory_rid      INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  facet           INTEGER NOT NULL CHECK (facet BETWEEN 1 AND 6),
    -- 1 purpose 2 value 3 relationship 4 lesson 5 style 6 self_knowledge
  counterpart_rid INTEGER REFERENCES nodes(rid) ON DELETE CASCADE, -- relationship facet
  status          INTEGER NOT NULL CHECK (status BETWEEN 0 AND 5),
    -- 0 candidate 1 probation 2 active 3 demoted 4 superseded (evolved) 5 reverted
  strength        REAL NOT NULL,
  evidence_count  INTEGER NOT NULL,
  supersedes_rid  INTEGER REFERENCES core_memories(rid) ON DELETE SET NULL,   -- the version it evolved from
  last_change     INTEGER,                              -- identity_log.seq of the latest change
  proposed_at     INTEGER NOT NULL,
  activated_at    INTEGER,
  probation_until INTEGER,
  ended_at        INTEGER,
  CHECK (facet <> 3 OR counterpart_rid IS NOT NULL)
) STRICT;
CREATE UNIQUE INDEX core_memory      ON core_memories(memory_rid) WHERE status IN (0,1,2);
CREATE INDEX        core_active      ON core_memories(status, facet, strength DESC);
CREATE INDEX        core_counterpart ON core_memories(counterpart_rid, status) WHERE counterpart_rid IS NOT NULL;

CREATE TABLE identity_log (                            -- the admin's change feed reads this table
  seq         INTEGER PRIMARY KEY,
  at          INTEGER NOT NULL,
  change      TEXT NOT NULL CHECK (change IN ('form','activate','evolve','demote','revert','edit')),
  core_rid    INTEGER REFERENCES core_memories(rid) ON DELETE SET NULL,   -- NULL after an agent-wide purge
  facet       INTEGER NOT NULL CHECK (facet BETWEEN 1 AND 6),
  actor       TEXT NOT NULL,                            -- 'engine' or an admin credential id
  reason      TEXT NOT NULL,
  text_before_rid INTEGER REFERENCES memories(rid) ON DELETE SET NULL,     -- the texts are memories, never copied here
  text_after_rid  INTEGER REFERENCES memories(rid) ON DELETE SET NULL,
  etag_before TEXT NOT NULL,
  etag_after  TEXT NOT NULL
) STRICT;
CREATE INDEX identity_log_core ON identity_log(core_rid, seq);

CREATE TABLE identity_lineage (                         -- model §8.3: which memories caused each change, with weights
  change_seq  INTEGER NOT NULL REFERENCES identity_log(seq) ON DELETE CASCADE,
  memory_id   TEXT NOT NULL,                            -- the memory's UUID: survives a purge of the memory (its text does not)
  role        INTEGER NOT NULL CHECK (role IN (1,2,3)), -- 1 support 2 contradict 3 admin edit
  weight      REAL NOT NULL,                            -- normalized: supports sum to 1, contradictions negative
  raw         REAL NOT NULL,                            -- S · τ · q · c before normalization
  trust       INTEGER NOT NULL CHECK (trust BETWEEN 0 AND 4),
  trigger     INTEGER NOT NULL DEFAULT 0 CHECK (trigger IN (0,1)),   -- new since the previous change: caused this one
  PRIMARY KEY (change_seq, memory_id)
) STRICT, WITHOUT ROWID;

CREATE TABLE forget_log (                               -- audit of forgetting; never holds an erased name, alias, identity or hash of one
  seq             INTEGER PRIMARY KEY,
  at              INTEGER NOT NULL,
  kind            TEXT NOT NULL CHECK (kind IN ('person','subject','source','agent_wide')),
  placeholder_rid INTEGER REFERENCES nodes(rid) ON DELETE SET NULL,   -- person: the placeholder node
  label           TEXT,                                 -- person: 'Person A (forgotten)'
  requested_by    TEXT NOT NULL,                        -- credential id
  attribution     TEXT,                                 -- who asked, as the admin client gave it (never the forgotten person)
  reason          TEXT NOT NULL,                        -- residual-scanned like every text
  counts          TEXT NOT NULL DEFAULT '{}',           -- JSON: memories, details, messages, spans, residual, identities, aliases, reembedded, backups_deleted
  state           TEXT NOT NULL CHECK (state IN ('running','completed','failed')),
  start_revision  INTEGER NOT NULL,
  checkpoint      TEXT                                  -- resumable progress; cleared when completed
) STRICT;

CREATE TABLE entity_stats (                             -- derived; rebuildable from mentions and signals
  node_rid      INTEGER PRIMARY KEY REFERENCES nodes(rid) ON DELETE CASCADE,
  mentions      INTEGER NOT NULL DEFAULT 0,
  interactions  INTEGER NOT NULL DEFAULT 0,             -- episodes it authored a message of, plus the feedback it gave (round 23)
  first_at      INTEGER,
  last_at       INTEGER,
  valence_sum   REAL NOT NULL DEFAULT 0,
  valence_n     INTEGER NOT NULL DEFAULT 0,
  salience_max  REAL NOT NULL DEFAULT 0,
  emotions      TEXT NOT NULL DEFAULT '[0,0,0,0,0,0,0]', -- counts by label
  feedback_pos  INTEGER NOT NULL DEFAULT 0,
  feedback_neg  INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE notes (                                    -- committed text
  session_rid      INTEGER NOT NULL DEFAULT 0,          -- 0 = agent-wide (shared by all instances)
  section          TEXT NOT NULL CHECK (length(section) BETWEEN 1 AND 64),
  committed        TEXT NOT NULL DEFAULT '',
  committed_tokens INTEGER NOT NULL DEFAULT 0,
  etag             TEXT NOT NULL,                       -- blake3 prefix of the committed text
  updated_at       INTEGER NOT NULL,
  updated_by       TEXT NOT NULL,
  PRIMARY KEY (session_rid, section)
) STRICT, WITHOUT ROWID;

CREATE TABLE note_deltas (                              -- staged changes, one queue per writing session
  rid          INTEGER PRIMARY KEY,
  scope_rid    INTEGER NOT NULL,                        -- notes.session_rid of the target (0 = agent-wide)
  section      TEXT NOT NULL,
  session_rid  INTEGER NOT NULL REFERENCES sessions(rid) ON DELETE CASCADE,  -- the session that staged it
  op           INTEGER NOT NULL CHECK (op IN (1,2,3)),  -- set append clear
  text         TEXT NOT NULL DEFAULT '',
  if_etag      TEXT,                                    -- set/clear: committed etag the session saw
  created_at   INTEGER NOT NULL
) STRICT;
CREATE INDEX note_deltas_session ON note_deltas(session_rid, scope_rid, section, rid);

CREATE TABLE watchpoints (
  rid           INTEGER PRIMARY KEY,
  id            TEXT NOT NULL UNIQUE,
  ref           TEXT NOT NULL,
  on_entity_rid INTEGER REFERENCES nodes(rid) ON DELETE CASCADE,
  on_file_glob  TEXT,
  on_tool       TEXT,
  text          TEXT NOT NULL CHECK (length(text) BETWEEN 1 AND 500),
  one_shot      INTEGER NOT NULL DEFAULT 1 CHECK (one_shot IN (0,1)),
  trust         INTEGER NOT NULL CHECK (trust BETWEEN 0 AND 4),
  created_at    INTEGER NOT NULL,
  created_by    TEXT NOT NULL,
  done_at       INTEGER,
  CHECK (on_entity_rid IS NOT NULL OR on_file_glob IS NOT NULL OR on_tool IS NOT NULL)
) STRICT;
CREATE INDEX watch_active ON watchpoints(done_at) WHERE done_at IS NULL;

CREATE TABLE exposures (                               -- written as read side effects
  scope         TEXT NOT NULL,                          -- 't:<trajectory>' or 's:<session id>'
  memory_rid    INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  first_rank    INTEGER NOT NULL,
  shown_at      INTEGER NOT NULL,
  PRIMARY KEY (scope, memory_rid)
) STRICT, WITHOUT ROWID;
CREATE INDEX exposures_memory ON exposures(memory_rid);  -- the foreign key's child column

-- F1 (round 26), migration 0003: open harmful or irrelevant verdicts; a helpful verdict deletes them
CREATE TABLE feedback_marks (
  rid         INTEGER PRIMARY KEY,
  memory_rid  INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  verdict     INTEGER NOT NULL CHECK (verdict IN (2, 3)),   -- 2 harmful 3 irrelevant (UseVerdict)
  any_query   INTEGER NOT NULL CHECK (any_query IN (0, 1)),
  terms       BLOB NOT NULL,                                 -- 8 bytes per term hash, little-endian, sorted; empty for any
  at          INTEGER NOT NULL
) STRICT;
CREATE INDEX feedback_marks_memory ON feedback_marks(memory_rid);

CREATE TABLE memory_events (                            -- outbox, written in the same transaction as the change
  seq        INTEGER PRIMARY KEY,                       -- resume token of the event stream
  at         INTEGER NOT NULL,
  kind       INTEGER NOT NULL,                          -- interfaces §10
  subject    TEXT NOT NULL,                             -- 'm:<id>' | 'n:<id>' | 'e:<id>' | 'c:<id>' | 's:<id>' | 'j:<rid>'
  session_id TEXT,
  data       TEXT NOT NULL DEFAULT '{}'                 -- small JSON: stage, tier, salience, emotion, ids; never memory text
) STRICT;
CREATE INDEX events_at ON memory_events(at);

CREATE TABLE ops_log (
  seq             INTEGER PRIMARY KEY,                  -- the store revision
  at              INTEGER NOT NULL,
  op              TEXT NOT NULL,
  caller          TEXT NOT NULL,
  session_id      TEXT,
  affected        TEXT NOT NULL,                        -- JSON array of ids; never memory text
  idempotency_key TEXT,                                 -- set only on successful, non-dry-run writes (ingestion §3.7)
  input_hash      TEXT,                                 -- blake3 of the op, input and write-shaping meta; a repeat with another hash: conflict
  result          TEXT NOT NULL,                        -- 'ok' or an error code
  response        BLOB                                  -- stored response for idempotent replay: the encoded XOutput, <= 4 KiB
) STRICT;
CREATE UNIQUE INDEX ops_idem ON ops_log(caller, idempotency_key) WHERE idempotency_key IS NOT NULL;
-- The hourly purge sets idempotency_key and response to NULL after 24 h, so a key is unique only
-- inside its replay window and can be reused afterwards.

CREATE TABLE tombstones (
  id         TEXT PRIMARY KEY,
  kind       TEXT NOT NULL CHECK (kind IN ('memory','episode','node','watchpoint','core','source')),
  deleted_at INTEGER NOT NULL,
  reason     TEXT NOT NULL
) STRICT;

-- Schema version 13 (migration 0013_standing_wishes).
-- The wishes that `context` lists at the start of every conversation, without a look at the other memories.
CREATE INDEX mem_standing_wishes ON memories(valid_from) WHERE instr(tags, '"standing-wish"') > 0;
```

Notes:

- `memory_fts` covers every non-retired memory including superseded ones (they stay `active` with a
  past `valid_to`), so lexical as-of queries work. Current-time filtering happens in the join with
  `memories` before `LIMIT`.
- The code index holds every memory of the active space until it is deleted, with its tier, its status and whether it
  has a `valid_to`. A search passes over the statuses that it doesn't read, and filters by time after KNN, with oversampling.
  If ended ones fill the shortlist of a search for what holds now, those without a `valid_to` get one of their own (AM-ADR-173).
- `mentions.current`, `mentions.salience` and `mentions.class` are maintained in the same
  transaction as the memory change (status, supersession, re-appraisal), by the
  `memory_mentions_au` trigger in SQLite. `current` is an index filter, never the answer: a
  time-bounded memory keeps it while its own `valid_to` is ahead, readers of `mentions` re-check
  validity on the memory rows they fetch, and the hourly purge clears it for expired rows. H8 and
  H9 apply the read's filter through the join with `memories`, which stays the authority (round 15);
  `current = 1` may narrow the index range first, and give the fan count from the index alone, for
  reads at now without staged rows (staging arrives in P2), when the P1a bench needs it at 100k or
  1M. The memory backend keeps no such column. **Round 44 (AM-ADR-128) does so:** a read at now
  whose statuses are all current ones walks `current = 1` in the index's order until `limit` rows
  pass the filter, adds the rows the filter admits outside `current` (a `valid_to` still ahead,
  through `mem_valid_to`; the caller's own staged rows, through `mem_staged`), and counts the fan
  exactly when no node filled its limit, else from the index (through the join for a trust floor or
  fewer statuses); reads as of a time keep the exact shape. The rows are the exact shape's; a fan
  from the index may also count a current mention whose memory is not valid at now (not valid yet,
  or time-bounded until the hourly purge).
- **Every foreign key whose parent rows are deleted in bulk has an index on its child column**
  (plain, or partial on `IS NOT NULL`, which an equality lookup can use), so a purge never scans a
  large table per deleted row: `memory_vectors(memory_rid)`, `memory_codes(rid)`,
  `memories(supersedes_rid)` and `exposures(memory_rid)` were added in round 14 to the ones the hot
  queries already had. Small tables (`core_memories`, `identity_log`, `watchpoints`, `forget_log`)
  and the claim columns' references to nodes, whose deletes are rare (pseudonymisation re-points
  them first), are scanned instead.
- Foreign keys declare their delete behaviour, so purges never stall: derived and dependent rows
  cascade (mentions, spans, links, details, vectors, signals, core memories, watchpoints on a purged
  entity), and references that must survive become `NULL` (`supersedes_rid`, `author_rid`,
  `session_rid`, `source_rid`, `merged_into`, `identity_log.core_rid`). Forgetting a person deletes
  no memory: it re-points the person's rows to the placeholder node before erasing the old node
  ([ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation)).
- `store_meta` keys used by forgetting: `forgotten_seq` (the next placeholder letter sequence of this
  store) and `privacy_epoch` (bumped by each person forget; worker submissions for jobs claimed under
  an older epoch are refused and re-queued).
- `store_meta` key `appraisal_backfill` (P1b, decision D6, round 21): the cursor of the appraisal
  backfill for a store written before P1b (the last memory row id queued for `reappraise`), `done`
  when it has reached the end. Read and written through `meta_value` and `set_meta_value`; not
  exported, so an imported store runs the backfill again, over the signals it imported.
- Emotion columns (`memories.emotion`, `emotion2`, `entity_stats.emotions`): the stored number is the
  wire's `Emotion` minus one (round 21); a neutral memory and one with no label store 0 and read
  back with no label, and `list --emotion neutral` matches both.
- `store_meta` key `job_payload:<job rid>` (round 19, audit finding 3): what an extraction claim's
  local ids mean, stored in the claim's transaction with the lease (`set_job_payload`): `cN` → the
  memory's UUID, `nN` → the node's ref, with the lease token and the episode. `extract submit`
  resolves the local ids through it, by stable ids, never by position or `rid` (rids are reused:
  no `AUTOINCREMENT`). It is cleared when the job is finished, claimed again, released or requeued,
  and by the purges (dead jobs after 30 days, `forget --agent-wide`). No migration: `store_meta` is a
  plain key-value table.
- `tier_check_at` is when a memory's activation will cross the next tier threshold if it is not
  used again (solved from [model §6](agent-memory-model.md#6-forgetting-as-accessibility)), so the
  decay sweep reads only due rows.
- `mem_rule_key` keeps one current version of an applied rule per key; applying the same key again
  supersedes it ([interfaces §8.9](agent-memory-interfaces.md#89-rules)).

### 7.5 Registry DDL (`registry.db`)

The registry is metadata about stores, never memory content.

```sql
CREATE TABLE stores (
  rid            INTEGER PRIMARY KEY,
  store_id       TEXT NOT NULL UNIQUE,                  -- UUIDv7 from the core's IdSource (NewStore.store_id); backends mint no ids
  agent_id       TEXT NOT NULL UNIQUE,                  -- opaque, [A-Za-z0-9_-]{1,128}: 'agt_01je8q3v7w…' or chosen by the admin
  display_name   TEXT NOT NULL,
  location       TEXT NOT NULL UNIQUE,                  -- relative dir (embedded) or schema name (Postgres)
  layout         TEXT NOT NULL CHECK (layout IN ('embedded','schema_per_agent','shared','memory')),
  state          TEXT NOT NULL CHECK (state IN ('active','detached','migrating','archived')),
  schema_version INTEGER NOT NULL,
  settings       TEXT NOT NULL DEFAULT '{}',            -- quotas, optional retention, high-stakes entities
  created_at     INTEGER NOT NULL,
  archived_at    INTEGER,
  last_used_at   INTEGER                                -- `agent list|show`; written at most every 10 minutes per store and on close
) STRICT;

-- Which stores reference an identity, a source or an applied rule key. Rebuildable from the stores.
CREATE TABLE identity_index (namespace TEXT NOT NULL, external_id TEXT NOT NULL,
  store INTEGER NOT NULL REFERENCES stores(rid), PRIMARY KEY (namespace, external_id, store)) STRICT, WITHOUT ROWID;
CREATE TABLE source_index (uri_hash TEXT NOT NULL,
  store INTEGER NOT NULL REFERENCES stores(rid), PRIMARY KEY (uri_hash, store)) STRICT, WITHOUT ROWID;
CREATE TABLE rule_index (rule_key TEXT NOT NULL,
  store INTEGER NOT NULL REFERENCES stores(rid), PRIMARY KEY (rule_key, store)) STRICT, WITHOUT ROWID;

-- Credentials (access §6, §9). Secrets are never stored: keys as public keys, tokens and codes as blake3 hashes.
CREATE TABLE devices (
  id          TEXT PRIMARY KEY,                          -- dev_<ulid>
  agent_id    TEXT NOT NULL REFERENCES stores(agent_id) ON DELETE CASCADE,
  public_key  BLOB NOT NULL,                             -- P-256 SubjectPublicKeyInfo
  protection  TEXT NOT NULL CHECK (protection IN ('secure_enclave','tpm','keychain','secret_service','file')),  -- secure_enclave: signed builds only; secret_service: never written since round 18
  name        TEXT NOT NULL, platform TEXT NOT NULL,
  enrolled_by TEXT NOT NULL,                             -- the approving admin credential id (automatic approvals: the owner key's id)
  enrolled_at INTEGER NOT NULL, last_used_at INTEGER,
  revoked_at  INTEGER
) STRICT;
CREATE INDEX devices_agent ON devices(agent_id) WHERE revoked_at IS NULL;
CREATE TABLE enrollments (
  id          TEXT PRIMARY KEY,
  code_hash   TEXT NOT NULL UNIQUE,                      -- blake3 of the user code
  agent_id    TEXT,                                      -- or NULL with create_spec
  create_spec TEXT,                                      -- JSON {handle, display_name} for init
  public_key  BLOB NOT NULL, protection TEXT NOT NULL, name TEXT NOT NULL, platform TEXT NOT NULL,   -- protection: as devices (fido2 for an admin key, later)
  source      TEXT NOT NULL,                             -- peer address or 'unix'
  nonce       BLOB NOT NULL,
  state       TEXT NOT NULL CHECK (state IN ('pending','approved','denied','expired')),
  created_at  INTEGER NOT NULL, expires_at INTEGER NOT NULL,
  -- registry v2 (P1a A1; small table, so ADD COLUMN):
  admin_key     INTEGER NOT NULL DEFAULT 0,              -- 1: the request is for an admin key (target admin_key, access §6.3)
  credential_id TEXT,                                    -- approved: the device or admin credential created
  agent_result  TEXT                                     -- approved: the agent the device belongs to
) STRICT;
CREATE TABLE admin_credentials (                         -- registry v2 (round 18): v1 allowed 'polkit' and 'unprotected' and a NULL key;
                                                         -- the v2 migration copies the rows, so such a row fails the CHECK and the migration is refused
  id          TEXT PRIMARY KEY,                          -- adm_<ulid>
  kind        TEXT NOT NULL CHECK (kind IN ('owner','service','fido2')),   -- fido2: a later option
  name        TEXT NOT NULL,
  public_key  BLOB NOT NULL,                             -- P-256 SubjectPublicKeyInfo
  fido2_credential BLOB,                                 -- fido2 (later): the authenticator's credential id
  sign_count  INTEGER,                                   -- fido2 (later): last signature counter seen; must increase
  created_at  INTEGER NOT NULL, revoked_at INTEGER
) STRICT;
CREATE TABLE access_tokens (
  id            TEXT PRIMARY KEY,                        -- tok_<ulid>
  hash          TEXT NOT NULL UNIQUE,                    -- blake3 of the token; the token is never stored
  role          TEXT NOT NULL CHECK (role IN ('agent','admin')),
  agent_id      TEXT,                                    -- agent tokens: the bound agent
  credential_id TEXT NOT NULL,                           -- the device, admin credential or issuing admin (token issue)
  label         TEXT NOT NULL DEFAULT '',
  created_at    INTEGER NOT NULL,
  expires_at    INTEGER NOT NULL,
  revoked_at    INTEGER,
  CHECK ((role = 'agent') = (agent_id IS NOT NULL))
) STRICT;
CREATE INDEX tokens_credential ON access_tokens(credential_id) WHERE revoked_at IS NULL;

-- browser UI login codes and cookie sessions (P3b, access §6.9); values are never stored
CREATE TABLE ui_sessions (
  id            TEXT PRIMARY KEY,                        -- uis_<ulid>
  kind          TEXT NOT NULL CHECK (kind IN ('login_code','session')),
  hash          TEXT NOT NULL UNIQUE,                    -- blake3 of the code or of the cookie value
  csrf_hash     TEXT,                                    -- sessions: blake3 of the CSRF token
  credential_id TEXT NOT NULL,                           -- the admin credential that ran `ui login`
  login_at      INTEGER NOT NULL,                        -- writes allowed until login_at + 5 min
  last_used_at  INTEGER NOT NULL,                        -- idle timeout 30 min
  expires_at    INTEGER NOT NULL,                        -- code: +60 s; session: +8 h
  ended_at      INTEGER,                                 -- code used, logout, expiry, revocation
  CHECK ((kind = 'session') = (csrf_hash IS NOT NULL))
) STRICT;
CREATE TABLE auth_log (                                  -- kept one year; never a token, key or signature
  seq INTEGER PRIMARY KEY, at INTEGER NOT NULL,
  event TEXT NOT NULL,                                   -- enroll_requested | enroll_approved | enroll_auto | enroll_denied | enroll_expired |
                                                         -- enroll_wrong_code | enroll_locked | token_issued | token_renewed | token_revoked |
                                                         -- device_revoked | proof_failed | admin_op | admin_key_added | admin_key_revoked |
                                                         -- tls_rotated | agent_archived | agent_purged | agent_credentials_revoked |
                                                         -- agent_exported | agent_uploaded | agent_imported | agent_detached | agent_attached |
                                                         -- snapshot_imported (P0's auth.json, once) (as built, round 19)
                                                         -- ui_login | ui_logout | ui_action | ui_read (the inspector, v2.2)
  credential_id TEXT, agent_id TEXT, presence TEXT,      -- admin events: the credential's kind (owner | service); the v1 column name is kept (round 18)
  source TEXT, detail TEXT NOT NULL DEFAULT '{}'
) STRICT;
CREATE INDEX auth_log_at ON auth_log(at);                -- registry v2: the one-year expiry and time-ordered reads

CREATE TABLE registry_log (
  seq INTEGER PRIMARY KEY, at INTEGER NOT NULL, actor TEXT NOT NULL,
  change TEXT NOT NULL, store INTEGER, detail TEXT NOT NULL DEFAULT '{}'
) STRICT;
```

## 8. Postgres backend

### 8.1 Layout strategies

The owner's requirement: per-agent logical isolation that stays cheap, on one server, for as many
agents as needed; migrating between layouts later is acceptable.

| Layout | Runtime cost | Per-agent dump, move, drop | Limit | Decision |
| --- | --- | --- | --- | --- |
| Database per agent | Connections are bound to one database, so pools cannot be shared: thousands of agents mean thousands of pools and connections; each database carries its own catalog (several MB copied from `template1`) and autovacuum work; any fan-out needs a connection per database | Cheapest (`DROP DATABASE`) | Low hundreds | **Rejected** |
| `schema_per_agent` | One pool serves every agent, with agent affinity: each transaction runs `SET LOCAL search_path TO am_a_<hash12>, am_shared` (safe with transaction-mode pooling) | Export stream (§14) to back up or move one agent (`pg_dump -n` only below about 100 agents), `ALTER SCHEMA`, `DROP SCHEMA ... CASCADE` | Catalog, files and backend memory (below) | **Default**, at most 1,000 agents per database, with the conditions below |
| `shared` | One set of tables; `agent_rid` leads every key and index; RLS per transaction | Bulk: export stream to move, batched deletes to drop | Row counts only (partitioning) | **Large fleets**: always above 1,000 agents; recommended from a few hundred when agents are created often or the pool cannot be sharded |

**Cost of `schema_per_agent`, measured by S-PG** (spike S-7, Postgres 16, the DDL of §7.4 translated
by the rules of §8.2; [results](../spikes/fleet-durability/RESULTS.md)). Per agent: 33 tables, 91
indexes, 30 TOAST tables with their indexes and 18 identity sequences: **202 `pg_class` rows, 1,158
`pg_attribute` rows, 0.68 MiB of catalog, 1.9 MiB of disk and 202 files**, before any memory.

| Agents per database | Relations | Catalog / database / files | Effect measured |
| --- | --- | --- | --- |
| 100 | 20.6k | 86 MiB / 0.54 GiB / 21k | Hot request 2.7 ms p50 warm; `pg_dump -n` of one agent 1.9 s |
| 1,000 | 202k | 0.7 GiB / 2.1 GiB / 203k | Hot request 2.6 ms p50; a backend touching every schema holds 286 MiB (hot path) to 779 MiB (every table); `pg_dump -n` of one agent 29 s; the whole-database dump fails with the default lock table and takes 89 s with it raised |
| 5,000 | 1.01M | 3.4 GiB / 9.2 GiB / 1.01M | Hot request 2.2 ms p50; one backend serving every agent holds 1.4 GiB; `pg_dump -n` of one agent 156 s; the whole-database dump did not finish in 7 minutes: use `shared` |

The query path does not degrade: warm hot requests stay at 2.2-2.7 ms p50 from 100 to 5,000 schemas,
the same as `shared` with RLS (2.9 ms). What grows is everything else: the first request a backend
serves for an agent costs 30-73 ms and 0.28 MiB of that backend's memory for good (0.78 MiB once
every table is touched: the relcache has no size bound), per-agent dumps read the whole catalog
(O(N²) to back up every agent one by one), and disk and files grow linearly from the first agent.
**1,000 agents per database is therefore a ceiling**, and these conditions are part of the layout,
not optional mitigations:

- **Agent affinity is mandatory**: the pool is sharded by `hash(agent_rid)`, so each backend serves
  a fixed share of the schemas (without it, a 32-connection pool converges to 9 GiB of backend
  memory at 1,000 agents).
- **Backend recycling by schemas touched**: a connection is closed after 200 distinct schemas, as
  well as after 10,000 transactions or 30 minutes.
- **Maintenance on short-lived connections**: migrations, checks and sweeps never run on pooled
  request connections.
- **`max_locks_per_transaction` ≥ 64 × agents / (`max_connections` + `max_prepared_transactions`)**,
  set by the installer, so a whole-database dump can lock every table (33 per agent).
- **Per-agent backup and move use the export stream** (§14), never `pg_dump -n`, above about 100
  agents.
- Statements are not cached across requests: a per-connection statement cache does not survive
  `SET LOCAL search_path` changes (Postgres re-plans), so every request plans its statements; the
  512-entry cache applies to `shared` only.
- **Lazy per-agent migrations** (a schema is migrated when first opened after an upgrade, under an
  advisory lock, with a background migrator for the rest): measured 2.8-4.8 ms per schema, 23 s for
  5,000, for metadata-only changes.

### 8.2 `schema_per_agent` details

- Registry tables live in schema `am_registry`; the built-in predicates in `am_shared` (read-only,
  no memory content). Each agent is schema `am_a_<hash12>` with the tables of §7.4 translated:
  `bigint generated always as identity` for `rid`, `uuid` ids, `bigint` milliseconds, `smallint`
  enums, `jsonb` for JSON columns. The agent's own `predicates` table holds only its custom
  predicates; the core reads the union of `am_shared` built-ins and the agent's table (in SQLite the
  built-ins are seeded into each store).
- Lexical: `search tsvector GENERATED ALWAYS AS (to_tsvector(<cfg>, text || ' ' || search_extra)) STORED`
  with GIN; the core builds `websearch_to_tsquery`-compatible queries. Names: `pg_trgm` GIN on
  `nodes.name_key` and `node_aliases.alias_key`.
- Vectors: `vector(<dims>)` in `memory_vectors`, plus a `hot boolean` column maintained with the
  memory's tier; a partial HNSW index (`vector_cosine_ops`) `WHERE hot` once the hot set exceeds
  50k rows, exact scan below. Each agent has its own index, so no agent filter degrades the ANN
  search.
- Creating an agent runs the DDL in one transaction: **about 240 ms** with `fsync = on` (234 / 251
  / 242 ms p50 at 100 / 1,000 / 5,000 agents), because Postgres 16 syncs every new index file (about
  115 fsyncs per agent), so it scales with the disk's fsync latency, not the catalog. A `shared`
  agent is a registry row (0.7 ms). Bulk creation floods the shared invalidation queue and appeared
  to reset other backends' caches: create agents in batches off peak, or use `shared` when agents
  are created often.

### 8.3 `shared` details

- Every table gains `agent_rid bigint NOT NULL` (the registry surrogate of the agent); every primary
  key and index leads with it: `PRIMARY KEY (agent_rid, rid)`, `edges_out (agent_rid, subject_rid,
  predicate, valid_to, valid_from) INCLUDE (object_rid, trust, status) WHERE ...`, and so on (§10).
  GIN indexes that must lead with `agent_rid` use `btree_gin`.
- Row-level security on every table: `USING (agent_rid = current_setting('am.agent')::bigint)` and
  `WITH CHECK` the same, with `ALTER TABLE ... FORCE ROW LEVEL SECURITY`, and the server connects as
  a role that does not own the tables (owners and superusers bypass RLS otherwise); the backend sets
  `am.agent` with `SET LOCAL` per transaction. Defence in depth behind the core, which already passes
  one agent per call.
- Optional `PARTITION BY HASH (agent_rid)` with 32 partitions (≈ 6k relations in total) when rows
  exceed ~100M, for smaller per-partition indexes and parallel vacuum.
- Vectors: a `bit(<dims>)` binary code column next to the f32 vector; per-agent search scans the
  agent's hot rows by `(agent_rid, tier)` computing Hamming distance, keeps `8k`, and reranks with
  exact cosine. This is a row-by-row scan: at 1M memories per agent it is **not expected to meet**
  the vector budget of §10.1, and no budget is stated for it until P4 measures it (pgvector
  iterative scans are measured then too). Vector-heavy large agents belong in `schema_per_agent`,
  which has a per-agent HNSW index. A shared ANN index filtered to one agent among thousands is not
  relied on.
- Moving or deleting an agent: export stream; batched deletes of 10,000 rows per transaction.

### 8.4 Online migration between layouts

Per agent, without stopping other agents: (1) export the store at revision R (writes continue);
(2) import into the target layout; (3) pause the agent's writer lane (requests queue for at most
5 s, then `busy`); (4) export and apply the delta since R (incremental export from `ops_log`);
(5) verify counts and the footer hash; (6) switch the registry `layout` and `location` atomically;
(7) resume the lane; (8) drop the old schema or delete the old rows in the background. The same
procedure moves an agent between SQLite and Postgres.

### 8.5 Common Postgres settings

Synchronous `postgres` crate with rustls (feature `postgres`); pool of 4-32 connections sharded by
agent; reads `REPEATABLE READ READ ONLY`; writes from the agent's writer lane with
`READ COMMITTED` and row locks; job claims with `FOR UPDATE SKIP LOCKED`; migrations under
`pg_advisory_lock(<agent hash>)`; `synchronous_commit = on`.

**One writer per agent across servers.** With several servers on one database, every write
transaction of an agent first takes `pg_advisory_xact_lock(<agent hash>)`, so the single-writer
guarantee of the writer lane holds across hosts. For efficiency a server may also hold a per-agent
lease (`am_registry.agent_leases`: server id, expiry, renewed every 10 s) and forward that agent's
writes to the lease holder; the advisory lock remains the correctness guarantee. `LISTEN/NOTIFY`
wakes other servers when an agent's events advance.

## 9. Memory backend

State in ordered maps behind one `RwLock` per agent store; write transactions record mutations and
apply them on commit. Core BM25 (k1 = 1.2, b = 0.75) without stemming; a core trigram index for
names; exact cosine. Not durable; export and import work. Intended for ≤ 100k memories per agent.
Its jobs keep no creation time: the 30-day purge of dead jobs reads `next_attempt_at` in its place
(round 19), which a dead job no longer changes.

## 10. Hot queries and indexes

Every query the engine runs on a request path, with the index that serves it. SQLite and
`schema_per_agent` use the column lists below (one store per file or schema); `shared` prefixes
every index with `agent_rid`. A **plan test** in the conformance suite runs `EXPLAIN QUERY PLAN`
(SQLite) and `EXPLAIN` (Postgres, both layouts) for each row on a populated fixture and fails if the
named index is not used or a full scan of `memories`, `mentions` or `nodes` appears. Hot queries are
numbered H1-H32 (Q-numbers are reserved for the owner's questions in REVIEW).

Two rules keep the partial indexes usable: status sets and thresholds that an index predicate names
are emitted as SQL literals (storage port rule 7, §5), and queries that need rows outside a partial
index (an own trajectory's staged rows, a minimum salience below 0.3, retired rows for audits) run as
separate query shapes. **As-of** reads are valid-time reads with current belief: retracted and
otherwise retired rows are excluded, exactly as in current reads. "What did we believe at time T"
(transaction time, including rows retired after T) is an audit query (`TimeSel::BeliefAsOf`,
admin only) with no latency budget.

| # | Query | SQLite index | Postgres index | Rows touched |
| --- | --- | --- | --- | --- |
| H1 | Resolve name exactly | `nodes_key (name_key, disambig)` partial unmerged | unique btree, same | 1-3 |
| H2 | Resolve alias | `node_aliases` PK `(alias_key, node_rid)` | btree PK | 1-5 |
| H3 | Resolve external identity | `node_identities` PK `(namespace, external_id)` | btree PK | 1 |
| H4 | Fuzzy or substring name | `node_names` FTS5 trigram, top 50, Jaccard in core | GIN `gin_trgm_ops` on `name_key`, `alias_key` | ≤ 50 |
| H5 | Out-edges, predicate filter, current or as-of | `mem_edges_out (subject_rid, predicate, valid_to, valid_from, object_rid, trust, status)` covering, partial | btree `(subject_rid, predicate, valid_to, valid_from) INCLUDE (object_rid, trust, status)` partial | ≤ 32 per node; all for `check` |
| H6 | In-edges, predicate filter | `mem_edges_in (object_rid, predicate, ...)` covering, partial | mirror of H5 | ≤ 32 per node; all for `check` |
| H7 | Depth-2 neighbourhood | H5/H6 twice with `IN` lists of ≤ 64 nodes | same | ≤ 2,000 visits |
| H8 | Recent memories mentioning an entity | `mentions_recent (node_rid, current, at DESC, memory_rid DESC, role)` (round 44) | same | `limit` |
| H9 | Salient memories mentioning an entity | `mentions_salient (node_rid, current, salience DESC, at DESC, memory_rid DESC, role)` (round 44) | same | `limit` |
| H10 | What a person said (authored messages) | `episode_messages_author (author_rid, episode_rid)` + `episode_fts` | btree + GIN | ≤ 50 |
| H11 | Recent memories (short-term set) | `mem_recent (recorded_at DESC)` partial | btree partial | `limit` |
| H12 | A session's recent memories | `mem_session (session_rid, recorded_at DESC)` | btree | `limit` |
| H13 | Salience-ordered (reflect, replay, UI) | `mem_salient (salience DESC, recorded_at DESC)` partial `salience >= 0.3` | btree partial | `limit` |
| H14 | Time range or timeline by class | `mem_class_time (class, valid_from)` partial | btree partial | page |
| H15 | As-of by entity | H5/H6 with `valid_from <= t AND (valid_to IS NULL OR valid_to > t)` on index columns | same | ≤ 32 per node |
| H16 | Lexical | `memory_fts`, `detail_fts`, `episode_fts`: top `4 × limit` by FTS5's BM25, computed from the postings, then read and filtered; up to two retries at `16 ×` and `64 ×` when fewer than `limit` survive. Frequent terms: left out of the `MATCH` and scored in the core (§10.3) | GIN on `tsvector`, same oversampling | Queries with non-frequent terms (mixed or rare-only): their posting lists (median 21k rows for real questions at 1M); frequent-only: ≤ 2,000; stores below the 500-row floor: every match (plain BM25) |
| H17 | Vector KNN without cold memories: only for the novelty of a new memory since AM-ADR-173 | Core-resident centred binary codes (built from `memory_codes`; popcount, k' = 32k) + exact rerank by `memory_vectors` primary key `rid` (§10.3) | HNSW per schema / binary scan by `(agent_rid, tier)` | 32k |
| H18 | Rules | `mem_rules (rule_scope, status)` partial (and the rules cache) | btree partial | all rules |
| H19 | Applied rule by key | `mem_rule_key (rule_key)` unique partial | unique btree partial | 1 |
| H20 | Memories from a source (or one chunk) | `mem_source (source_rid, source_anchor)` partial | btree partial | page |
| H21 | Source by URI or entity | `sources` unique `uri`, `sources_node` | btree | 1 |
| H22 | Pending pipeline work (inbox) | `jobs_ready_by_kind (kind, state, next_attempt_at)` seeks eligible kinds and due times; claims then filter active leases and order by `priority DESC, rid ASC`. `mem_pending (stage)` counts unindexed memories | btree partial | `max` |
| H23 | Dedupe on link | `mem_dedupe (text_hash)` partial; triple dedupe via H5 | btree partial | 1-3 |
| H24 | Ref lookup | `mem_ref`, `nodes_ref`, `sources.ref` | btree | 1 |
| H25 | Staged items of a trajectory | `mem_staged (trajectory_id)` partial | btree partial | page |
| H26 | Decay sweep due rows | `mem_tier_check (tier_check_at)` partial | btree partial | batch |
| H27 | Relationship core memory | `core_counterpart (counterpart_rid, status)` | btree | 1 |
| H28 | Entity stats | `entity_stats` PK | btree PK | 1 |
| H29 | Events since a sequence | `memory_events` PK `seq` | btree PK | page |
| H30 | Links of memories | `links` PK `(from_rid, type, to_rid)`, `links_in (to_rid, type)` | btree | ≤ 8 per memory |
| H31 | Idempotent replay | `ops_idem (caller, idempotency_key)` | unique btree | 1 |
| H32 | Vector search over all tiers: what Recall, the curator's context and the search for neighbours do (AM-ADR-173) | The same resident code index including cold entries + rerank by `memory_vectors` primary key | binary scan of the agent's cold rows / HNSW without `WHERE hot` | 32k |

### 10.1 Complexity and budgets per agent

Warm server, reference hardware ([architecture §8](agent-memory-architecture.md#8-performance-budgets)),
p95, one agent store of the given size (memories; entities ≈ memories / 10), excluding query
embedding. Budgets are targets the bench measures at phase exits.

| Query or operation | Complexity | 10k | 100k | 1M |
| --- | --- | --- | --- | --- |
| H1-H3 exact resolution | O(log n) | ≤ 0.2 ms | ≤ 0.3 ms | ≤ 0.5 ms |
| H4 fuzzy resolution | O(trigram postings), top 50 | ≤ 2 ms | ≤ 4 ms | ≤ 8 ms |
| H5/H6 one hop | O(log n + k) | ≤ 0.5 ms | ≤ 1 ms | ≤ 2 ms |
| H7 depth 2 (≤ 200 nodes) | two range scans with `IN` lists | ≤ 3 ms | ≤ 4 ms | ≤ 6 ms |
| H8/H9 an entity's recent or salient memories | O(log n + limit) | ≤ 0.5 ms | ≤ 1 ms | ≤ 1 ms |
| H11-H13 recent, session, salient | O(log n + limit) | ≤ 0.5 ms | ≤ 0.5 ms | ≤ 1 ms |
| H16 lexical, frequent-only queries | the newest-matches window without `bm25()`, then core scoring of the 2,000 candidates: a fixed cost, whatever the store's size | **≤ 10 ms** (round 15: E1 5.5-10 ms) | **≤ 10 ms** (S-6 5.9 ms) | ≤ 25 ms |
| H16 lexical, queries with non-frequent terms (real questions, mixed or rare-only) | the posting lists of the non-frequent terms (a length is read only for a row that can still enter the answer), then core scoring of any frequent terms on the candidates | ≤ 3 ms | ≤ 8 ms | **≤ 70 ms** (owner re-budget, round 11: S-6 65.7 ms p95 mixed, 68.8 ms rare-only with 300 real questions) |
| H17 vector KNN without cold memories | resident popcount scan O(n) in the core + PK rerank of 32k | ≤ 5 ms | ≤ 15 ms | ≤ 40 ms |
| H32 all tiers (binary codes) | the same scan including cold entries + rerank 32k | ≤ 5 ms | ≤ 15 ms | ≤ 40 ms (measured since AM-ADR-173: about 9 ms p50 and p95 with 77 % of the memories cold; before it was 150 ms, for `--deep`) |
| Code index build after open, cold page cache (the `vector_index_loading` window) | sequential range read of the active space in `memory_codes` (about 60 B per memory) | ≤ 20 ms | ≤ 100 ms | ≤ 1 s |
| H20 memories from a source | O(log n + page) | ≤ 0.5 ms | ≤ 1 ms | ≤ 1 ms |
| `about` cold (§10.2) | ~10 indexed round trips | ≤ 8 ms | ≤ 12 ms | ≤ 20 ms |
| `about` cached | O(1) | ≤ 1 ms | ≤ 1 ms | ≤ 1 ms |
| `relations` depth 2 | resolution + H7 + node fetch | ≤ 5 ms | ≤ 6 ms | ≤ 10 ms |
| `remember` ack (server side), Linux / macOS | O(log n), group commit, one durable commit shared by the batch, off the CPU threads (§7.3) | ≤ 5 / 15 ms | ≤ 5 / 15 ms | ≤ 6 / 16 ms |
| Decay sweep | O(due rows) | 1,000 rows ≤ 50 ms | same | same |

Disk: 1.2-1.5 KB per memory with indexes and mentions (S-7 measured 11.9 MB for a 10k store
without the outbox and the operation log, 14.8 MB with them; budget 2.5 KB), + 1.6 KB per 384-dim f32 vector,
+ about 60 B per binary code row in `memory_codes`; 1M memories with vectors ≈ 4-5 GB for that agent (S-3 measured a 4.9 GB
SQLite file at 1M with its benchmark schema). RAM per open store: its share of the page cache plus
its caches (§11), including the resident code index (about 57 MB at 1M memories, §10.3).

S-3 measured the SQLite reference design against these budgets at 100k and 1M memories (shared
4-vCPU VM, p95): H1/H2 ≤ 0.007 ms, H5/H6 ≤ 0.011 ms, H7 ≤ 0.7 ms, H8 ≤ 0.017 ms, a durable one-row
acknowledgement 1.3 / 0.9 ms, group commit 4,936 / 5,325 acks/s, open plus schema check 0.7 ms; the
two misses at 1M (frequent-term lexical, vector scan) are addressed in §10.3.

### 10.2 `about` query plan

For one resolved entity with no cache hit (algorithm and output:
[recall §5](agent-memory-recall.md#5-about-an-entity)):

| Step | Query | Round trips |
| --- | --- | --- |
| Resolve | Entity dictionary cache (0), else H1/H2/H3 (1), else H4 (1) | 0-2 |
| Node, aliases, identities, source record | `nodes` PK + `node_aliases_node` + `node_identities_node` (+ `sources_node` for documents and files) | 1-2 |
| Facts and relations | H5 and H6 for the node, all predicates, `limit` per section | 2 |
| Rules | Rules cache: target or `applies_to` equals the node; a structural walk only when the node has structural out-edges | 0-3 |
| Recent and salient memories | H8 and H9 | 2 |
| Memory rows | `memories` PK `IN` (≤ 60 rids) | 1 |
| Relationship and stats | H27 and H28 | 1-2 |

Total ≈ 8-12 indexed round trips, all bounded by limits. The result is cached (§11).

### 10.3 Search at 1M memories: frequent terms and binary codes (S-3)

**At 1M with stored conversations (after v2.2).** A row's length is the expensive part of BM25: FTS5's
`bm25()` looks it up for every match, over 90 % of the search. The store now ranks matches itself
(`store-sqlite/src/ranked.rs`). It reads the postings (`fts5vocab`, `instance` mode), gives every row the
score it would have with no other words, and reads lengths in that order until no row left can enter the
answer. The answer is FTS5's own, to the last bit. The search of captured messages (`episode_fts`) had
no rule for common words and joined every match with its episode: 1.3 s per recall with 1M messages. It
now ranks by the rarest words while their messages add up to at most max(1 % of all, 5,000), scores
the common words on those candidates, and reads only the candidates' rows. A code index of more than 65,536 codes is
scanned by up to 4 threads
([results](../crates/agent-memory-testkit/external-results/v22-1m-messages/README.md)).

**At 1M (round 44, AM-ADR-128).** On the pinned 1M fixture (1M Wikipedia sentences with real
embeddings, 100k entities, 1.2M mentions) the binary codes keep recall@50 at 0.977 for sentences and
0.969 for questions; H16 p95 is 33-35 ms mixed and 12-15 ms frequent-only; `recall` lexical + graph
p95 38-43 ms. On a reader, a document count of at least 5,000 is cached per store (file and
`store_id`) for at most 60 s, while the index's rows have moved by at most 2 % of the count
(`fts5vocab` reads a term's whole posting list: 15-26 ms per question for frequent words)
([results](../crates/agent-memory-testkit/external-results/p2-c7b/README.md)).

**Both open 1M gates closed (round 45, AM-ADR-129).** Full `recall` p95 is 74-83 ms with the
store's pages in the OS cache: round 44's 83-135 ms were measured right after the cold-index step
had dropped them, so each rerank read its 1,600 vectors from disk. The bench now reads the store's
files once before the warm runs. The cold code index loads from a **code snapshot** in 0.18-0.27
s (0.97-1.34 s from the table): `memory_codes` was written in rid order among the other tables'
pages, so a full scan of it reads scattered pages of a 2.8 GB file; the snapshot is the same rows in
one contiguous file (below). The resident index keeps no hash map from rid to slot: rids arrive
sorted, so a lookup is a binary search ([results](../crates/agent-memory-testkit/external-results/p2-c7c/README.md)).

**The lexical queue (round 42, AM-ADR-126).** A new memory is not indexed by its own commit: it
waits in `memory_lex_pending`, and each pipeline round indexes up to 256 queued memories in one
statement (one FTS5 segment). The lexical generator scores up to 1,000 queued memories that pass
the read's filter in the core, with FTS5's formula and the statistics the index will have, and
counts them in each term's document count, so a memory is found by its words at once and scores as
it will once indexed. It took the 100-agent write capacity from about 2,900 to about 3,500 acks/s
on the shared VM ([results](../crates/agent-memory-testkit/external-results/p2-c7a/README.md)).

Spike S-3 found both misses on synthetic data; spike S-6 measured the fixes on real data (round 10),
and spike S-8 measured libSQL's vector index against them; the follow-up run measured the vectors at
1M and re-timed lexical search (round 11), and a LongMemEval baseline found two small-store rules.
The heading keeps its round-5 name.

**Frequent lexical terms.** FTS5 computes BM25 for every match of a term before `LIMIT` applies. At
1M memories a top-50 query for a frequent term (in about 100k memories) took 122 ms p95 in two round
trips against the 25 ms budget (S-3). Spike S-6 ([results](../spikes/search-scale/RESULTS.md)) then
tested the first fix, a window over frequent terms, on real data (1M memory-length sentences from
Simple English Wikipedia, and BEIR NQ with relevance judgements): it **failed**. Frequent-only
queries took 30.5 / 54.0 ms p50 / p95 at 1M, because FTS5's `bm25()` counts every match of each
phrase for its IDF; and leaving frequent terms out of ranking cost 8.64 points of NDCG@10 on NQ,
because a term in 2 % of rows still carries ranking signal. **Decision: frequent terms are left out
of candidate generation but kept for scoring.**

1. **Term statistics, per term.** The document count of each query term comes from the FTS5
   vocabulary table (`fts5vocab`, `row` mode) with `WHERE term = ?` (0.14 ms per term at 1M), cached
   per store and refreshed lazily, with the store's average row length (`sum(cnt)` / rows) for BM25.
   The whole frequent set is never scanned at once (10 s at 1M).
2. A term is **frequent** when its document count exceeds **max(`search.frequent_term_docs` × the
   store's indexed rows, `search.frequent_term_floor`)**: 2 % and **500 rows** by default. The floor
   keeps the rule out of small stores, where 2 % is a handful of rows and would call most content
   words frequent (round 11, from the LongMemEval baseline below). Below about 800 rows no term
   reaches it (even "the" is in about 62 % of rows), so every query is plain BM25 over all terms;
   from 25,000 rows the 2 % rule applies unchanged, as S-6 measured it at 100k and 1M. Why 500: S-6's
   FTS5 cost is about 1-1.9 µs per matched row (unwindowed, 95 / 137 ms p50 / p95 for about 72k
   matches at 100k; one term with about 2,800 matches 2.6 / 4.2 ms), so a floor of 500 bounds each
   term kept in the `MATCH` of a 10k store to 500 rows, and a question's 3-5 such terms to about
   2,500 rows, about the 3 ms budget at 10k; a floor of 2,000 would keep terms in up to 20 % of a
   10k store, up to about 8,000 rows and 10 ms. The P1a bench at 10k checks it.
3. **Absent terms are dropped first.** A query term whose document count is 0 is removed before the
   `MATCH` is built: counted as "non-frequent", it would make the `MATCH` require it and return
   nothing (the LongMemEval baseline lost 5 questions at turn level and 160 at session level this
   way). A query whose terms are all absent runs no `MATCH` and gets an empty lexical list. `recall`
   lists the dropped terms in `unmatched_terms` and its text says that no memory contains them, so
   an agent sees that its memory has no word for what it asked rather than reading loosely related
   memories as an answer ([interfaces §8.2](agent-memory-interfaces.md#82-recall)).
4. **Mixed queries** (at least one non-frequent term): candidates come from a `MATCH` over the
   non-frequent terms only, the top `4 × limit` by FTS5's BM25 (200 for 50 results). The core then
   adds each frequent term's BM25 contribution to every candidate with FTS5's own formula (k1 = 1.2,
   b = 0.75, column weights 1.0 for `text` and 0.6 for `search_extra`, the cached document counts and
   average length), from the candidate's text, which the join fetches anyway; then the usual filter
   and order. Among the candidates the ranking equals the unwindowed one (BM25 is a sum over terms);
   only a relevant row that holds no rare term, or ranks below the candidates on the rare terms
   alone, is lost.
5. **Frequent-only queries**: `... MATCH ? ORDER BY rowid DESC LIMIT search.frequent_term_window`
   (default 2,000), **without `rank` or `bm25()`** (which would count every match), scored in the core
   as in step 4, then filtered; `meta.warnings: ["lexical_window"]` reports the cut. Older matches
   remain reachable through rarer terms, the graph and vectors. Reading and scoring the window is a
   fixed cost of about 2,000 rows at any store size (E1: 5.5-10 ms p95 at 10k on SQLite, about
   1.5 µs per matched row in FTS5 plus the core's scoring; S-6: 5.9 ms at 100k, 6.3 ms at 1M), so its
   budget is ≤ 10 ms at 10k and 100k (round 15) rather than the 3 and 8 ms of the other classes. The
   window is not scaled down for small stores: with the 500-row floor a frequent term is in more than
   5 % of a 10k store, a 2,000-row window covers most of its matches, and a smaller one would trade
   answers for milliseconds on a rare query class.
6. **The core's tokenizer** equals FTS5's `porter unicode61 remove_diacritics 2`: a port of SQLite's
   `unicode61` and `fts5_porter` (public domain, about 600 lines of C), checked by a parity test
   against FTS5's own tokenization on a corpus, like the embedding tokenizer's parity test
   ([implementation plan §3](agent-memory-implementation-plan.md#3-engineering-rules-adopted-from-the-host-repository)).

Measured (S-6): **-0.35 points** of NDCG@10 against the unwindowed shape on NQ (-0.19 with 400
candidates); p95 ≤ 6.7 ms for every query class at 100k (budget 8 ms); at 1M, frequent-only queries
6.3 ms p95 (4.4 ms p50, re-timed with 300 questions on a quiet machine). S-8, on its synthetic store, measured the newest-2,000 window *with* `bm25()` at 3.9-4.4
ms p50 at 1M for a single frequent term in 10 % of rows; S-6's frequent-only queries carry
several terms, each matching up to 62 % of rows, which is where `bm25()`'s count costs 26 / 47 ms:
consistent with dropping `bm25()` from the window. NQ passages are about 5× longer than memories
(median 421 against 83 bytes), which puts 454 terms over the 2 % threshold instead of 66-68 on
memory-length text, so the NDCG losses measured on NQ overstate what memories would see.
**Through the engine (P1a A12, round 19)**, on the pinned NQ subset: **-0.38 points** with the
engine's lexical candidate limit of 50 (passes the 1-point gate of A1a-3), but **-1.60 points**
when only 10 candidates are asked for: the frequent terms are scored on the candidates the rarer
terms bring, and too few candidates leave relevant passages out. **The lexical candidate limit
must not drop below 50** (AM-ADR-82): recall asks the lexical generator for 50 whatever its own
`limit`, and a smaller answer is cut from the fused list, never asked of the index.

**What remains: questions with non-frequent terms at 1M.** Real questions carry 3-5 non-frequent
terms that each match up to 2 % of rows, and FTS5 has no top-k pruning, so it scores every match (a
median of 21k rows). Re-timed on a quiet machine with 300 questions per class: **32.4 / 65.7 ms**
p50 / p95 for mixed questions and 33.3 / 68.8 ms for questions with no frequent term; the cheap
`MATCH` alone is 58-65 ms of the p95, so the time is FTS5's BM25 over the rare terms' matches, not
the completion. (The first run's 55.2 ms came from 60 questions, too few for a stable p95.)
Lowering the threshold to 0.5 % meets 25 ms but costs about 7 points of NDCG@10. **Decision
(owner, rounds 10 and 11): H16 at 1M ≤ 70 ms p95 for queries with non-frequent terms** (mixed and
rare-only; "mixed H16" for short), `recall` lexical + graph at 1M ≤ 80 ms and full `recall` at 1M
≤ 100 ms ([architecture §8](agent-memory-architecture.md#8-performance-budgets)); the 8 ms budget at
100k and the 25 ms budget at 1M for frequent-only queries stand (both are met). The 70 ms leaves
little headroom (rare-only 68.8 ms), which is why the pruning engine has a measured trigger.
**Later option**: a lexical engine with dynamic pruning (block-max WAND: a dedicated index such as
tantivy, or a BM25 index kept by the core) behind the lexical port, which bounds the work by the top
k instead of the posting lists. Entry criteria: stores of 1M memories become common in deployments,
or mixed H16 exceeds 70 ms p95 at 1M on the reference runner (S-6 measured 65.7 ms on a 4-vCPU VM)
([implementation plan §4](agent-memory-implementation-plan.md#4-phases)). The owner can fund it
sooner instead. S-3 found Turso's tantivy-based FTS experimental, so the option means a dedicated
index, not that engine.

**Small stores: the LongMemEval baseline.** A retrieval-only run of this search layer on
LongMemEval-S (one store per question, 197-305 rows; [evaluation §6](agent-memory-evaluation.md#6-external-datasets))
found the two rules above missing: with 2 % and no floor, "frequent" meant "in more than 4-6 rows",
the lexical list shrank to a median of 8 items, and the hybrid lost 7.9 points of `recall_all@5`
and 3.2 of `recall_all@10` against plain BM25; terms absent from the store emptied the list. With
the floor, stores of that size run plain BM25, which is that run's "rule off" row.

**Vector search over resident binary codes.** At 1M memories sqlite-vec's exact `vec0` top-50 took
714 ms p95 against 40 ms (S-3), and keeping 1-bit codes in the core met the latency budget; sqlite-vec
and its `vec0` tables are dropped. On real embeddings (S-6, the default model) the codes as first
designed, the sign of each dimension with k' = 8k = 400, **failed the recall gate**: recall@50 0.876
at 100k and **0.848 at 1M** (0.825 for question-shaped queries), against ≥ 0.95. The cause is in the model:
granite's embeddings are lopsided (the mean vector's norm is 0.83, and 91 of the 384 sign bits are
set in more than 70 % or fewer than 30 % of memories), so the plain sign code wastes capacity.
**Decision: centred codes, 32 candidates per result, the popcount instruction picked at run time,
and the codes in a table of their own.**

- **Centred codes**: a memory's code is the sign of each dimension of `v − μ`, where `μ` is the
  embedding space's **code centre**, a fixed mean vector (384 f32, 1.5 KB). Every bit is then balanced
  (47-55 % set), at the same 48 bytes and the same scan. The centre is a property of the model, not of
  a store: the mean of NQ passages and the mean of Wikipedia sentences have a cosine of 0.997 and give
  the same recall, so it is computed once per model revision from a pinned reference corpus and
  **ships in the model manifest** with its blake3
  ([server and CLI §9.3](agent-memory-server-and-cli.md#93-download-on-demand-pinned-by-hash)). It is
  copied into `embedding_spaces.code_center` when a space is created and never changes within a
  space: a new model revision brings a new space with its own centre (§9.4 of server and CLI); a new
  centre for the same model is a new space too, built by the `reembed` job, which then copies the
  f32 vectors and recomputes the codes (2.1 s per 1M memories, no model needed) and switches atomically
  like re-embedding. The query's code is the sign of `q − μ` of the same space.
  **As built** (`v2.2.0-alpha.6`, and round 87): a program with a new centre goes on with the space that a bank has, of the
  same model, and begins one with its own centre only in a new bank. Where an older program began a second
  space in such a bank, a background round copies the vectors into the space with the older centre, which
  every version finds, recomputes their codes, switches and deletes the other one (AM-ADR-178).
- **Candidates**: `search.code_candidates` = **32** (k' = 32k = 1,600 for k = 50). Recall@50
  against exact, **measured on 1M real embeddings** (S-6 follow-up run): **0.977** for held-out
  sentences and **0.969** for question-shaped queries (NQ questions), with the worst 5 % of queries
  at 0.86-0.88; 0.989 / 0.985 at 100k (reproduced through the engine on the pinned 100k bench
  corpus in P1a A12, round 19: 0.989 sentences, 0.985 questions; A1a-8 met). Latency at 1M on the real vectors **18.6 / 22.7 ms** p50 / p95
  (a 9 ms scan, 3 ms selection, 7 ms rerank); 4.4 / 5.4 ms at 100k (budgets 40 and 15). **Centring
  is required, not optional**: plain sign codes with the same 1,600 candidates reach 0.958 for
  sentences but **0.946** for questions at 1M, below the gate. Fallback for larger stores or other
  models: k' = 64k (3,200): 0.991 / 0.988 at 1M, 22.4 / 28.1 ms, with no other change. The PK rerank
  costs about 3.6 ms per 1,000 candidates at 1M. The first run's 1M estimates were within ±0.02 of
  these measurements.
- **Popcount**: the scan uses the hardware popcount instruction, picked at run time
  (`is_x86_feature_detected!("popcnt")` selects a scan compiled with the `popcnt` target feature,
  else a scalar fallback; Apple Silicon has `cnt` in its baseline). Calling that scan is the core's
  one documented `unsafe` (owner decision, round 14; [implementation plan §3](agent-memory-implementation-plan.md#3-engineering-rules-adopted-from-the-host-repository)). S-3's
  28 ms scan at 1M was a software popcount; with the instruction it takes 8.5 ms.
- **Structure**: per open store and active embedding space, an array of 48-byte codes (384 bits) with
  the `memory_vectors.rid` (8 B) and a tier and status byte per entry: about 57 B per memory with a
  vector, so **about 57 MB for a 1M-memory agent** (48 MB of it codes, plus 1.5 KB for the centre)
  and about 0.6 MB for a 10k-memory agent. Cold entries stay in the index, flagged. Recall searches
  them, too (H32, AM-ADR-173).
- **Built on open, lazily, from its own table**: on the store's first vector query the index is
  read as one sequential range of `memory_codes` (the active space's codes and flags, about 60 B per
  memory: about 60 MB at 1M). The codes used to share rows with the 1.5 KB f32 vectors, so a build
  read the whole 2 GB `memory_vectors` table at 1M: 0.92 s with a warm page cache but **4.6-12.7 s
  cold** (S-6 follow-up run), which is why they have a table of their own. Budget, cold page cache:
  ≤ 20 ms at 10k, ≤ 100 ms at 100k, ≤ 1 s at 1M (§10.1; S-6's cold read rate on its virtual disk puts
  60 MB at 0.1-0.4 s). While it builds, that store's vector generator is skipped
  (`meta.degraded: ["vector_index_loading"]`); lexical and graph retrieval work at once, so the first
  request to a closed store keeps its open-cost budget.
- **Code snapshots (round 45, AM-ADR-129)**: when a store closes or checkpoints, each space of at
  least 50,000 codes whose file is missing, foreign or out of date (a code it holds was deleted, or
  the logged changes and newer codes pass 2 % of its rows, at least 1,000) is copied to `codes-<space>.snap` beside the store file (header with the space
  and a `memory_codes_log` sequence number `S`, then `rid`, flags and code per row in rid order, then
  a BLAKE3 hash), and `store_meta` records `S` and the file's hash in the transaction that prunes the log up to
  `S`. A load uses the file only when its `S` and hash are the ones in the reader's own snapshot and
  its content matches the hash; it then rereads the rows logged after `S` (flag changes, deletions) and the rows above the
  file's top rid (new codes), and merges them in rid order. More changes than a quarter of the
  rows (at least 50,000), a logged top row (its rid may have been reused below the top), a missing
  or damaged file all fall back to the table. The table stays the authority; the file goes with the
  content (`secure_cleanup`, purge) and is skipped by backup and export.
- **Maintained by the writer lane** after each commit that adds or removes vectors or changes a tier
  or status (append, tombstone flag, tier flag); `memory_codes` rows (code and flags) are written in
  the same transaction as the change they mirror; the resident index is compacted when tombstones
  pass 10 %. A reader may
  see entries newer than its snapshot: the primary-key rerank runs in the reader's snapshot and drops
  them.
- **Memory budget and the LRU**: the index counts against the store manager's cache budget
  (`stores.cache_budget_mib`, 512 MiB by default, §11) and, through it, against the server's RSS
  budget as cache. It is the first cache dropped for a least-recently-used store under pressure and
  is rebuilt on that store's next vector query; closing or evicting a store frees it. A server that
  keeps many 1M-memory agents open raises the cache budget or lowers `stores.max_open`.
- **Recall gate on real embeddings**: the S3 suite gates the binary path on embeddings from the
  default model, recall@50 ≥ 0.95 of exact at 100k and at 1M
  ([evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites)), on a pinned 1M
  fixture, for sentence- and question-shaped queries both.
- **Candidate, not adopted: f16 rerank vectors.** Storing `memory_vectors.vec` as f16 would halve the
  largest part of a store's disk (1.5 KB → 0.75 KB per memory; about 0.75 GB less at 1M) and of the
  rerank's reads; S-2 measured f16 compute at a minimum cosine of 0.99999 against f32. Gate before
  adoption: recall@50 at 1M within 0.002 of the f32 rerank on the S-6 fixture, measured in the P2
  bench; the export format keeps f32.

Alternatives measured and not adopted (S-6, S-8; recall@50 at 100k / 1M, held-out sentences):

| Alternative | Result | Why not |
| --- | --- | --- |
| More candidates with plain sign codes | k' = 1,600: 0.977 / 0.958 (0.946 for questions at 1M); k' = 3,200: 0.993 / 0.982 (0.974) | Fails for questions at 1,600; needs twice the rerank at 3,200 for less recall than centred codes at 1,600 |
| Centred Hamming, then an int8 second stage | 0.993 / 0.982 | 441 MB per 1M memories (7.7× the code index) |
| Centred Hamming, then a 2-bit second stage | 0.991 / 0.978, 16 ms p95 at 1M | 153 MB per 1M; worth it only if the rerank's reads hurt under concurrency |
| Full scans with table lookups (1-bit or 2-bit asymmetric distance) | 53 / 122 ms p95 at 1M | Too slow |
| HNSW (`hnsw_rs`, f32, M = 16) | 0.977 at 4 ms p95 (ef 128); 1M not measured | About 4.4 KB per memory (about 4.4 GB per 1M) and a 99 s build per 100k |
| libSQL's DiskANN index (S-8) | `float1bit` 0.773; 0.958 with `search_l = 1000` at 184 ms; `float8` 0.994 | `float8` needs 26.6 KB per row (about 27 GB at 1M) and 8-14 ms per inserted row, which the writer lane's 5 ms slices cannot absorb; the index makes files that stock SQLite cannot check, write or vacuum |

## 11. Server-side caches

All caches are per open store, bounded by a global memory budget (default 512 MiB), evicted LRU,
and invalidated by the store's revision and events, never by time alone.

| Cache | Key → value | Invalidation | Bound |
| --- | --- | --- | --- |
| Entity dictionary (not built in P1b, AM-ADR-89: spotting runs H1/H2 directly) | name keys and alias keys → node rids | `alias_delta(since revision)` applied on each request that sees a newer revision | ~60 B per entity (100k entities ≈ 6 MB); per store ≤ 16 MiB, larger stores fall back to H1/H2 |
| Rules | always-rules; on-match rules by target key | Any rule operation on the store | All rules (small) |
| Hot short-term set | Last 72 h of memory rids with stage, tier, salience, session | Appended on write; trimmed by age | ≤ 5,000 per store |
| Session focus | Recently touched entities per session (decaying weights) | Updated by each recall, about and remember (as built in P1b: by `recall` only, [recall §2.3](agent-memory-recall.md#23-weak-seeds-workspace-and-session-focus)) | ≤ 20 entities per session; at most 4,096 sessions per server; not durable |
| Entity profiles (`about`) | (node, sections, budget) → rendered profile and revision | Events touching the node (mention, edge, stats, core change, source change) | ≤ 64 MiB global, TTL 10 min |
| Context block | (agent, session) → rules, self-model, notes, etag | Rule, core memory or note changes | One per live session |
| Query embeddings | (agent, the query cut's key) → vector, kept per agent store so one agent's queries cannot be timed by another; the key is blake3 of the first `recall.query_embed_max_tokens` token ids (`Embedder::query_cut`, recall §3.5), so queries that differ only after the cap share a vector; a hit skips the 30 to 80 ms embedding (server and CLI §11) | Space switch | ≤ 1,000 entries per agent (1.5 KB each), least recently used evicted one at a time (round 19: clearing the whole cache at 1,000 caused misses) |
| Binary-code vector index | Active space: per memory with a vector, 48 B centred code + `rid` + tier/status flags, plus the space's 1.5 KB code centre (§10.3) | Updated by the writer lane on commit; dropped first under cache pressure, rebuilt from `memory_codes` on the next vector query | ~57 B per memory (≈ 57 MB at 1M); counts against the global budget |

### 11.1 Model cache

The embedding model lives in `<data root>/models/<blake3>/`, downloaded on demand (or installed
from a file) and verified against the hashes pinned in the binary
([server and CLI §9.3](agent-memory-server-and-cli.md#93-download-on-demand-pinned-by-hash)); stores
reference spaces by weights hash, so a server upgrade never removes the weights an active space
needs.

## 12. Agent lifecycle operations

| Operation | SQLite | Postgres |
| --- | --- | --- |
| Create | `agent create` (admin) or `enroll start` with `create` (§12.1): make the directory, create the file, run migrations, create the self node, register in `stores` | `CREATE SCHEMA` + DDL (`schema_per_agent`) or a registry row (`shared`) |
| Back up | `VACUUM INTO <dir>/backups/memory.<ts>.db` per agent while it stays online; `maintain backup --all` iterates | Operator's backups of the database; per agent, the export stream (§14): `pg_dump -n am_a_<hash>` reads the whole catalog (29 s per agent at 1,000 agents, S-PG) and is used only below about 100 agents |
| Export / import | `agent export`: one stream per agent (§14); `agent upload` + `agent import` | Same |
| Delete ("forget an agent") | `agent delete` (archive by default): every credential of the agent revoked first, then drain the lane, close, move the directory to `trash/<location>` (restorable for 30 days; `trash/<location>.<created_at>` when an earlier archive holds that name), registry `archived`; `agent delete --purge`: delete files and backups, registry row removed, index rows removed | Rename the schema to a trash name / `DROP SCHEMA ... CASCADE`; `shared`: batched delete |
| Move between machines or servers | `agent move` (export, upload and import on the target with the same agent id, archive here; identity files get the new `server` block), or `agent detach` (drain the lane, `wal_checkpoint(TRUNCATE)`, close, registry `detached`; credentials stay) → copy the directory → `agent attach <dir>` on the target (an absolute path to the directory or its `memory.db`; verifies `application_id`, `store_meta` and the schema version, moves the directory to its place under `agents/`, registers or reactivates the agent). Attach never re-embeds (round 19): a store whose space the target's model does not use keeps recall degraded to lexical + graph until P1b's `reembed` | Export/import stream (§8.4) |
| Move between backends or layouts | §8.4 | §8.4 |

An archived agent's own credentials are revoked by `agent delete` before anything else, so its
tokens and devices answer `unauthenticated`; an admin call that names it answers `not_found`, as for
an unknown agent (round 19). `agent list` and `agent show` report `state: archived` until the 30
days pass. A detached agent is served nowhere until it is attached: `agent export` answers
`not_found`, `agent import` into it `conflict`. Restoring is
`agent attach` of its directory in `trash/`, whichever of the two names it got (attach reads the
store's own `store_meta`, never the directory name); its revoked credentials stay revoked, so its
machines enroll again. **Built in round 20** (F5, F6): the server's housekeeping thread sweeps
`trash/` hourly (and once at start), removing archives older than 30 days (an archive's age is its
directory's modification time, which `agent delete` sets when it moves the store there), and
`--purge` removes both `trash/<location>` and `trash/<location>.<created_at>`. The registry row of
a swept archive stays `archived`; its files are gone, so `agent attach` of it is a `not_found`.
The same pass removes `uploads/*.part` and `uploads/*.export` and the files of `imports/` (the
import checkpoints) older than 24 hours.

### 12.1 Creation policy

- Agent stores are created only on purpose: by the admin (`agent create`, which hosts call when they
  hire an agent), or by `agent-memory init` through `enroll start` with `create` (approved by an
  admin credential: automatically by the CLI where it holds the owner admin key, otherwise by the
  admin, [access §6.3](agent-memory-access.md#63-enrollment)).
- A request for an unknown agent fails closed (`not_found`), so a typo can never create a store, and
  there is no default agent ([access §4](agent-memory-access.md#4-identity-resolution)).

### 12.2 Concurrency of instances and sub-agents

All instances and sub-agents of one agent write through its single lane (§7.3): their writes are
serialized safely and batched; each carries its session id, so working memory (session notes,
staged items of its trajectory) stays separate while long-term memory is shared by construction.

### 12.3 Cross-agent operations

The server never reads across agent stores on behalf of an agent, and nothing read across stores
is ever written into another agent's store. Fan-out happens only for the admin:

| Purpose | Mechanism |
| --- | --- |
| Admin search across agents | `admin search {agents: [...] or all, query, budget}`: fan-out with concurrency 8 and a per-store time budget; results labelled by agent and returned to the admin only |
| Memories about a person across agents | `identity_index` → stores knowing the identity → `about` in each |
| Forget a person | `identity_index` → `forget --person` (pseudonymisation) in each store ([interfaces §8.6](agent-memory-interfaces.md#86-forget)) |
| Apply, update or retract a rule for many agents | `rule apply` / `rule retract --key` writes to each listed agent's store with the same rule key; `rule_index` finds them for updates ([interfaces §8.9](agent-memory-interfaces.md#89-rules)) |
| A document changed | `source_index` → stores that read it → mark anchored memories stale in each ([ingestion §9](agent-memory-ingestion.md#9-document-projections)) |
| Identity change feed, fleet statistics (v2 UI) | `identity_log` of each store; aggregates from each store's `entity_stats` and pipeline depth |

## 13. Migrations and versioning

- One logical schema version for agent stores and one for the registry. Each version has, per
  durable backend, `migrations/<backend>/<store|registry>/NNNN_<name>.sql` and optionally a Rust
  step for data rewrites.
- On open: newer than the binary supports → `version_unsupported` (never written to); older →
  the pending steps, each in its own transaction, as below.
- **What a migration costs** (spike S-7, 200 cold SQLite stores of 10k memories): 1.6 s p50 per store
  (2.3 s p95): `ALTER TABLE memories ADD COLUMN` 1.05 s, the whole-store `quick_check` 0.50 s,
  `foreign_key_check` 0.03 s; a `VACUUM INTO` backup another 0.36 s and 11.3 MB. 2,000 stores take
  about 53 minutes in sequence (+12 minutes and 23 GB of backups). The "trivial" column is the
  expensive part: on a `STRICT` table, or one with CHECK constraints, SQLite checks every existing
  row for each `ADD COLUMN`, and `memories` is both, so the step is O(rows): about 1 s cold at 10k
  memories, about 10 s warm and much more cold at 1M.
- **Migration style** (to keep steps cheap):
  - **No `ADD COLUMN` on a large table** (one that can exceed 10,000 rows in a store: `memories`,
    `memory_details`, `mentions`, `mention_spans`, `links`, `memory_vectors`, `memory_codes`, `signals`,
    `episode_messages`, `exposures`, `memory_events`, `ops_log`). New data for such a table goes into a **new table** keyed by the row's
    `rid` (a sparse one-to-one extension holding only the rows that have a value) or into a table
    for the new concept. A new table is empty, so its own `STRICT` types and CHECK constraints cost
    nothing to add, and the core enforces the same rules on write. `ADD COLUMN` stays allowed on
    small tables.
  - Reshaping a large table is rare and grouped into a schema major, done by create-copy-swap in the
    background migrator.
  - Why not drop `STRICT` and CHECK from the large tables, which would make `ADD COLUMN`
    metadata-only: it would give up the database's own type and constraint checks on the most
    important tables to save migration time; extension tables keep both, at the cost of a join for
    data that is sparse anyway.
- **Stores stay usable while they migrate.** Each step declares whether the engine can serve a store
  that has not run it yet (additive steps can: the features that need the new table are degraded
  until it exists). A store whose pending steps can all be served before opens at once on its old
  schema, and the background migrator applies them as short transactions in the store's lane at
  background priority. Only a store with a step that cannot be served before answers `unavailable`
  (retryable) while it is migrated on first open.
- **Checks and backups per step**: `quick_check` and `foreign_key_check` of the tables the step
  touched, not of the whole store (the whole-store check is `maintain check`); a `VACUUM INTO` backup
  (SQLite; Postgres requires the operator's backup and `--i-have-a-backup`) only before a step that
  rewrites existing rows, not before a step that only adds tables or indexes.
- **Per agent, lazy**: after an upgrade the registry migrates at server start; each agent store
  migrates when first opened or when the background migrator reaches it (low priority, a rate cap,
  yielding to foreground work), so thousands of agents do not delay start-up. In Postgres an
  `ADD COLUMN` without a default is metadata-only (S-PG: 2.8-4.8 ms per schema, 23 s for 5,000), but
  the same style applies, so both backends share their migrations' shape.
- **Knowledge history (SQLite migration 0010)** — the additive schema creates a per-store knowledge
  clock plus sparse `memory_knowledge`, `episode_knowledge`, `episode_message_knowledge` and
  `evidence_knowledge` tables. It does not rewrite existing memory rows. A deterministic per-store
  cutover revision represents the state already present when the migration runs. Old rows without
  extension rows are interpreted at that cutover. Subsequent memory assertions keep closed versions
  in `assertion_versions`, while the live row holds the open version. Text replacement, source
  deletion and node deletion remove affected historical content so revision history does not retain
  identifying material. History queries are supported only from cutover through the current
  revision. The memory backend implements the same assertion reads with transaction undo.
  This change supplies no migration for populated Postgres stores.
- **Scheduled watchpoints (SQLite migration 0011)** use a sparse `watch_schedules` table keyed by
  watchpoint row ID. A partial index covers pending deadlines. Deleting the watchpoint removes
  its schedule. The migration runs on first open and preserves existing touch watchpoints.
- Forward-only; derived indexes (FTS, `memory_codes`, trigram, `entity_stats`) are rebuilt by
  `maintain reindex`. Splitting the codes out of `memory_vectors` (round 11) is the pattern for such
  changes after release: a new table, filled by a background step from the existing rows, with the
  feature that reads it degraded until the step finishes (the store's vector generator skips, as
  while its index loads); every migration ships a fixture store of the previous version and a test that migrates
  it, serves it before migration where the step allows, and runs the conformance subset.

## 14. Export and import

Format `agent-memory-export/1`: UTF-8 JSON lines, streamed, one agent per stream; `type` names the
record and comes first. The records below are those P1a builds (A11, round 19); a stream is
uncompressed (this build has no compression dependency; the earlier "optionally gzip" is not
offered, and `model install --from` likewise reads a directory or an uncompressed tar).

```json
{"type":"header","format":"agent-memory-export","version":1,"exported_at":"2026-12-02T10:00:00.000Z","source":{"engine":"agent-memory/0.4.1","backend":"sqlite","schema_version":2,"store_id":"0193…"},"agent":{"agent_id":"agt_01je8q3v7w5x2y9z0a1b2c3d4e","display_name":"coder"},"includes":{"episodes":true,"vectors":false,"events":false}}
{"type":"session","id":"sess-41","parent":null,"label":null,"model":"claude-opus-5.5","started_at":"…"}
{"type":"node","id":"0193…","name":"Ana_Ruiz","kind":"person","is_self":false,"disambig":"","aliases":["Ana","aruiz"],"identities":[{"namespace":"acme","external_id":"member/0193…"}],"summary":null,"trust":"person","created_at":"…","updated_at":"…"}
{"type":"memory","id":"0193…","authority":"fact","kind":"experience","origin":"capture","trust":"system","status":"active","stage":"consolidated","tier":"hot","sensitivity":"normal","retired_reason":null,"polarity":null,"rule_scope":null,"rule_key":null,"text":"CI failed on PR 41: 3 billing tests.","search_extra":"","triple":null,"claim":null,"confidence":1.0,"stack":null,"epoch":0,"session":"sess-41","trajectory":null,"valid_from":"2026-11-30T10:02:00.000Z","valid_to":null,"recorded_at":"…","retired_at":null,"appraisal":{"salience":0.62,"valence":-0.7,"surprise":0.1,"emotion":"anger","emotion2":null},"tags":["ci"],"created_by":"adm_01je8s0z1y2x","stale":false,"detail":null,"mentions":[{"node":"0193…","role":"subject","at":"…"}],"spans":[{"target":"gist","node":"0193…","start":0,"len":2}],"link_hints":null}
{"type":"supersede","memory":"0193…","supersedes":"0193…"}
{"type":"link","from":"0193…","link":"DERIVED_FROM","to":"0193…","weight":1.0,"created_at":"…"}
{"type":"signal","memory":"0193…","channel":"outcome","value":0.7,"valence":-0.7,"tags":["failure"],"source_kind":"ci","source_trust":"system","at":"…"}
{"type":"activation","memory":"0193…","events":[{"at":"…","w":1.0}],"old_n":0.0,"old_first":null,"decay":0.35,"tier_check_at":"…"}
{"type":"feedback_mark","memory":"0193…","verdict":"irrelevant","scope":"query","terms":["9f2c…","b041…"],"at":"…"}
{"type":"episode","id":"0193…","session":"sess-41","trajectory":null,"created_by":"adm_01je8s0z1y2x","min_trust":"person","bytes":2048,"occurred_at":"…","recorded_at":"…","state":"done","extracted_at":"…","messages":[{"seq":0,"role":"user","source":"person","name":"Ana","text":"…","memories":["0193…"],"author":"0193…"}]}
{"type":"evidence","memory":"0193…","episode":"0193…","seqs":[0,2]}
{"type":"note","session":null,"section":"objective","committed":"…","updated_at":"…","updated_by":"dev_01je8r2s"}
{"type":"note_delta","session":"sess-41","scope":"agent","section":"todo","op":"append","text":"…","if_etag":null,"created_at":"…"}
{"type":"watchpoint","id":"0193…","on_entity":"0193…","on_file_glob":null,"on_tool":null,"text":"…","one_shot":true,"trust":"agent","created_at":"…","created_by":"dev_01je8r2s","done_at":null}
{"type":"core","id":"0193…","memory":"0193…","facet":"relationship","counterpart":"0193…","status":"active","strength":0.8,"evidence_count":3,"supersedes":null,"last_change":6,"proposed_at":"…","activated_at":"…","probation_until":null,"ended_at":null}
{"type":"identity_log","seq":6,"at":"…","change":"edit","core":"0193…","facet":"relationship","actor":"adm_01je8s0z1y2x","reason":"…","text_before":null,"text_after":"0193…","etag_before":"…","etag_after":"…"}
{"type":"identity_lineage","change":6,"memory":"0193…","role":"edit","weight":1.0,"raw":1.0,"trust":"admin","trigger":true}
{"type":"entity_stats","node":"0193…","mentions":4,"interactions":2,"first_at":"…","last_at":"…","valence_sum":-0.5,"valence_n":2,"salience_max":0.7,"emotions":[0,1,0,0,0,2,0],"feedback_pos":1,"feedback_neg":0}
{"type":"forget_log","seq":1,"at":"…","placeholder":"0193…","label":"Person A (forgotten)","requested_by":"adm_01je8s0z1y2x","attribution":null,"reason":"…","counts":"{\"memories\":3}","state":"completed","start_revision":812,"checkpoint":null}
{"type":"meta","key":"privacy_epoch","value":"1"}
{"type":"space","name":"granite-embedding-97m-multilingual-r2@c359dc278c86/384/c1a2b3c4","model":"granite-embedding-97m-multilingual-r2","weights_hash":"c359dc278c8629c6…","dims":384,"pooling":"cls","query_prefix":"","doc_prefix":"","max_tokens":512,"code_center":[0.0123,-0.0456],"center_hash":"…","state":"active","created_at":"…"}
{"type":"vector","memory":"0193…","space":"granite-embedding-97m-multilingual-r2@c359dc278c86/384/c1a2b3c4","vec":[0.0123,-0.0456]}
{"type":"event","seq":812,"at":"…","kind":28,"subject":"c:0193…","session":null,"data":[["change","6"]]}
{"type":"tombstone","id":"0193…","kind":"memory","deleted_at":"…","reason":"forget"}
{"type":"footer","counts":{"node":118,"memory":2311,"supersede":40,"link":512,"episode":40},"blake3":"<hex of all preceding bytes>"}
```

- **Record types** (round 19, as built): `header`, `session`, `node`, `memory` (with its mentions,
  spans, detail, link hints, written triple and claim nodes inline), `supersede` (a memory's
  `supersedes` pointer), `link` (the memory link type in `link`, so `type` stays the record type),
  `signal`, `episode` (with its messages and their authors), `evidence` (after its episode), `note`
  (committed text), `watchpoint`, `scheduled_watchpoint`, `space` and `vector` (only with `vectors`), `tombstone`, `footer`
  (counts by record type and the blake3 of every byte before it). **Round 22 adds** the records of
  what P1b writes: `activation` (a memory's use events, folded count, `decay` and `tier_check_at`;
  none for a memory no use reached), `note_delta` (staged, uncommitted note text, named by the
  staging session), `core` (a core memory, by id, with its memory, counterpart node and the core
  memory it supersedes), `identity_log` (the change feed, with its `seq` and the ids of the
  texts' memories), `identity_lineage` (one memory behind a change, after its `identity_log` row),
  `entity_stats`, `forget_log` (the placeholder node by id; `counts` and `checkpoint` as stored,
  never an erased name), `meta` (the `store_meta` keys `forgotten_seq` and `privacy_epoch`) and
  `event` (the outbox, only with `events`; `seq` kept). A record that names a node or memory names
  it by id and is remapped on import like the others.
- A `scheduled_watchpoint` carries a required `schedule` with UTC `due_at`, positive `revision`,
  optional `acknowledged_at` and `cancelled`. Ordinary `watchpoint` records retain their original
  shape. A reader unaware of the new record type rejects it instead of restoring the commitment
  as a touch trigger. Credential bindings are local to the destination and are excluded from export.
- **Order**: header, sessions, nodes, memories, then a links section (each memory's `supersede` and
  `link` records: after every memory, so every target exists when it is imported), signals,
  activations, episodes with their evidence (only with `episodes`), notes, note deltas,
  watchpoints, core memories, the identity log (each row followed by its lineage), `entity_stats`,
  the forget log, `meta`, spaces and vectors (only with `vectors`), events (only with `events`),
  tombstones, footer: a section comes after every section it names. Within a section records go **in row-id order** (tombstones by
  id), which a round trip preserves, so two backends export the same bytes for the same content.
  The server reads a page of about 2,000 records per read snapshot, so a large store never holds one
  long read transaction, and streams `ExportChunk` events of 256 KiB.
- **Not exported in this build (round 22)**, because the port's model does not carry them: sources
  and their chunks (nothing writes them yet; P2), `epochs` (P2's epoch bump), the uncertainty
  columns, episode message spans (`mention_spans` of target 3: no port method names a message row),
  `exposures` (read side effects: a 30-day log, rebuilt by use), the detail archive state
  (`archive_at`, `archived`) and `pipeline_jobs`, `ops_log` and registry rows (their stores' own).
  `events` are written when the request asks (`AgentExportInput.events`, round 23; `agent move`
  always does) and `includes.events` is then true; without the flag the stream has none. A store
  that holds only the exported records is copied identically;
  A1a-5's "identical" holds for them.
- **Upload.** `agent upload` sends a stream in chunks of at most 1 MiB at an offset (a repeated
  chunk is harmless; a gap answers `conflict` with how much arrived); the first chunk gets an upload
  id `up_<32 hex>`. The server keeps `<data root>/uploads/<id>.part` and renames it `<id>.export`
  with the last chunk; at most 8 GiB.
- **Import** reads the whole stream first and checks the header, every line and the footer's hash
  and counts before committing anything; then applies it in batches of 1,000 records through the
  agent's lane at pipeline priority, with a checkpoint in `<data root>/imports/` written before and
  after each batch, so a process killed anywhere resumes (a batch that may have committed is applied
  again: every record is idempotent by id). Policy `skip | overwrite | fail` (default `skip`, by id;
  `fail` commits nothing when the target holds any record of the stream); tombstones win; redaction
  re-runs on every text; derived indexes (FTS, trigram, codes) are rebuilt at the end
  (`entity_stats` comes with the stream; a node's stats the target already holds stay as they are).
  The identity log and the events keep their sequence numbers: they restore a whole history into an
  empty store, and a record that is not the next number of the target answers `conflict`. Import targets the agent named in the header, or a new agent id given by an admin
  (`as_agent`: restoring or cloning an agent); it never merges one agent's memories into another's.
  An import into an agent that does not exist creates its store without a self node: the stream's
  self node becomes it, and a stream without one gets one at the end. When the target already has a
  self node, the stream's self node is mapped to it, and records naming it follow. An archived target
  answers `not_found`, a detached one `conflict`.
- **Vectors on import** come in only for a space the target uses: the space of the server's
  embedder, or one the store already has, or, on a server without an embedder, the stream's own
  space, which is adopted. Every other space and its vectors are left out, and at the end a
  `reembed` job is queued for each memory past `encoded` without a vector in the store's active
  space (P1b runs them; until then those memories are found by lexical and graph search only).
  `agent attach` never re-embeds (§12).
- **Pipeline on import.** An imported memory keeps the stage, status, appraisal, links, mentions and
  activation it was exported with: it is not re-appraised or re-linked, and a memory exported before
  `consolidated` gets its remaining stage jobs queued. A memory record without `stage` (a stream
  written by a tool, such as the bench's loaders for external datasets) enters at `received` and runs
  the whole pipeline, as an intake write would. Import is an admin bulk path: it applies in batches
  of 1,000 through the agent's lane at background priority, without the per-agent and per-session
  rate limits of intake; back-pressure pauses it rather than refusing it.
- Incremental export (`--since <revision>`) re-exports memories, nodes and sources touched by
  `ops_log` entries after the revision, and tombstones; used by layout migration (§8.4). **Not built
  in P1a**: `agent export --since` answers `unsupported` (field `since`); it comes with the Postgres
  layouts (P4).
- Stale uploads (`.part` files never completed) and the checkpoints of abandoned imports are not
  swept yet (a follow-up, round 19).

## 15. Conformance and plan suites

`agent-memory-testkit::conformance::run(backend_factory)` runs against every backend (Postgres in
both layouts in a separate CI job, and a Turso backend once it meets the entry criteria of §7.0):

| Area | Assertions |
| --- | --- |
| Agent isolation | No method returns rows of another agent store; the registry holds no memory content and no secret (keys public, tokens and codes hashed); RLS refuses a mismatched `am.agent` (Postgres `shared`) |
| Time | Current, as-of and audit filters; time-bounded expiry without writes; supersede vs retract |
| Status and stage | Every status transition; staged visible only to its trajectory; stage monotonic |
| Graph | `edges` direction, predicate filter, per-node limit, as-of; `mentions_of` ordering by time and salience; `links` both directions |
| Entities | Exact, alias, identity, fuzzy (trigram Jaccard ≥ 0.82), ambiguity returns all candidates; merged nodes canonicalized |
| Sources | Chunk diff marks the right memories stale; `source` filter returns exactly the projected memories; no document text stored |
| Lexical and vector | Superseded findable as-of, not current; retired never; KNN current, of all tiers with `deep`, and else non-cold only; the frequent-term shape scores the frequent terms on its candidates exactly as FTS5's BM25 would (the core tokenizer's parity test against FTS5), and frequent-only queries return the newest matches and report `lexical_window`; below the frequent-term floor the ranking equals plain BM25; terms absent from the store never empty the list and are reported in `unmatched_terms`; the resident code index equals `memory_codes`, whose codes equal those recomputed from `memory_vectors` (centred on the space's `code_center`) and whose flags equal the memories' tier and status, after crashes and reopen, and the binary path keeps recall@50 ≥ 0.95 of exact on real embeddings (§10.3) |
| Queue | Claim exclusion, expiry reclaim with a new token, stale finish refused, coalesced duplicates, dead jobs |
| Writer lanes | 16 concurrent writers (instances and sub-agents) on one agent: every acknowledged write present once, per-op savepoint isolation, order preserved per client |
| Store manager | LRU eviction never closes a store with queued writes; idle close checkpoints; reopen after eviction sees all writes; file-descriptor budget respected with 2,000 agents |
| Plan tests | H1-H32 use the named index (SQLite `EXPLAIN QUERY PLAN`; Postgres `EXPLAIN` in both layouts on a populated fixture), with the literal predicates of rule 7; no full scan of `memories`, `mentions` or `nodes` |
| Graph walks | A node with 500 structural out-edges and a forbidden target reached only through edge 400: `check` finds it; a walk that hits its visit cap answers `unknown` with `check_truncated`, never `clear` |
| Deletion | Purging a memory, a source and a whole agent succeeds under the declared foreign-key actions; no dangling reference; identity lineage keeps the ids of purged memories |
| Pseudonymisation | `repoint_node`, `rewrite_texts`, `erase_node` and `secure_cleanup` on a fixture person: no memory, link, signal or core memory lost; spans recomputed; vectors of rewritten texts deleted; a byte scan of every store file finds no erased name or alias ([ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation), FP-1) |
| Notes | Two sessions stage deltas on one agent-wide section concurrently; each `note commit` applies only its own deltas; a stale `if_etag` on `set` answers `conflict` |
| Job coalescing | An update arriving while a job for the same target is leased is not lost (a new ready job runs after it); stage processors refuse to apply a result computed on an older `row_version` |
| Side effects | Under lane back-pressure, read side effects are dropped and counted; reads never wait for them |
| Export/import | Round trip memory → SQLite → Postgres (both layouts) → memory yields identical dumps; layout migration under concurrent writes loses nothing |
| Crash (SQLite) | Kill the process 50 times during a multi-agent write loop; every store opens, passes `integrity_check`, holds every acknowledged write and no partial request (S-3 ran this for both engines: 50 kills, 0 failures) |
| Power loss (SQLite) | The LazyFS suite of [evaluation §5](agent-memory-evaluation.md#5-performance-benchmarks): ≥ 50 faults with zero lost acknowledged operations, partial batches or FTS inconsistencies, with the design that runs (§7.3), including WAL creation, reopen after eviction, `wal_checkpoint(TRUNCATE)` followed by writes and `journal_size_limit` truncation; the `NORMAL`-without-sync and spool-without-fsync negative controls must lose data. S-7 passed it (0 of 36,944 operations and 0 of 16,270 spool records lost); lost metadata is covered by the block-level test |
