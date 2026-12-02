-- Benchmark schema, identical on both engines: verbatim pieces of sql/store_v1.sql plus spike-only tables (S-3 sql/bench_sqlite.sql without the sqlite-vec vec0 tables, which the design dropped).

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

CREATE TABLE nodes (
  rid         INTEGER PRIMARY KEY,
  id          TEXT NOT NULL UNIQUE,                     -- UUIDv7
  ref         TEXT NOT NULL,                            -- 'n-' + last 10 hex
  name        TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
  name_key    TEXT NOT NULL,                            -- NFKC, lower, separators folded
  disambig    TEXT NOT NULL DEFAULT '',                 -- '' or identity hash
  kind        TEXT NOT NULL,
  is_self     INTEGER NOT NULL DEFAULT 0 CHECK (is_self IN (0,1)),
  merged_into INTEGER REFERENCES nodes(rid) ON DELETE SET NULL,
  summary     TEXT,
  trust       INTEGER NOT NULL CHECK (trust IN (0,1,2,3)),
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

-- Trigram index over each node's name and aliases (rowid = nodes.rid): fuzzy and substring search.
CREATE VIRTUAL TABLE node_names USING fts5(names, content = '', contentless_delete = 1,
                                           tokenize = 'trigram');

CREATE TABLE sources (
  rid           INTEGER PRIMARY KEY,
  id            TEXT NOT NULL UNIQUE,
  ref           TEXT NOT NULL,                          -- 's-' + last 10 hex
  node_rid      INTEGER NOT NULL REFERENCES nodes(rid) ON DELETE CASCADE, -- the document or file entity
  uri           TEXT NOT NULL UNIQUE CHECK (length(uri) <= 1024),
  kind          TEXT NOT NULL CHECK (kind IN ('document','file','web','other')),
  version       TEXT,                                   -- host or client version label
  content_hash  TEXT NOT NULL,                          -- blake3 of the version last read
  authority     INTEGER NOT NULL DEFAULT 0 CHECK (authority IN (0,1,2)),  -- none system principal (host-asserted)
  rule_policy   INTEGER NOT NULL DEFAULT 1 CHECK (rule_policy IN (0,1,2)), -- ignore propose adopt
  asserted_by   TEXT,
  state         INTEGER NOT NULL DEFAULT 0 CHECK (state IN (0,1,2)),       -- current changed gone
  reads         INTEGER NOT NULL DEFAULT 0,
  first_read_at INTEGER NOT NULL,
  last_read_at  INTEGER NOT NULL
) STRICT;
CREATE INDEX sources_node ON sources(node_rid);

CREATE TABLE memories (
  rid            INTEGER PRIMARY KEY,                   -- FTS and vector rowid
  id             TEXT NOT NULL UNIQUE,                  -- UUIDv7
  ref            TEXT NOT NULL,                         -- 'm-' + last 10 hex
  authority      INTEGER NOT NULL CHECK (authority IN (1,2,3,4)),   -- heuristic preference fact rule
  kind           INTEGER NOT NULL CHECK (kind IN (1,2,3,4,5)),      -- world experience opinion observation procedure
  class          INTEGER GENERATED ALWAYS AS (CASE WHEN authority = 4 THEN 4
                   WHEN authority = 1 THEN 3 WHEN kind IN (2,4) THEN 1 ELSE 2 END) VIRTUAL,
  principal_verified INTEGER NOT NULL DEFAULT 1 CHECK (principal_verified IN (0,1)),
                                                        -- 0 = principal_unverified (local mode without OS auth)
  row_version    INTEGER NOT NULL DEFAULT 0,            -- bumped on every change; stage processors check it
                                                        -- 1 episodic 2 semantic 3 procedural 4 rule
  origin         INTEGER NOT NULL CHECK (origin BETWEEN 1 AND 8),
                   -- 1 remember 2 capture 3 extracted 4 reflection 5 projection 6 import 7 manifest 8 principal
  trust          INTEGER NOT NULL CHECK (trust IN (0,1,2,3)),       -- principal system agent external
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
  created_by     TEXT NOT NULL,                         -- opaque principal id
  tags           TEXT NOT NULL DEFAULT '',
  CHECK ((subject_rid IS NULL) = (predicate IS NULL) AND (predicate IS NULL) = (object_rid IS NULL)),
  CHECK (valid_to IS NULL OR valid_to > valid_from),
  CHECK (authority <> 4 OR trust = 0),
  CHECK (authority = 4 OR (polarity = 0 AND rule_scope IS NULL AND rule_key IS NULL)),
  CHECK ((status = 5) = (retired_at IS NOT NULL)),
  CHECK (status <> 0 OR authority = 4),
  CHECK (source_rid IS NULL OR source_anchor IS NOT NULL),
  CHECK (principal_verified = 1 OR trust = 0)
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

CREATE TABLE embedding_spaces (
  id            INTEGER PRIMARY KEY,
  name          TEXT NOT NULL UNIQUE,                   -- 'granite-embedding-97m-multilingual-r2@<hash12>/384'
  model         TEXT NOT NULL,
  weights_hash  TEXT NOT NULL,                          -- blake3 of the weights file
  dims          INTEGER NOT NULL CHECK (dims BETWEEN 8 AND 4096),
  metric        TEXT NOT NULL DEFAULT 'cosine',
  pooling       TEXT NOT NULL,                          -- cls | mean
  query_prefix  TEXT NOT NULL DEFAULT '',
  doc_prefix    TEXT NOT NULL DEFAULT '',
  truncate_dims INTEGER,
  max_tokens    INTEGER NOT NULL,
  hot_format    TEXT NOT NULL DEFAULT 'f32' CHECK (hot_format IN ('f32','bit')),
  state         TEXT NOT NULL CHECK (state IN ('building','active','retiring')),
  created_at    INTEGER NOT NULL
) STRICT;

CREATE TABLE memory_vectors (                           -- canonical copy: rebuilds, rerank, export
  rid        INTEGER PRIMARY KEY,                       -- rowid table: rows are ~1.5 KB (too large for WITHOUT ROWID)
  space_id   INTEGER NOT NULL REFERENCES embedding_spaces(id),
  memory_rid INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  vec        BLOB NOT NULL,                             -- f32 little-endian, unit L2 norm
  code       BLOB NOT NULL,                             -- 1-bit code (dims / 8 bytes) for binary scans
  UNIQUE (space_id, memory_rid)
) STRICT;

CREATE TABLE memory_events (                            -- outbox, written in the same transaction as the change
  seq        INTEGER PRIMARY KEY,                       -- resume token of the event stream
  at         INTEGER NOT NULL,
  kind       INTEGER NOT NULL,                          -- interfaces §10
  subject    TEXT NOT NULL,                             -- 'm:<id>' | 'n:<id>' | 'e:<id>' | 'c:<id>' | 's:<id>' | 'j:<rid>'
  session_id TEXT,
  data       TEXT NOT NULL DEFAULT '{}'                 -- small JSON: stage, tier, salience, emotion, ids; never memory text
) STRICT;
CREATE INDEX events_at ON memory_events(at);



-- Spike-only: claim edges as their own table (in the design they are `memories` rows with
-- subject_rid/predicate/object_rid; the covering partial indexes are identical to mem_edges_out/in).
CREATE TABLE edges (
  rid         INTEGER PRIMARY KEY,
  memory_rid  INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  subject_rid INTEGER NOT NULL REFERENCES nodes(rid),
  predicate   TEXT NOT NULL,
  object_rid  INTEGER NOT NULL REFERENCES nodes(rid),
  valid_from  INTEGER NOT NULL,
  valid_to    INTEGER,
  trust       INTEGER NOT NULL CHECK (trust IN (0,1,2,3)),
  status      INTEGER NOT NULL CHECK (status IN (0,1,2,3,4,5))
) STRICT;
CREATE INDEX edges_out ON edges(subject_rid, predicate, valid_to, valid_from, object_rid, trust, status)
                       WHERE subject_rid IS NOT NULL AND status IN (2,3,4);
CREATE INDEX edges_in  ON edges(object_rid, predicate, valid_to, valid_from, subject_rid, trust, status)
                       WHERE object_rid IS NOT NULL AND status IN (2,3,4);

