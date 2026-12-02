-- Copied verbatim from docs/agent-memory-storage.md §7.5 (revision of 2026-12-02).
CREATE TABLE stores (
  rid            INTEGER PRIMARY KEY,
  store_id       TEXT NOT NULL UNIQUE,                  -- UUIDv7
  agent_id       TEXT NOT NULL UNIQUE,                  -- 'agentic-org:member/0193…' | 'local:coder'
  display_name   TEXT NOT NULL,
  location       TEXT NOT NULL UNIQUE,                  -- relative dir (SQLite) or schema name (Postgres)
  layout         TEXT NOT NULL CHECK (layout IN ('sqlite','schema_per_agent','shared','memory')),
  state          TEXT NOT NULL CHECK (state IN ('active','detached','migrating','archived')),
  schema_version INTEGER NOT NULL,
  settings       TEXT NOT NULL DEFAULT '{}',            -- quotas, retention, approval policy, high-stakes entities
  created_at     INTEGER NOT NULL,
  archived_at    INTEGER
) STRICT;

-- Which stores reference an identity, a source or an applied rule key. Rebuildable from the stores.
CREATE TABLE identity_index (namespace TEXT NOT NULL, external_id TEXT NOT NULL,
  store INTEGER NOT NULL REFERENCES stores(rid), PRIMARY KEY (namespace, external_id, store)) STRICT, WITHOUT ROWID;
CREATE TABLE source_index (uri_hash TEXT NOT NULL,
  store INTEGER NOT NULL REFERENCES stores(rid), PRIMARY KEY (uri_hash, store)) STRICT, WITHOUT ROWID;
CREATE TABLE rule_index (rule_key TEXT NOT NULL,
  store INTEGER NOT NULL REFERENCES stores(rid), PRIMARY KEY (rule_key, store)) STRICT, WITHOUT ROWID;

CREATE TABLE access_tokens (
  id         TEXT PRIMARY KEY,
  hash       TEXT NOT NULL UNIQUE,                       -- blake3 of the secret; the secret is never stored
  kind       TEXT NOT NULL CHECK (kind IN ('session','api','host')),
  principal  TEXT NOT NULL,
  agent_id   TEXT,                                       -- session tokens: the bound agent
  trust      INTEGER NOT NULL CHECK (trust IN (0,1,2,3)),
  scopes     TEXT NOT NULL,                              -- JSON: ops, read-only, cross-agent grant
  created_by TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  revoked_at INTEGER
) STRICT;

CREATE TABLE registry_log (
  seq INTEGER PRIMARY KEY, at INTEGER NOT NULL, actor TEXT NOT NULL,
  change TEXT NOT NULL, store INTEGER, detail TEXT NOT NULL DEFAULT '{}'
) STRICT;
