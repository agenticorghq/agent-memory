-- agent-memory registry schema version 1 (storage §7.5), SQLite: metadata about stores, never memory
-- content. Applied in one transaction by the migrations runner (storage §13).

CREATE TABLE stores (
  rid            INTEGER PRIMARY KEY,
  store_id       TEXT NOT NULL UNIQUE,                  -- UUIDv7 from the core's IdSource (NewStore.store_id); backends mint no ids
  agent_id       TEXT NOT NULL UNIQUE,                  -- opaque: 'agt_01je8q3v7w…' or chosen by the admin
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
  protection  TEXT NOT NULL CHECK (protection IN ('secure_enclave','tpm','keychain','secret_service','file')),  -- secure_enclave: signed builds only
  name        TEXT NOT NULL, platform TEXT NOT NULL,
  enrolled_by TEXT NOT NULL,                             -- admin credential id, or 'auto' (single-user)
  enrolled_at INTEGER NOT NULL, last_used_at INTEGER,
  revoked_at  INTEGER
) STRICT;
CREATE INDEX devices_agent ON devices(agent_id) WHERE revoked_at IS NULL;
CREATE TABLE enrollments (
  id          TEXT PRIMARY KEY,
  code_hash   TEXT NOT NULL UNIQUE,                      -- blake3 of the user code
  agent_id    TEXT,                                      -- or NULL with create_spec
  create_spec TEXT,                                      -- JSON {handle, display_name} for init
  public_key  BLOB NOT NULL, protection TEXT NOT NULL, name TEXT NOT NULL, platform TEXT NOT NULL,   -- protection: as devices, or fido2 for an admin key
  source      TEXT NOT NULL,                             -- peer address or 'unix'
  nonce       BLOB NOT NULL,
  state       TEXT NOT NULL CHECK (state IN ('pending','approved','denied','expired')),
  created_at  INTEGER NOT NULL, expires_at INTEGER NOT NULL
) STRICT;
CREATE TABLE admin_credentials (
  id          TEXT PRIMARY KEY,                          -- adm_<ulid>
  kind        TEXT NOT NULL CHECK (kind IN ('fido2','polkit','service','unprotected')),
  name        TEXT NOT NULL,
  public_key  BLOB,                                      -- NULL for polkit (no key)
  fido2_credential BLOB,                                 -- fido2: the authenticator's credential id
  sign_count  INTEGER,                                   -- fido2: last signature counter seen; must increase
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
                                                         -- token_issued | token_renewed | token_revoked | device_revoked | proof_failed | admin_op
  credential_id TEXT, agent_id TEXT, presence TEXT,      -- presence: polkit-password | fido2 | service | unprotected | touch-id (signed builds)
  source TEXT, detail TEXT NOT NULL DEFAULT '{}'
) STRICT;

CREATE TABLE registry_log (
  seq INTEGER PRIMARY KEY, at INTEGER NOT NULL, actor TEXT NOT NULL,
  change TEXT NOT NULL, store INTEGER, detail TEXT NOT NULL DEFAULT '{}'
) STRICT;
