-- P2 C7b (round 44): H8 and H9 read an entity's mentions in the index's own order. The tie-break
-- columns (`memory_rid DESC, role`) were the table's primary key in ascending order, so every read
-- sorted all of a node's mentions before its LIMIT: about 30 ms each for a node with 20,000
-- mentions at 1M memories. With them in the index, a read stops after `limit` rows.
DROP INDEX mentions_recent;
DROP INDEX mentions_salient;
CREATE INDEX mentions_recent  ON mentions(node_rid, current, at DESC, memory_rid DESC, role);
CREATE INDEX mentions_salient ON mentions(node_rid, current, salience DESC, at DESC, memory_rid DESC, role);
