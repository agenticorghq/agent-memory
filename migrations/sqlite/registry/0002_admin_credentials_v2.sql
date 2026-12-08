-- agent-memory registry schema version 2 (round 18, P1a A1; storage §7.5): admin credentials by key only.
-- `admin_credentials` is rebuilt for the kinds 'owner', 'service' and 'fido2' with a required public key
-- (copy, drop, rename; one transaction, the runner's). P0 never wrote a v1 row of kind 'polkit' or
-- 'unprotected' or without a key; if one exists the copy violates the new constraints and the migration
-- is refused (the registry stays at version 1).
--
-- `enrollments` gains the columns the server's results need (a small table: the three ADD COLUMNs rewrite
-- nothing): whether the request is for an admin key, and the credential and agent an approval produced.

CREATE TABLE admin_credentials_v2 (
  id          TEXT PRIMARY KEY,                          -- adm_<ulid>
  kind        TEXT NOT NULL CHECK (kind IN ('owner','service','fido2')),
  name        TEXT NOT NULL,
  public_key  BLOB NOT NULL,                             -- P-256 key
  fido2_credential BLOB,
  sign_count  INTEGER,
  created_at  INTEGER NOT NULL, revoked_at INTEGER
) STRICT;
INSERT INTO admin_credentials_v2(id, kind, name, public_key, fido2_credential, sign_count, created_at, revoked_at)
  SELECT id, kind, name, public_key, fido2_credential, sign_count, created_at, revoked_at FROM admin_credentials;
DROP TABLE admin_credentials;
ALTER TABLE admin_credentials_v2 RENAME TO admin_credentials;

ALTER TABLE enrollments ADD COLUMN admin_key INTEGER NOT NULL DEFAULT 0;
ALTER TABLE enrollments ADD COLUMN credential_id TEXT;      -- approved: the device or admin credential created
ALTER TABLE enrollments ADD COLUMN agent_result TEXT;       -- approved: the agent the device belongs to
CREATE INDEX auth_log_at ON auth_log(at);
