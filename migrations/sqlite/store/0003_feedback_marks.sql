-- F1 (feedback that changes recall): one open harmful or irrelevant verdict per row, for questions
-- like one query (the query's content terms as 8-byte hashes, never the text) or for any question.
-- A helpful verdict deletes the memory's rows. Additive: a table only.
CREATE TABLE feedback_marks (
  rid         INTEGER PRIMARY KEY,
  memory_rid  INTEGER NOT NULL REFERENCES memories(rid) ON DELETE CASCADE,
  verdict     INTEGER NOT NULL CHECK (verdict IN (2, 3)),   -- 2 harmful 3 irrelevant (UseVerdict)
  any_query   INTEGER NOT NULL CHECK (any_query IN (0, 1)),
  terms       BLOB NOT NULL,                                 -- 8 bytes per term hash, little-endian, sorted; empty for any
  at          INTEGER NOT NULL
) STRICT;
CREATE INDEX feedback_marks_memory ON feedback_marks(memory_rid);
