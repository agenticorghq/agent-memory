-- P2 C7a (round 42): lexical indexing leaves the acknowledgement path (decision D1). A new memory
-- is queued here instead of written into `memory_fts` by its own commit; the pipeline indexes the
-- queue in one batch per round (one FTS5 segment for many memories, not one per commit), and
-- `recall` scores the queued memories in the core until then, so a memory is findable by its
-- words at once either way.
CREATE TABLE memory_lex_pending (rid INTEGER PRIMARY KEY);

DROP TRIGGER memory_fts_ai;
CREATE TRIGGER memory_fts_ai AFTER INSERT ON memories WHEN new.status <> 5 BEGIN
  INSERT INTO memory_lex_pending(rid) VALUES (new.rid);
END;
-- A queued memory is not in `memory_fts` yet: the batch reads its row as it is then.
DROP TRIGGER memory_fts_au;
CREATE TRIGGER memory_fts_au AFTER UPDATE OF text, search_extra, status ON memories
WHEN NOT EXISTS (SELECT 1 FROM memory_lex_pending WHERE rid = old.rid) BEGIN
  DELETE FROM memory_fts WHERE rowid = old.rid;
  INSERT INTO memory_fts(rowid, text, search_extra)
    SELECT new.rid, new.text, new.search_extra WHERE new.status <> 5;
END;
DROP TRIGGER memory_fts_ad;
-- One trigger, in this order: the index delete only for a memory that left the queue earlier.
CREATE TRIGGER memory_fts_ad AFTER DELETE ON memories BEGIN
  DELETE FROM memory_fts
   WHERE rowid = (SELECT old.rid WHERE NOT EXISTS (SELECT 1 FROM memory_lex_pending WHERE rid = old.rid));
  DELETE FROM memory_lex_pending WHERE rid = old.rid;
END;
