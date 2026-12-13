-- Limit claim candidates to the worker's kinds and due times before ordering by global priority.
CREATE INDEX jobs_ready_by_kind ON pipeline_jobs(kind, state, next_attempt_at) WHERE state IN (0,1);
