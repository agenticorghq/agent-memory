CREATE TABLE knowledge_clock (
  slot INTEGER PRIMARY KEY CHECK (slot = 1),
  cutover INTEGER NOT NULL,
  latest INTEGER NOT NULL CHECK (latest >= cutover),
  legacy_max_rid INTEGER NOT NULL
) STRICT;

-- Missing metadata denotes the cutover. Existing stores need no row rewrites or backfill scan.
CREATE TABLE memory_knowledge (
  memory_rid INTEGER PRIMARY KEY REFERENCES memories(rid) ON DELETE CASCADE,
  inserted_revision INTEGER NOT NULL,
  known_from INTEGER NOT NULL CHECK (known_from >= inserted_revision)
) STRICT;
CREATE INDEX mem_inserted_revision ON memory_knowledge(inserted_revision, memory_rid);

CREATE TABLE episode_knowledge (
  episode_rid INTEGER PRIMARY KEY REFERENCES episodes(rid) ON DELETE CASCADE,
  known_from INTEGER NOT NULL
) STRICT;

CREATE TABLE episode_message_knowledge (
  message_rid INTEGER PRIMARY KEY REFERENCES episode_messages(rid) ON DELETE CASCADE,
  known_from INTEGER NOT NULL
) STRICT;

-- A rename changes an entity's display label without modifying its assertion rows. Preserve
-- only the label being closed. Its node owns the history and its erasure cascades.
CREATE TABLE node_name_versions (
  node_rid INTEGER NOT NULL REFERENCES nodes(rid) ON DELETE CASCADE,
  known_to INTEGER NOT NULL,
  name TEXT NOT NULL,
  PRIMARY KEY (node_rid, known_to)
) WITHOUT ROWID, STRICT;

CREATE TABLE evidence_knowledge (
  memory_rid INTEGER NOT NULL,
  episode_rid INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  known_from INTEGER NOT NULL,
  PRIMARY KEY (memory_rid, episode_rid, seq),
  FOREIGN KEY (memory_rid, episode_rid, seq) REFERENCES memory_evidence(memory_rid, episode_rid, seq) ON DELETE CASCADE
) WITHOUT ROWID, STRICT;

-- Open versions live in memories. Closed versions store the fields an assertion update can
-- change. Their gist, source anchor and other immutable fields come from the live logical row.
CREATE TABLE assertion_versions (
  memory_rid INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  known_from INTEGER NOT NULL,
  known_to INTEGER NOT NULL CHECK (known_to > known_from),
  valid_to INTEGER,
  status INTEGER NOT NULL,
  retired_reason TEXT,
  retired_at INTEGER,
  stage INTEGER NOT NULL,
  tier INTEGER NOT NULL,
  subject_rid INTEGER,
  predicate TEXT,
  object_rid INTEGER,
  raw_triple TEXT,
  supersedes_rid INTEGER,
  epoch INTEGER NOT NULL,
  salience REAL NOT NULL,
  valence REAL NOT NULL,
  surprise REAL NOT NULL,
  emotion INTEGER NOT NULL,
  emotion2 INTEGER NOT NULL,
  stale INTEGER NOT NULL,
  row_version INTEGER NOT NULL,
  PRIMARY KEY (memory_rid, known_from)
) WITHOUT ROWID, STRICT;

CREATE INDEX assertion_known_to ON assertion_versions(known_to, known_from, memory_rid);
CREATE INDEX assertion_subject ON assertion_versions(subject_rid, predicate, known_to) WHERE subject_rid IS NOT NULL;
CREATE INDEX assertion_object ON assertion_versions(object_rid) WHERE object_rid IS NOT NULL;

CREATE TRIGGER memory_knowledge_ai AFTER INSERT ON memories BEGIN
  INSERT INTO memory_knowledge SELECT new.rid, latest + 1, latest + 1 FROM knowledge_clock;
END;

CREATE TRIGGER episode_knowledge_ai AFTER INSERT ON episodes BEGIN
  INSERT INTO episode_knowledge SELECT new.rid, latest + 1 FROM knowledge_clock;
END;

CREATE TRIGGER evidence_knowledge_ai AFTER INSERT ON memory_evidence BEGIN
  INSERT INTO evidence_knowledge SELECT new.memory_rid, new.episode_rid, new.seq, latest + 1 FROM knowledge_clock;
END;

CREATE TRIGGER node_name_knowledge_bu BEFORE UPDATE OF name ON nodes
WHEN old.name IS NOT new.name BEGIN
  INSERT INTO node_name_versions SELECT old.rid, latest + 1, old.name FROM knowledge_clock WHERE slot = 1
  ON CONFLICT (node_rid, known_to) DO NOTHING;
END;

CREATE TRIGGER memory_knowledge_au AFTER UPDATE OF valid_to, status, stage, tier, subject_rid,
    predicate, object_rid, supersedes_rid, epoch, salience, valence, surprise, emotion, emotion2, stale
ON memories WHEN old.authority <> 4
  AND coalesce((SELECT known_from FROM memory_knowledge WHERE memory_rid = old.rid), 0) <= (SELECT latest FROM knowledge_clock)
  AND new.retired_reason IS NOT 'retracted'
  AND (old.valid_to IS NOT new.valid_to OR old.status IS NOT new.status
       OR old.retired_reason IS NOT new.retired_reason OR old.retired_at IS NOT new.retired_at
       OR old.stage IS NOT new.stage OR old.tier IS NOT new.tier
       OR old.subject_rid IS NOT new.subject_rid OR old.predicate IS NOT new.predicate OR old.object_rid IS NOT new.object_rid
       OR old.supersedes_rid IS NOT new.supersedes_rid OR old.epoch IS NOT new.epoch
       OR old.salience IS NOT new.salience OR old.valence IS NOT new.valence OR old.surprise IS NOT new.surprise
       OR old.emotion IS NOT new.emotion OR old.emotion2 IS NOT new.emotion2 OR old.stale IS NOT new.stale)
BEGIN
  INSERT INTO assertion_versions
  SELECT old.rid, coalesce((SELECT known_from FROM memory_knowledge WHERE memory_rid = old.rid), cutover), latest + 1,
         old.valid_to, old.status, old.retired_reason, old.retired_at, old.stage, old.tier,
         old.subject_rid, old.predicate, old.object_rid,
         (SELECT triple FROM memory_link_hints WHERE memory_rid = old.rid),
         old.supersedes_rid, old.epoch, old.salience, old.valence, old.surprise,
         old.emotion, old.emotion2, old.stale, old.row_version
  FROM knowledge_clock;
  INSERT INTO memory_knowledge SELECT new.rid, 0, latest + 1 FROM knowledge_clock WHERE slot = 1
  ON CONFLICT (memory_rid) DO UPDATE SET known_from = excluded.known_from;
END;

CREATE TRIGGER memory_knowledge_retract_au AFTER UPDATE OF retired_reason ON memories
WHEN new.retired_reason = 'retracted' BEGIN
  DELETE FROM assertion_versions WHERE memory_rid = new.rid;
  INSERT INTO memory_knowledge SELECT new.rid, 0, latest + 1 FROM knowledge_clock WHERE slot = 1
  ON CONFLICT (memory_rid) DO UPDATE SET known_from = excluded.known_from;
END;

-- Mutations that replace identifying content are privacy changes. No revision retains it.
CREATE TRIGGER memory_knowledge_privacy_au AFTER UPDATE OF text, search_extra ON memories
WHEN old.text IS NOT new.text OR old.search_extra IS NOT new.search_extra BEGIN
  DELETE FROM assertion_versions WHERE memory_rid = new.rid;
  INSERT INTO memory_knowledge SELECT new.rid, 0, latest + 1 FROM knowledge_clock WHERE slot = 1
  ON CONFLICT (memory_rid) DO UPDATE SET known_from = excluded.known_from;
END;

CREATE TRIGGER node_knowledge_privacy_bd BEFORE DELETE ON nodes BEGIN
  DELETE FROM assertion_versions WHERE subject_rid = old.rid OR object_rid = old.rid;
END;

CREATE TRIGGER source_knowledge_privacy_bd BEFORE DELETE ON sources BEGIN
  DELETE FROM assertion_versions WHERE memory_rid IN (SELECT rid FROM memories WHERE source_rid = old.rid);
  INSERT INTO memory_knowledge
  SELECT m.rid, 0, k.latest + 1 FROM memories m CROSS JOIN knowledge_clock k WHERE m.source_rid = old.rid
  ON CONFLICT (memory_rid) DO UPDATE SET known_from = excluded.known_from;
END;
