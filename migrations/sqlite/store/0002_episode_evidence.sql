-- I2 (extraction): which memories a captured message was also written as, and which messages
-- support an extracted memory. Additive: tables only.
CREATE TABLE episode_message_memories (
  episode_rid INTEGER NOT NULL REFERENCES episodes(rid) ON DELETE CASCADE,
  seq         INTEGER NOT NULL,
  memory_rid  INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  PRIMARY KEY (episode_rid, seq, memory_rid)
) STRICT, WITHOUT ROWID;
CREATE INDEX episode_message_memories_memory ON episode_message_memories(memory_rid);

CREATE TABLE memory_evidence (
  memory_rid  INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  episode_rid INTEGER NOT NULL REFERENCES episodes(rid) ON DELETE CASCADE,
  seq         INTEGER NOT NULL,
  PRIMARY KEY (memory_rid, episode_rid, seq)
) STRICT, WITHOUT ROWID;
CREATE INDEX memory_evidence_episode ON memory_evidence(episode_rid, seq);
