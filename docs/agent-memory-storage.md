# agent-memory: storage port and backends

Status: revised design (review of 2026-12-02). Owner question answered here: *where do memory banks
live, and how are backends swapped?* Concepts: [architecture §2](agent-memory-architecture.md#2-concepts).

## 1. Decision

Storage is a port (`Backend`) owned by `agent-memory-core`. Backends implement storage primitives
and candidate generators; **ranking, fusion, graph walks, trust policy and rendering live in the
core**, so every backend gives the same answers up to documented capability differences.

| Backend | Role | Phase | Why |
| --- | --- | --- | --- |
| **SQLite** (default) | Embedded, one file per store; FTS5 lexical; sqlite-vec exact vectors (feature `vector`) | P1 | Zero setup, local, single binary, proven durability, adequate to ~1M items |
| **Memory** | In-process, non-durable reference implementation | P0 | Fast conformance tests, executable semantics, ephemeral sessions and benchmarks; mirrors the host's own memory-engine-plus-conformance-suite practice (`org-store` testkit) |
| **Postgres + pgvector** (feature `postgres`) | Shared or server deployments, several hosts, concurrent writers, ANN vectors | P4 (pull to P3 if a shared deployment is needed) | The common server database; pgvector gives HNSW; row-level security adds isolation |

Not supported, with reasons: separate graph databases (the graph is small, typed and bounded; two
round trips beat a second service), dedicated vector databases (operational weight; pgvector covers
server scale), LanceDB/DuckDB (no strong transactional story for this write pattern yet). The port
does not preclude them.

## 2. Logical schema

Backend-neutral entities. Names match the SQLite DDL (§5). Enumerations are integers in storage
and words on the wire; the mapping lives only in `agent-memory-core::model`.

| Entity | Key fields | Invariants |
| --- | --- | --- |
| `store_meta` | `schema_version`, `store_id`, `engine_version`, `active_space` | One row per key |
| `banks` | `id`, `kind`, `epoch`, `settings`, `deleted_at` | Ids `[a-z]+(/[A-Za-z0-9._:-]{1,96})?`, ≤ 128 bytes |
| `epochs` | (`bank_id`, `epoch`), `label`, `stack` | Monotonic per bank |
| `nodes` | `id`, `bank_id`, `name`, `name_key`, `kind`, `merged_into` | One unmerged node per (`bank_id`, `name_key`) |
| `node_aliases` | (`bank_id`, `alias_key`) → `node_id` | |
| `node_lsh` | (`bank_id`, `band`, `bucket`, `node_id`) | Derived from `name_key` (P2) |
| `items` | `id`, `ref`, `bank_id`, `authority`, `kind`, `trust`, `status`, `retired_reason`, `polarity`, `rule_scope`, `text`, `search_extra`, triple, `confidence`, `stack`, `epoch`, `trajectory_id`, `supersedes`, `valid_from`, `valid_to`, `time_bounded`, `recorded_at`, `retired_at`, utility counters, provenance, anchor, `tags` | Triple all-or-none; `valid_to > valid_from`; rules only with `principal` trust; `retired_at` set iff status `retired` |
| `items_fts` | rowid = `items.rid` | Derived: all non-retired items |
| `embedding_spaces` | `id`, `name`, `model`, `weights_hash`, `dims`, prefixes, `truncate_dims`, `state` | One `active` space at a time |
| `item_vectors` | (`space_id`, `item_rid`), `vec` | Canonical vectors, f32 little-endian |
| `item_vec_<space>` | rowid = `items.rid`, `bank_id` partition | Derived KNN index: current items of the active space only |
| `episodes` | `id`, `bank_id`, `trajectory_id`, `state`, lease fields, `attempts`, `purged_at` | |
| `episode_messages` | (`episode_rid`, `seq`), `role`, `source`, `name`, `text` | Redacted before insert |
| `episode_fts` | rowid = `episode_messages.rid` | Derived |
| `notes` | (`bank_id`, `section`), `committed`, `staged` | |
| `watchpoints` | `id`, `bank_id`, trigger fields, `text`, `done_at` | At least one trigger |
| `exposures` | (`trajectory_id`, `item_rid`), `first_rank`, `shown_at` | TTL 30 days |
| `ops_log` | `seq`, `op`, `caller`, `bank_id`, affected ids, `idempotency_key`, `response` | Append-only; no item text |
| `tombstones` | `id`, `kind`, `bank_id`, `deleted_at`, `reason` | |

## 3. Storage port

```rust
/// Non-empty, deduplicated, at most 16 banks. Every read takes one: there is no
/// "all banks" read outside export, which takes an explicit admin-built set.
pub struct BankSet(Vec<BankId>);

pub trait Backend: Send + Sync + 'static {
    fn capabilities(&self) -> Capabilities;
    fn schema_version(&self) -> Result<SchemaVersion, StoreError>;
    fn migrate(&self, plan: &MigrationPlan) -> Result<MigrationReport, StoreError>;
    /// A consistent snapshot for the life of the transaction.
    fn read(&self) -> Result<Box<dyn ReadTxn + '_>, StoreError>;
    /// Serialized with every other writer (per process and, through the database, across them).
    fn write(&self, opts: WriteOpts) -> Result<Box<dyn WriteTxn + '_>, StoreError>;
}

pub trait ReadTxn {
    // banks, spaces, revision
    fn bank(&self, id: &BankId) -> Result<Option<Bank>, StoreError>;
    fn banks(&self, page: PageReq) -> Result<Page<Bank>, StoreError>;
    fn spaces(&self) -> Result<Vec<EmbeddingSpace>, StoreError>;
    fn revision(&self) -> Result<Revision, StoreError>;

    // items
    fn items_by_id(&self, banks: &BankSet, ids: &[ItemId]) -> Result<Vec<Item>, StoreError>;
    fn items_by_ref(&self, banks: &BankSet, short: &ShortRef) -> Result<Vec<ItemId>, StoreError>;
    fn query_items(&self, q: &ItemQuery) -> Result<Page<Item>, StoreError>;          // list, as_of
    fn count_items(&self, q: &ItemQuery, by: GroupBy) -> Result<Vec<(String, u64)>, StoreError>;
    fn rules(&self, banks: &BankSet, scope: Option<RuleScope>) -> Result<Vec<Item>, StoreError>;

    // candidate generators: results best first; scores are backend-native and only ranks are used
    fn lexical_items(&self, f: &ItemFilter, q: &LexQuery, limit: u32) -> Result<Vec<Hit>, StoreError>;
    fn lexical_episodes(&self, banks: &BankSet, q: &LexQuery, limit: u32)
        -> Result<Vec<EpisodeHit>, StoreError>;
    /// `Err(StoreError::Unsupported)` without a vector capability.
    fn vector_items(&self, f: &ItemFilter, space: SpaceId, v: &[f32], k: u32)
        -> Result<Vec<Hit>, StoreError>;
    /// One graph step: edges whose subject (or object) is in `nodes`, filtered by `f`.
    fn edges_from(&self, f: &ItemFilter, nodes: &[NodeId], preds: Option<&[Predicate]>,
                  dir: Direction, per_node_limit: u32) -> Result<Vec<Edge>, StoreError>;

    // entities
    fn nodes_by_key(&self, banks: &BankSet, keys: &[NameKey]) -> Result<Vec<Node>, StoreError>;
    fn nodes_by_lsh(&self, banks: &BankSet, buckets: &[(u8, u64)], limit: u32)
        -> Result<Vec<Node>, StoreError>;
    /// Names and aliases changed since `since`, for the entity-spotting dictionary cache.
    fn alias_delta(&self, banks: &BankSet, since: Option<Revision>) -> Result<AliasDelta, StoreError>;

    // notes, watchpoints, episodes
    fn notes(&self, bank: &BankId) -> Result<Vec<Note>, StoreError>;
    fn watchpoints(&self, banks: &BankSet, active_only: bool) -> Result<Vec<Watchpoint>, StoreError>;
    fn episode(&self, banks: &BankSet, id: &EpisodeId) -> Result<Option<Episode>, StoreError>;
    fn idempotent_response(&self, caller: &PrincipalId, key: &str)
        -> Result<Option<StoredResponse>, StoreError>;

    // export (streams in deterministic order; constant memory)
    fn export(&self, banks: &BankSet, opts: &ExportOpts, sink: &mut dyn RecordSink)
        -> Result<ExportStats, StoreError>;
}

pub trait WriteTxn: ReadTxn {
    fn put_bank(&mut self, b: &Bank) -> Result<(), StoreError>;
    fn bump_epoch(&mut self, bank: &BankId, e: &NewEpoch) -> Result<u32, StoreError>;
    fn insert_items(&mut self, items: &[NewItem]) -> Result<Vec<ItemRow>, StoreError>;
    fn update_items(&mut self, changes: &[ItemChange]) -> Result<u64, StoreError>;
    fn delete_items(&mut self, banks: &BankSet, ids: &[ItemId], t: &Tombstone) -> Result<u64, StoreError>;
    fn put_nodes(&mut self, nodes: &[NewNode]) -> Result<Vec<NodeId>, StoreError>;
    fn put_aliases(&mut self, aliases: &[Alias]) -> Result<(), StoreError>;
    fn merge_node(&mut self, from: &NodeId, into: &NodeId) -> Result<(), StoreError>;
    fn put_space(&mut self, s: &EmbeddingSpace) -> Result<SpaceId, StoreError>;
    fn put_vectors(&mut self, space: SpaceId, rows: &[(ItemRid, &[f32])]) -> Result<(), StoreError>;
    fn drop_vectors(&mut self, space: SpaceId, rows: Option<&[ItemRid]>) -> Result<u64, StoreError>;
    fn enqueue_episode(&mut self, e: &NewEpisode) -> Result<EpisodeId, StoreError>;
    fn claim_episodes(&mut self, w: &WorkerId, now: Millis, lease: Millis, max: u32)
        -> Result<Vec<Lease>, StoreError>;
    /// Leases are checked by (episode, token): one claim call may share a token across its batch.
    fn renew_lease(&mut self, e: &EpisodeId, l: &LeaseToken, until: Millis) -> Result<bool, StoreError>;
    /// False when the lease was lost: the caller must not apply anything.
    fn finish_episode(&mut self, e: &EpisodeId, l: &LeaseToken, outcome: &EpisodeOutcome)
        -> Result<bool, StoreError>;
    fn put_note(&mut self, n: &NoteWrite) -> Result<(), StoreError>;
    fn commit_notes(&mut self, bank: &BankId, now: Millis) -> Result<u32, StoreError>;
    fn put_watchpoint(&mut self, w: &NewWatchpoint) -> Result<WatchId, StoreError>;
    fn finish_watchpoint(&mut self, id: &WatchId, now: Millis) -> Result<bool, StoreError>;
    fn log_exposures(&mut self, t: &TrajectoryId, rows: &[(ItemRid, u32)], now: Millis)
        -> Result<(), StoreError>;
    fn append_ops(&mut self, e: &OpsEntry) -> Result<Revision, StoreError>;
    fn import(&mut self, r: &ExportRecord, policy: ConflictPolicy) -> Result<ImportEffect, StoreError>;
    fn commit(self: Box<Self>) -> Result<Revision, StoreError>;
    // Dropping without commit rolls back.
}

pub struct ItemFilter<'a> {
    pub banks: &'a BankSet,
    pub at: TimeSel,                       // Current(now) | AsOf(t) | Any (audit only)
    pub statuses: StatusSet,               // default: active, probation, suspect
    pub own_trajectory: Option<&'a TrajectoryId>,  // adds this trajectory's staged items
    pub authorities: AuthoritySet,
    pub min_trust: Option<Trust>,
}

pub enum StoreError {
    Busy { retry_after_ms: u64 }, Unsupported(&'static str), Conflict(&'static str),
    VersionUnsupported { found: u32, max: u32 }, Corrupt(String), Io(String),
}
```

Rules for every backend:

1. Every method applies `BankSet` and `ItemFilter` exactly; no method returns rows outside them.
2. Text arrives redacted; backends never log row content.
3. Write transactions are short: the engine never calls an embedder, extractor, network or
   filesystem walk while a `WriteTxn` is open.
4. Idempotent where named (`put_*`, `import` with a policy, `finish_episode` keyed by lease).
5. Errors are typed; storage failures are never turned into empty results or business refusals.
6. Object safety: the traits are used as `Arc<dyn Backend>`; no generic methods.

## 4. Capability matrix

| Capability | SQLite | Postgres | Memory |
| --- | --- | --- | --- |
| Lexical | FTS5 BM25, porter + unicode61 | `tsvector` + GIN, `ts_rank_cd` (`english` or `simple` config) | Core BM25 over an in-memory inverted index, no stemming |
| Vector | exact (sqlite-vec `vec0`, f32; int8 index P4), ≤ ~200k vectors per view for budgets | pgvector exact or HNSW (ANN, recall < 1) | exact brute force |
| Graph step (`edges_from`) | indexed lookups | indexed lookups | maps |
| As-of (history) reads | lexical + graph + structured | same | same |
| Vector as-of | no (current only) | no | yes (not relied on) |
| Transactions | serializable (single writer); reads see one WAL snapshot | reads `REPEATABLE READ READ ONLY` (one snapshot); writes `READ COMMITTED` + row locks, one transaction | serializable (lock) |
| Concurrent writers | serialized (process thread + file lock) | yes | serialized |
| Multi-process, one host | yes | yes | no |
| Multi-host | no | yes | no |
| Durable | yes (`FULL` default) | yes | no |
| Isolation aid | file per store | schema per store; optional row-level security | instance per store |
| Max item text | 2,000 bytes | 2,000 bytes | 2,000 bytes |

Degradation: when a generator is missing the engine skips it and adds its name to
`meta.degraded` (`vector`, `stemming`, `history_vector`). Ranking uses only ranks, so different
native scores (BM25 vs `ts_rank_cd`) do not change the fusion arithmetic; result order may differ
slightly between backends and the conformance suite asserts sets and rank bands, not exact order.

## 5. SQLite backend (default)

### 5.1 Files, connections, pragmas

- Store directory (`0700`): `memory.db` (+ `-wal`, `-shm`), `backups/`, `models/` (if models are
  installed per store; default models live in `$XDG_DATA_HOME/agent-memory/models`).
- Per process: one writer connection on the writer thread; reader connections pooled (default 4),
  opened with `SQLITE_OPEN_READ_ONLY` and `PRAGMA query_only = 1`.
- Pragmas: `journal_mode = WAL`, `synchronous = FULL` (or `NORMAL` by config), `foreign_keys = ON`,
  `busy_timeout = 5000`, `trusted_schema = OFF`, `temp_store = MEMORY`, `cache_size = -16000`,
  `mmap_size = 268435456` (readers), `wal_autocheckpoint = 1000`, `application_id = 0x414d454d`,
  `user_version = <schema_version>`.
- Writes use `BEGIN IMMEDIATE`; a `SQLITE_BUSY` after `busy_timeout` maps to `busy`.
- sqlite-vec is compiled in and registered with `sqlite3_auto_extension` at startup (feature
  `vector`); it is never loaded from a file path.

### 5.2 DDL (schema version 1)

```sql
CREATE TABLE store_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;

CREATE TABLE banks (
  id         TEXT PRIMARY KEY,
  kind       TEXT NOT NULL,              -- org|team|project|role|agent|session|user|custom
  epoch      INTEGER NOT NULL DEFAULT 1,
  settings   TEXT NOT NULL DEFAULT '{}', -- JSON: quotas, retention, budgets
  created_at INTEGER NOT NULL,
  deleted_at INTEGER
) STRICT;

CREATE TABLE epochs (
  bank_id    TEXT NOT NULL REFERENCES banks(id),
  epoch      INTEGER NOT NULL,
  label      TEXT NOT NULL,              -- e.g. 'model:claude-opus-5.5'
  stack      TEXT,                       -- e.g. 'svelte@' for a stack-scoped bump
  created_at INTEGER NOT NULL,
  PRIMARY KEY (bank_id, epoch)
) STRICT;

CREATE TABLE nodes (
  rid         INTEGER PRIMARY KEY,
  id          TEXT NOT NULL UNIQUE,      -- UUIDv7
  bank_id     TEXT NOT NULL REFERENCES banks(id),
  name        TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
  name_key    TEXT NOT NULL,             -- normalized key (interfaces §2.4)
  kind        TEXT NOT NULL DEFAULT 'concept',
  summary     TEXT,                      -- observation text (P4)
  merged_into TEXT REFERENCES nodes(id),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
) STRICT;
CREATE UNIQUE INDEX nodes_key ON nodes(bank_id, name_key) WHERE merged_into IS NULL;

CREATE TABLE node_aliases (
  bank_id   TEXT NOT NULL,
  alias_key TEXT NOT NULL,
  node_id   TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
  PRIMARY KEY (bank_id, alias_key)
) STRICT, WITHOUT ROWID;

CREATE TABLE node_lsh (                  -- MinHash LSH buckets (P2)
  bank_id TEXT NOT NULL,
  band    INTEGER NOT NULL,              -- 0..15
  bucket  INTEGER NOT NULL,              -- 64-bit band hash
  node_id TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
  PRIMARY KEY (bank_id, band, bucket, node_id)
) STRICT, WITHOUT ROWID;

CREATE TABLE items (
  rid            INTEGER PRIMARY KEY,    -- FTS and vector rowid
  id             TEXT NOT NULL UNIQUE,   -- UUIDv7
  ref            TEXT NOT NULL,          -- last 10 hex digits of id
  bank_id        TEXT NOT NULL REFERENCES banks(id),
  authority      INTEGER NOT NULL CHECK (authority IN (1,2,3,4)), -- 1 heuristic 2 preference 3 fact 4 rule
  kind           INTEGER NOT NULL CHECK (kind IN (1,2,3,4)),      -- world experience opinion observation
  trust          INTEGER NOT NULL CHECK (trust IN (0,1,2,3)),     -- principal system agent external
  status         INTEGER NOT NULL CHECK (status IN (0,1,2,3,4,5)),-- proposed staged active probation suspect retired
  retired_reason TEXT CHECK (retired_reason IN
                   ('retracted','aborted','evicted','deprecated','rewritten','merged')),
  polarity       INTEGER NOT NULL DEFAULT 0 CHECK (polarity IN (-1,0,1)), -- rules: -1 forbid, 1 require
  rule_scope     INTEGER CHECK (rule_scope IN (1,2)),                     -- 1 always, 2 on_match
  text           TEXT NOT NULL CHECK (length(text) BETWEEN 1 AND 2000),
  search_extra   TEXT NOT NULL DEFAULT '', -- entity names, split identifiers, tags (core-computed)
  subject_id     TEXT REFERENCES nodes(id),
  predicate      TEXT,
  object_id      TEXT REFERENCES nodes(id),
  confidence     REAL NOT NULL DEFAULT 1.0 CHECK (confidence BETWEEN 0.0 AND 1.0),
  stack          TEXT,
  epoch          INTEGER NOT NULL DEFAULT 1,
  trajectory_id  TEXT,
  supersedes     TEXT,                   -- item id
  valid_from     INTEGER NOT NULL,
  valid_to       INTEGER,
  time_bounded   INTEGER NOT NULL DEFAULT 0 CHECK (time_bounded IN (0,1)),
  recorded_at    INTEGER NOT NULL,
  retired_at     INTEGER,
  u_alpha        REAL NOT NULL DEFAULT 2.0,
  u_beta         REAL NOT NULL DEFAULT 1.0,
  u_obs          INTEGER NOT NULL DEFAULT 0,
  u_probation_wins INTEGER NOT NULL DEFAULT 0,
  support_count  INTEGER NOT NULL DEFAULT 1,
  contradiction_count INTEGER NOT NULL DEFAULT 0,
  source_episode_id TEXT,
  extractor      TEXT,                   -- 'model/version' for extracted rows
  created_by     TEXT NOT NULL,          -- opaque principal id
  anchor_path    TEXT,
  anchor_symbol  TEXT,
  anchor_hash    TEXT,                   -- blake3 hex
  tags           TEXT NOT NULL DEFAULT '',
  CHECK ((subject_id IS NULL) = (predicate IS NULL) AND (predicate IS NULL) = (object_id IS NULL)),
  CHECK (valid_to IS NULL OR valid_to > valid_from),
  CHECK (authority <> 4 OR trust = 0),
  CHECK (authority = 4 OR (polarity = 0 AND rule_scope IS NULL)),
  CHECK ((status = 5) = (retired_at IS NOT NULL)),
  CHECK (status <> 0 OR authority = 4)
) STRICT;

CREATE INDEX items_current   ON items(bank_id, authority, status) WHERE status IN (2,3,4);
CREATE INDEX items_rules     ON items(bank_id, rule_scope, status) WHERE authority = 4;
CREATE INDEX items_subject   ON items(subject_id, predicate) WHERE status <> 5;
CREATE INDEX items_object    ON items(object_id, predicate)  WHERE status <> 5;
CREATE INDEX items_ref       ON items(bank_id, ref);
CREATE INDEX items_staged    ON items(trajectory_id) WHERE status = 1;
CREATE INDEX items_valid_to  ON items(bank_id, valid_to) WHERE valid_to IS NOT NULL AND status <> 5;
CREATE INDEX items_anchor    ON items(bank_id, anchor_path) WHERE anchor_path IS NOT NULL AND status <> 5;
CREATE INDEX items_episode   ON items(source_episode_id) WHERE source_episode_id IS NOT NULL;
CREATE INDEX items_dedupe    ON items(bank_id, subject_id, predicate, object_id) WHERE status IN (1,2,3,4);

-- Contentless FTS with delete support (SQLite >= 3.43), keyed by items.rid: O(log n) maintenance.
CREATE VIRTUAL TABLE items_fts USING fts5(
  text, search_extra, content = '', contentless_delete = 1,
  tokenize = 'porter unicode61 remove_diacritics 2'
);
CREATE TRIGGER items_fts_ai AFTER INSERT ON items WHEN new.status <> 5 BEGIN
  INSERT INTO items_fts(rowid, text, search_extra) VALUES (new.rid, new.text, new.search_extra);
END;
CREATE TRIGGER items_fts_au AFTER UPDATE OF text, search_extra, status ON items BEGIN
  DELETE FROM items_fts WHERE rowid = old.rid;
  INSERT INTO items_fts(rowid, text, search_extra)
    SELECT new.rid, new.text, new.search_extra WHERE new.status <> 5;
END;
CREATE TRIGGER items_fts_ad AFTER DELETE ON items BEGIN
  DELETE FROM items_fts WHERE rowid = old.rid;
END;

CREATE TABLE embedding_spaces (
  id            INTEGER PRIMARY KEY,
  name          TEXT NOT NULL UNIQUE,    -- 'bge-small-en-v1.5@<hash12>/384'
  model         TEXT NOT NULL,
  weights_hash  TEXT NOT NULL,           -- blake3 of the weights file
  dims          INTEGER NOT NULL CHECK (dims BETWEEN 8 AND 4096),
  metric        TEXT NOT NULL DEFAULT 'cosine',
  pooling       TEXT NOT NULL,           -- cls | mean
  query_prefix  TEXT NOT NULL DEFAULT '',
  doc_prefix    TEXT NOT NULL DEFAULT '',
  truncate_dims INTEGER,                 -- Matryoshka truncation, then L2 re-normalization
  state         TEXT NOT NULL CHECK (state IN ('building','active','retiring')),
  created_at    INTEGER NOT NULL
) STRICT;

CREATE TABLE item_vectors (               -- canonical copy; source for rebuilds and export
  space_id INTEGER NOT NULL REFERENCES embedding_spaces(id),
  item_rid INTEGER NOT NULL REFERENCES items(rid) ON DELETE CASCADE,
  vec      BLOB NOT NULL,                 -- f32 little-endian, dims * 4 bytes, unit L2 norm
  PRIMARY KEY (space_id, item_rid)
) STRICT, WITHOUT ROWID;
-- Derived KNN index per space, created by the engine when the space is created:
--   CREATE VIRTUAL TABLE item_vec_<space_id> USING vec0(
--     bank_id TEXT PARTITION KEY, embedding float[<dims>] distance_metric=cosine);
-- rowid = items.rid. Holds only current items. Queried once per bank of the view
-- (WHERE bank_id = ? AND embedding MATCH ? AND k = ?), results merged in the core.

CREATE TABLE episodes (
  rid              INTEGER PRIMARY KEY,
  id               TEXT NOT NULL UNIQUE,
  bank_id          TEXT NOT NULL REFERENCES banks(id),
  trajectory_id    TEXT,
  created_by       TEXT NOT NULL,
  min_trust        INTEGER NOT NULL CHECK (min_trust IN (0,1,2,3)),
  bytes            INTEGER NOT NULL,
  occurred_at      INTEGER NOT NULL,
  recorded_at      INTEGER NOT NULL,
  state            INTEGER NOT NULL CHECK (state IN (0,1,2,3,4)), -- stored queued leased done dead
  attempts         INTEGER NOT NULL DEFAULT 0,
  next_attempt_at  INTEGER,
  lease_token      TEXT,
  lease_owner      TEXT,
  lease_expires_at INTEGER,
  last_error       TEXT,                 -- redacted, <= 1 KiB
  extracted_at     INTEGER,
  purged_at        INTEGER               -- message text removed by retention
) STRICT;
CREATE INDEX episodes_queue ON episodes(state, next_attempt_at) WHERE state IN (1,2);
CREATE INDEX episodes_bank  ON episodes(bank_id, recorded_at);

CREATE TABLE episode_messages (
  rid         INTEGER PRIMARY KEY,
  episode_rid INTEGER NOT NULL REFERENCES episodes(rid) ON DELETE CASCADE,
  seq         INTEGER NOT NULL,
  role        TEXT NOT NULL CHECK (role IN ('user','assistant','tool','system')),
  source      INTEGER NOT NULL CHECK (source IN (0,1,2,3)),
  name        TEXT,
  text        TEXT NOT NULL,
  UNIQUE (episode_rid, seq)
) STRICT;
CREATE VIRTUAL TABLE episode_fts USING fts5(
  text, content = '', contentless_delete = 1, tokenize = 'porter unicode61 remove_diacritics 2'
);
CREATE TRIGGER episode_fts_ai AFTER INSERT ON episode_messages BEGIN
  INSERT INTO episode_fts(rowid, text) VALUES (new.rid, new.text);
END;
CREATE TRIGGER episode_fts_au AFTER UPDATE OF text ON episode_messages BEGIN
  DELETE FROM episode_fts WHERE rowid = old.rid;
  INSERT INTO episode_fts(rowid, text) SELECT new.rid, new.text WHERE new.text <> '';
END;
CREATE TRIGGER episode_fts_ad AFTER DELETE ON episode_messages BEGIN
  DELETE FROM episode_fts WHERE rowid = old.rid;
END;

CREATE TABLE notes (
  bank_id          TEXT NOT NULL REFERENCES banks(id),
  section          TEXT NOT NULL CHECK (length(section) BETWEEN 1 AND 64),
  committed        TEXT NOT NULL DEFAULT '',
  staged           TEXT,                 -- NULL: no pending change; '' : pending clear
  committed_tokens INTEGER NOT NULL DEFAULT 0,
  staged_tokens    INTEGER NOT NULL DEFAULT 0,
  updated_at       INTEGER NOT NULL,
  updated_by       TEXT NOT NULL,
  PRIMARY KEY (bank_id, section)
) STRICT, WITHOUT ROWID;

CREATE TABLE watchpoints (
  id            TEXT PRIMARY KEY,
  ref           TEXT NOT NULL,
  bank_id       TEXT NOT NULL REFERENCES banks(id),
  on_entity_key TEXT,
  on_file_glob  TEXT,
  on_tool       TEXT,
  text          TEXT NOT NULL CHECK (length(text) BETWEEN 1 AND 500),
  one_shot      INTEGER NOT NULL DEFAULT 1 CHECK (one_shot IN (0,1)),
  trust         INTEGER NOT NULL CHECK (trust IN (0,1,2,3)),
  created_at    INTEGER NOT NULL,
  created_by    TEXT NOT NULL,
  done_at       INTEGER,
  CHECK (on_entity_key IS NOT NULL OR on_file_glob IS NOT NULL OR on_tool IS NOT NULL)
) STRICT;
CREATE INDEX watch_active ON watchpoints(bank_id) WHERE done_at IS NULL;

CREATE TABLE exposures (
  trajectory_id TEXT NOT NULL,
  item_rid      INTEGER NOT NULL REFERENCES items(rid) ON DELETE CASCADE,
  first_rank    INTEGER NOT NULL,
  shown_at      INTEGER NOT NULL,
  PRIMARY KEY (trajectory_id, item_rid)
) STRICT, WITHOUT ROWID;

CREATE TABLE ops_log (
  seq             INTEGER PRIMARY KEY,   -- the store revision
  at              INTEGER NOT NULL,
  op              TEXT NOT NULL,
  caller          TEXT NOT NULL,
  bank_id         TEXT,
  affected        TEXT NOT NULL,         -- JSON array of ids; never item text
  idempotency_key TEXT,
  result          TEXT NOT NULL,         -- 'ok' or an error code
  response        TEXT                   -- stored response for idempotent replay, <= 4 KiB
) STRICT;
CREATE UNIQUE INDEX ops_idem ON ops_log(caller, idempotency_key) WHERE idempotency_key IS NOT NULL;

CREATE TABLE tombstones (
  id         TEXT PRIMARY KEY,
  kind       TEXT NOT NULL CHECK (kind IN ('item','episode','node','watchpoint','bank')),
  bank_id    TEXT NOT NULL,
  deleted_at INTEGER NOT NULL,
  reason     TEXT NOT NULL
) STRICT;
```

Notes on the DDL:

- `items_fts` covers every non-retired item, including superseded ones (they are still `active`
  with a past `valid_to`), so lexical history queries work. Current-time filtering happens in the
  join with `items` **before** `LIMIT`, so superseded rows cannot starve results.
- The vector index holds current items only, because KNN applies `k` inside the virtual table.
  Items are removed from it on supersede, retire or delete; items whose `valid_to` passes by the
  clock are removed by `maintain purge` (hourly in `serve`) and, until then, filtered after KNN with
  oversampling (`k' = 2k`).
- `contentless_delete` needs SQLite 3.43+. If the pinned bundled SQLite lacks it (P1 spike checks),
  the fallback is an external-content table over a `items_search(rid, text, search_extra)` side
  table with the FTS5 `'delete'` command.
- Entity names are joined by `name_key` within the view's banks only. There is no `lower(name)`
  scan and no cross-bank name match (REVIEW F-09).

### 5.3 Query patterns (illustrative)

Lexical candidates for `recall` (current time, view of banks `?1..?n`):

```sql
SELECT i.rid, bm25(items_fts, 1.0, 0.6) AS s
FROM items_fts JOIN items i ON i.rid = items_fts.rowid
WHERE items_fts MATCH :q                       -- core-built: quoted terms OR-ed, ≤ 24 terms
  AND i.bank_id IN (:b1, :b2, :b3, :b4)
  AND (i.status IN (2,3,4) OR (i.status = 1 AND i.trajectory_id = :traj))
  AND i.valid_from <= :now AND (i.valid_to IS NULL OR i.valid_to > :now)
ORDER BY s LIMIT 50;
```

One graph step for `check` (structural predicates, current):

```sql
SELECT i.rid, i.subject_id, i.predicate, i.object_id, i.trust, i.status
FROM items i
WHERE i.subject_id IN (/* ≤ 64 node ids */)
  AND i.predicate IN ('IS_A','CONTAINS','DEPENDS_ON','REQUIRES_RUNTIME','USES_PROTOCOL','MERGED_INTO','RENAMED_TO')
  AND i.bank_id IN (/* view */)
  AND i.status IN (2,3,4)
  AND i.valid_from <= :now AND (i.valid_to IS NULL OR i.valid_to > :now)
LIMIT :cap;
```

Episode claim (one statement, compare-and-set):

```sql
UPDATE episodes
SET state = 2, lease_token = :token, lease_owner = :worker, lease_expires_at = :now + :lease_ms,
    attempts = attempts + 1
WHERE rid IN (
  SELECT rid FROM episodes
  WHERE (state = 1 AND (next_attempt_at IS NULL OR next_attempt_at <= :now))
     OR (state = 2 AND lease_expires_at <= :now)
  ORDER BY recorded_at LIMIT :max)
RETURNING id, lease_token, lease_expires_at, attempts;
```

### 5.4 Backup

`maintain backup` uses `VACUUM INTO '<dir>/backups/memory.<ts>.db'` (a consistent copy while
readers and writers continue). Migrations take one first. Logical backups use `export`.

## 6. Postgres backend

| Aspect | Design |
| --- | --- |
| Layout | One schema per store (`am_<store_id>`), same logical tables; `uuid` for ids, `bigint` milliseconds for times (parity with SQLite), `jsonb` for settings and ops entries, `smallint` enums |
| Lexical | `search tsvector GENERATED ALWAYS AS (to_tsvector(:cfg, text || ' ' || search_extra)) STORED` + GIN on items and episode messages; `websearch_to_tsquery`-compatible query built by the core |
| Vector | `vector(<dims>)` column in `item_vectors_<space>`; exact scan below 50k rows per space, HNSW (`vector_cosine_ops`) above; bank filter with `bank_id = ANY($1)` and iterative index scans where available; oversampling `k' = 2k` |
| Without pgvector | Backend starts lexical-only (`meta.degraded: ["vector"]`) |
| Concurrency | Engine still serializes its own writes; across processes, row locks; episode claims with `FOR UPDATE SKIP LOCKED`; idempotency by unique index; migrations under `pg_advisory_lock(<store hash>)` |
| Isolation | Optional row-level security: policy `bank_id = ANY (current_setting('am.banks')::text[])`, set with `SET LOCAL` per transaction by the backend from the `BankSet`; defense in depth behind the dispatcher |
| Client | Synchronous `postgres` crate with rustls (feature `postgres` only); pool of 4-16 connections |
| Durability | Postgres defaults (`synchronous_commit = on`) |

## 7. Memory backend

- State in ordered maps behind one `RwLock`; a write transaction records mutations and applies them
  on commit (rollback = discard), giving read-your-writes inside the transaction.
- Lexical: the core's BM25 implementation (k1 = 1.2, b = 0.75) over an inverted index with the same
  tokenizer the core uses to build FTS queries, without stemming.
- Vector: exact cosine. Graph and filters: maps and scans.
- Not durable; `export` and `import` work. Limits: intended for ≤ 100k items.

## 8. Migrations and versioning

- **Logical schema version** (integer) shared by all backends. Each version has, per durable
  backend, `migrations/<backend>/<NNNN>_<name>.sql` and optionally a Rust step
  `fn(&mut dyn WriteTxn) -> Result<(), StoreError>` for data rewrites. The memory backend is always
  at the latest version.
- **On open**: read the version (`PRAGMA user_version` / `store_meta`).
  - Newer than the binary supports → `version_unsupported`; the binary never writes to it.
  - Older → migrate if `auto_migrate` (default `true` for SQLite, `false` for Postgres; `agent-memory
    maintain migrate` otherwise). Steps: exclusive lock (SQLite `BEGIN EXCLUSIVE`, Postgres advisory
    lock) → backup (`VACUUM INTO`; Postgres relies on the operator's backups and refuses without
    `--i-have-a-backup`) → each step in its own transaction → `integrity_check` (quick) and
    `foreign_key_check` → set version. A failed step rolls back that step and leaves the store at the
    last good version.
  - Other processes see `unavailable` (retryable) during a migration.
- **Rules**: forward-only; additive where possible; destructive changes by create-copy-swap; derived
  indexes (FTS, vec) are rebuilt by `maintain reindex` when their definition changes; every
  migration ships with a fixture store of the previous version and a test that migrates it and runs
  the conformance subset.
- **Compatibility**: readers ignore unknown columns; a binary supports opening stores from the
  previous two schema versions with automatic migration.

## 9. Export and import

Format `agent-memory-export/1`: UTF-8 JSON lines, optionally gzip (`.jsonl.gz`), streamed.

```json
{"type":"header","format":"agent-memory-export","version":1,"exported_at":"2026-12-02T10:00:00Z","source":{"engine":"agent-memory/0.4.1","backend":"sqlite","schema_version":3,"store_id":"..."},"banks":["org","project/0193a0..."],"includes":{"episodes":true,"vectors":false,"ops_log":false}}
{"type":"bank","id":"project/0193a0...","kind":"project","epoch":2,"settings":{}}
{"type":"epoch","bank":"project/0193a0...","epoch":2,"label":"model:claude-opus-5.5","stack":null,"created_at":"..."}
{"type":"node","id":"0193...","bank":"project/0193a0...","name":"Auth_Service","kind":"service","merged_into":null,"aliases":["auth-service","AuthService"]}
{"type":"item","id":"0193...","bank":"project/0193a0...","authority":"fact","kind":"world","trust":"agent","status":"active","text":"Auth_Service signs JWTs with EdDSA.","subject":"0193...","predicate":"USES_ALGORITHM","object":"0193...","valid_from":"2026-11-24T04:30:00Z","valid_to":null,"recorded_at":"...","supersedes":"0193...","utility":{"alpha":2.0,"beta":1.0,"obs":0},"provenance":{"episode":"0193...","extractor":null,"created_by":"member:..."},"anchor":null,"tags":[]}
{"type":"episode","id":"0193...","bank":"session/...","trajectory":"...","state":"done","occurred_at":"...","messages":[{"role":"user","source":"principal","name":null,"text":"..."}]}
{"type":"note","bank":"agent/...","section":"objective","committed":"...","staged":null}
{"type":"watchpoint","id":"0193...","bank":"project/...","on_file_glob":"billing/**","text":"Update the rounding mode","one_shot":true,"done_at":null}
{"type":"space","name":"bge-small-en-v1.5@3a9c.../384","model":"bge-small-en-v1.5","dims":384,"pooling":"cls","query_prefix":"","doc_prefix":"","truncate_dims":null}
{"type":"vector","space":"bge-small-en-v1.5@3a9c.../384","item":"0193...","f32le_b64":"..."}
{"type":"tombstone","id":"0193...","kind":"item","bank":"project/...","deleted_at":"...","reason":"forget"}
{"type":"footer","counts":{"bank":2,"node":118,"item":2311,"episode":40},"blake3":"<hex of all preceding bytes>"}
```

- **Order**: header, banks, epochs, spaces, nodes, items (by bank, then id), episodes, notes,
  watchpoints, vectors, tombstones, footer. Deterministic for diffing and testing.
- **Export options**: bank subset (admin builds the `BankSet`), `--episodes`, `--vectors`,
  `--since <revision>` (incremental, from `ops_log`; P3).
- **Import**: verifies header version and footer hash before committing; applies in batches of 1,000
  records per transaction with a resumable checkpoint in `store_meta`; conflict policy
  `skip | overwrite | fail` (default `skip`, by id); `--map-bank old=new`; tombstones win over items;
  re-runs redaction on every text; recomputes `search_extra`, FTS and LSH; imports vectors only when
  the space (name and weights hash) matches an installed model, otherwise queues `maintain reembed`.
- **Moving between backends**: `agent-memory export --store A > dump.jsonl.gz && agent-memory import
  --store B dump.jsonl.gz`, then `agent-memory maintain check --store B` compares counts per bank and
  type with the footer.

## 10. Backend conformance suite

`agent-memory-testkit::conformance::run(backend_factory)` runs against every backend in CI
(Postgres via a container in a separate job). It covers:

| Area | Assertions |
| --- | --- |
| Isolation | No method returns rows outside the `BankSet`; name keys never resolve across banks outside the view |
| Time | Current, as-of and audit filters; time-bounded expiry without writes; supersede vs retract semantics |
| Status | Each transition of the state machine; staged visible only to its trajectory |
| Lexical | Superseded items findable as-of, not current; retired never; deleted gone from FTS |
| Vector | KNN returns only current items; space separation; degradation flag without capability |
| Graph | `edges_from` direction, predicate filter, per-node limit |
| Queue | Claim, concurrent claim exclusion, expiry reclaim, stale-lease finish refused, dead letter |
| Idempotency | Stored responses; duplicate import skipped |
| Export/import | Round trip memory → SQLite → Postgres → memory yields identical canonical dumps |
| Crash (SQLite) | Kill the process during a write loop 50 times; store opens, integrity check passes, every acknowledged write present, no partial request visible |
