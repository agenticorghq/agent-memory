-- agent-memory store schema version 1 (storage §7.4), SQLite. Generated from the DDL of the storage
-- spec; the additions of milestone E1a are marked `SPEC (E1a)` and listed at the end.
-- Applied in one transaction by the migrations runner (storage §13); `user_version` is set after it.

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
                   -- 0 neutral 1 joy 2 sadness 3 fear 4 anger 5 disgust 6 surprise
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
  triple       TEXT                                     -- SPEC (E1a): JSON [subject, predicate, object] as written; the claim
                                                        -- columns must be all set or all null, so the names wait here
) STRICT;
-- Written in the intake transaction only when `about` or `entity_kinds` is non-empty; the link stage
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
CREATE INDEX mentions_memory  ON mentions(memory_rid);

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
-- names); recomputed whenever a text is rewritten; deleted by triggers with their memory or message.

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
  flags      INTEGER NOT NULL,                          -- the memory's tier and status bits that H17 and H32 filter on, mirrored by the writer lane
  PRIMARY KEY (space_id, rid)
) STRICT, WITHOUT ROWID;                                -- about 60 B per row: an open reads about 60 MB at 1M, not the 2 GB of memory_vectors
-- No vector index in the database. The core keeps the active space's codes resident per open store
-- (§10.3): a popcount scan picks k' = 32k candidates, reranked exactly by `memory_vectors.rid` here.
-- SPEC (E1a): the foreign keys of memory_vectors.memory_rid and memory_codes.rid need an index on the
-- child column (a memory's delete cascades to its vectors and codes; the flags trigger finds them).
CREATE INDEX memory_vectors_memory ON memory_vectors(memory_rid);
CREATE INDEX memory_codes_rid      ON memory_codes(rid);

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
  name        TEXT,                                     -- tool name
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

CREATE TABLE pipeline_jobs (
  rid              INTEGER PRIMARY KEY,
  kind             INTEGER NOT NULL CHECK (kind BETWEEN 1 AND 15),
    -- 1 encode 2 appraise 3 link 4 extract 5 reappraise 6 replay 7 reflect
    -- 8 consolidate_entities 9 decay 10 identity 11 reembed 12 purge 13 project 14 forget_person
    -- 15 consolidate (the fourth stage, ingestion §6; numbered last so 1-14 keep their values)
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
  interactions  INTEGER NOT NULL DEFAULT 0,             -- episodes the entity authored or took part in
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

-- ---------------------------------------------------------------------------------------------
-- E1a additions: triggers that keep derived rows in the same transaction as the memory change.

-- SPEC (E1a): mention spans of gists and details are deleted with their memory (storage §7.4 says
-- "deleted by triggers with their memory or message"; the trigger for messages is above).
CREATE TRIGGER memory_spans_ad AFTER DELETE ON memories BEGIN
  DELETE FROM mention_spans WHERE target IN (1, 2) AND target_rid = old.rid;
END;

-- SPEC (E1a): `mentions.current` and `mentions.salience` follow the memory (storage §7.4 notes: "maintained
-- by the engine in the same transaction"); current = status in (2,3,4) and not superseded, where a
-- time-bounded memory's own valid_to does not count (readers re-check validity on the rows they fetch).
CREATE TRIGGER memory_mentions_au AFTER UPDATE OF status, valid_to, salience ON memories BEGIN
  UPDATE mentions SET
    current = (new.status IN (2,3,4) AND (new.valid_to IS NULL OR new.time_bounded = 1)),
    salience = new.salience
  WHERE memory_rid = new.rid;
END;

-- SPEC (E1a): `memory_codes.flags` mirror the memory's tier and status (bits 0-1 tier, 2-4 status, 5 has
-- valid_to), written in the same transaction as the change ("mirrored by the writer lane", §10.3).
CREATE TRIGGER memory_codes_au AFTER UPDATE OF status, tier, valid_to ON memories BEGIN
  UPDATE memory_codes SET flags = (new.tier | (new.status << 2) | ((new.valid_to IS NOT NULL) << 5))
  WHERE rid IN (SELECT rid FROM memory_vectors WHERE memory_rid = new.rid);
END;
