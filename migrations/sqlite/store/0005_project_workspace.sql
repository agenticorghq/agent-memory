-- P2 C4c (round 36): job kind 16, `project_workspace`, a projection of a workspace document whose
-- manifest the server computed (the built-in worker claims these; a host's worker asking for
-- `projection` gets both). SQLite cannot widen a CHECK in place: the table is rebuilt with the
-- same columns, rows and indexes.
CREATE TABLE pipeline_jobs_v5 (
  rid              INTEGER PRIMARY KEY,
  kind             INTEGER NOT NULL CHECK (kind BETWEEN 1 AND 16),
    -- 1 encode 2 appraise 3 link 4 extract 5 reappraise 6 replay 7 reflect
    -- 8 consolidate_entities 9 decay 10 identity 11 reembed 12 purge 13 project 14 forget_person
    -- 15 consolidate 16 project_workspace
  target           TEXT NOT NULL,
  priority         INTEGER NOT NULL,
  state            INTEGER NOT NULL CHECK (state IN (0,1,3)),
  attempts         INTEGER NOT NULL DEFAULT 0,
  next_attempt_at  INTEGER NOT NULL,
  lease_token      TEXT,
  lease_owner      TEXT,
  lease_expires_at INTEGER,
  last_error       TEXT,
  created_at       INTEGER NOT NULL
) STRICT;
INSERT INTO pipeline_jobs_v5 SELECT * FROM pipeline_jobs;
DROP TABLE pipeline_jobs;
ALTER TABLE pipeline_jobs_v5 RENAME TO pipeline_jobs;
CREATE INDEX jobs_ready ON pipeline_jobs(state, priority DESC, next_attempt_at) WHERE state IN (0,1);
CREATE UNIQUE INDEX jobs_once ON pipeline_jobs(kind, target) WHERE state = 0;
