-- T1 (round 27): threads and provenance. A session records what kind of thread it is, a title,
-- the host's link to reopen it, and the parent message it was forked from. Captured messages
-- record whether the host injected them (never extracted) and a hash that a forked session's
-- capture checks to leave out what its parent lineage already holds. Additive: columns and
-- indexes only.
ALTER TABLE sessions ADD COLUMN kind INTEGER CHECK (kind IN (0,1,2,3));   -- main thread subagent task
ALTER TABLE sessions ADD COLUMN title TEXT CHECK (length(title) <= 128);
ALTER TABLE sessions ADD COLUMN link TEXT CHECK (length(link) <= 512);
ALTER TABLE sessions ADD COLUMN fork_rid INTEGER REFERENCES sessions(rid) ON DELETE SET NULL;
ALTER TABLE sessions ADD COLUMN fork_episode TEXT;                       -- the parent's episode ref
ALTER TABLE sessions ADD COLUMN fork_seq INTEGER;
ALTER TABLE episode_messages ADD COLUMN injected INTEGER NOT NULL DEFAULT 0 CHECK (injected IN (0,1));
ALTER TABLE episode_messages ADD COLUMN hash INTEGER;
CREATE INDEX episode_messages_hash ON episode_messages(hash) WHERE hash IS NOT NULL;
CREATE INDEX episodes_ref ON episodes(ref);
