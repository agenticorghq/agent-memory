-- P2 C7c (round 45): the change log behind the code snapshot files (storage §10.3). A snapshot file
-- copies a space's `memory_codes` as of a log sequence number; a reader applies the rows logged
-- after it (flag updates, deletions) and the rows above the file's highest `rid` (new codes).
-- AUTOINCREMENT: a sequence number is never reused after the log is pruned. Only spaces that have a
-- snapshot log (their `store_meta` key exists), so small stores pay one lookup per code change.
-- Inserts are not logged: a new code's rid is above the file's top unless the top row was deleted
-- after the file (`memory_vectors.rid` can then be reused), which the reader sees in the log and
-- answers with a full scan.
CREATE TABLE memory_codes_log (
  seq      INTEGER PRIMARY KEY AUTOINCREMENT,
  space_id INTEGER NOT NULL,
  rid      INTEGER NOT NULL
);
CREATE INDEX memory_codes_log_space ON memory_codes_log(space_id, seq);
CREATE TRIGGER memory_codes_log_au AFTER UPDATE ON memory_codes
WHEN EXISTS (SELECT 1 FROM store_meta WHERE key = 'codes_snapshot:' || new.space_id) BEGIN
  INSERT INTO memory_codes_log(space_id, rid) VALUES (new.space_id, new.rid);
END;
CREATE TRIGGER memory_codes_log_ad AFTER DELETE ON memory_codes
WHEN EXISTS (SELECT 1 FROM store_meta WHERE key = 'codes_snapshot:' || old.space_id) BEGIN
  INSERT INTO memory_codes_log(space_id, rid) VALUES (old.space_id, old.rid);
END;
