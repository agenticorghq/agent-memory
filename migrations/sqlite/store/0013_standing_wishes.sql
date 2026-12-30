-- The wishes that `context` lists at the start of every conversation, without a look at the other memories.
CREATE INDEX mem_standing_wishes ON memories(valid_from) WHERE instr(tags, '"standing-wish"') > 0;
