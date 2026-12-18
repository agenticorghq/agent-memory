-- Time-triggered watchpoints are sparse. A deadline scan visits only outstanding occurrences.
CREATE TABLE watch_schedules (
  watch_rid       INTEGER PRIMARY KEY REFERENCES watchpoints(rid) ON DELETE CASCADE,
  due_at          INTEGER NOT NULL,
  revision        INTEGER NOT NULL,
  acknowledged_at INTEGER,
  cancelled       INTEGER NOT NULL CHECK (cancelled IN (0,1)),
  finished        INTEGER NOT NULL DEFAULT 0 CHECK (finished IN (0,1))
) STRICT;

CREATE INDEX watch_schedules_pending ON watch_schedules(due_at)
  WHERE finished = 0 AND cancelled = 0 AND acknowledged_at IS NULL;

-- Mirror completion for the partial index. The watchpoint remains the source of done_at.
CREATE TRIGGER watch_schedule_finish AFTER UPDATE OF done_at ON watchpoints
WHEN NEW.done_at IS NOT OLD.done_at
BEGIN
  UPDATE watch_schedules SET finished = (NEW.done_at IS NOT NULL) WHERE watch_rid = NEW.rid;
END;
