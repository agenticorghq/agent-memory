-- The design DDL (§7.4) abbreviates these as "triggers as for memory_fts"; written out here.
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
CREATE TRIGGER episode_fts_ai AFTER INSERT ON episode_messages BEGIN
  INSERT INTO episode_fts(rowid, text) VALUES (new.rid, new.text);
END;
CREATE TRIGGER episode_fts_au AFTER UPDATE OF text ON episode_messages BEGIN
  DELETE FROM episode_fts WHERE rowid = old.rid;
  INSERT INTO episode_fts(rowid, text) VALUES (new.rid, new.text);
END;
CREATE TRIGGER episode_fts_ad AFTER DELETE ON episode_messages BEGIN
  DELETE FROM episode_fts WHERE rowid = old.rid;
END;
