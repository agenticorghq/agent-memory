# M17 · Evidence, latency and working memory

[Starting measurements](m16-results.md) · [Plan and release criteria](m17-plan.md)

M16 passed 148 of 176 new checks. The [instrumented replay](m16-witness/independent.md)
found all of the required records in the first three eligible positions
on every one of the 28 failures. The verifier returned nothing. Sixteen
requests skipped review, twelve found no qualifying passage and none
reached the learned scorer. M16 recovered four excerpts on older checks
even with a constant score. The new experiment should change how we
verify the relationship the user asks for. Leave first-stage recall,
the number of candidates and the learned thresholds alone.

Performance has equal standing. A short query took 25.79 / 69.95 ms
at p50 / p99 under scheduled arrivals. Long Recall took 38.40 / 90.49 ms.
Capture p99 was 41.78 / 27.15 ms on the two schedules. The largest daemon
reached 512.6 MiB. In the 100k vector benchmark the process including the
test harness reached 795 MiB. The [previous comparison](m16-service.md)
also found large differences between trials of the same build.

## Read path

1. Preserve the existing authorized read snapshot, explicit source
   choices, historical time and budget. Keep direct requests about a
   subject separate from questions about relationships between records.
   Work only over the existing bounded eligible candidates.
2. Within each existing specialized route, identify what has to be true
   of a complete answer. A place needs a particular object or person,
   the right kind of location, and a stated value. A historical state
   needs the visible version that applies at the requested time. A
   comparison needs two different occurrences with compatible roles,
   actions, dates and participants. A handoff needs the same intermediate
   entity on both records. A disagreement needs independent incompatible
   values concerning one subject, property, scope and time.
3. Reconsider missing support only where the route can independently
   establish the complete relationship. Require the candidate itself to
   carry the value. Preserve uncertainty, negation, competing witnesses
   and contradictory evidence. Never infer a current state from an old
   mention. Do not repair a missing premise with a high similarity score.
4. Use the existing single-record, pair, linked, observations or conflict
   decision and its original citations. Keep dependencies atomic through
   the final packer. An incomplete pair cannot imply a duration or
   resolved conflict. Keep qualified dialogue distinct from facts.
   Revalidate erasure, revision and exposure as before.

Do not turn this into a second general parser. Use a small, testable
change at the existing point where each route proves support. An
observed benchmark gain is insufficient if an unrelated negative,
reversed role, superseded version or budget boundary now passes as a
fact. Prefer removing an unhelpful branch to carrying an unvalidated
fallback into the next milestone.

## Faster local embedding

The M16 32-token cold test spent 25.4 ms of a 29.4 ms median in
encoder execution. Verification in isolated SQLite probes took 31–45
microseconds. Prioritize the matrix projections. Partition independent
output rows over the existing query pool. Evaluate token tiling and
wider SIMD on processors with runtime support. Preserve the order of
accumulation within each output, f32 model weights, query token cap,
embedding space, cache identity, document path and general fallback.
No additional model copy or persistent per-user cache. A portable
fallback remains mandatory.

Measure cold and warm queries separately. Measure elapsed time at
scheduled arrival as well as inside the daemon. A shorter wait caused
by abandoning vector work, weakening durability, shrinking the query or
cutting the deadline counts against the experiment.

## Controlling memory at erasure and under load

The 100k vector database and its WAL reached a combined 766 MiB during
the earlier run. The ordinary writer uses SQLite `temp_store=MEMORY`.
Repacking a database during secure cleanup can materialize another
database-sized image. Before implementation a single-process probe
with the same linked SQLite library, a 4 MiB cache, WAL, FULL sync and
a 94,433,280-byte database measured peak RSS rising from 7,616 to
106,400 KiB with in-memory scratch. File-backed scratch rose from
7,604 to 11,664 KiB. Both integrity checks passed. This isolated
experiment does not measure a server or prove privacy.

Evaluate a tightly scoped maintenance exception on a platform where
SQLite uses a private, unlinked temporary database. Keep ordinary
writer and reader operations in memory. Guard temporary schema state,
avoid a process-wide temporary-directory change, and restore normal
settings on errors. Keep the existing writer serialization, checkpoint
gate, secure deletion, FTS cleanup, snapshot removal, actual vacuum and
WAL truncation. No visible copy, unprotected export, deferred erasure
or weaker acknowledgement. Quantify any additional scratch-space and
I/O cost. Check allocation pressure and safe failure when disk space
is scarce. If the private path cannot be established, retain the
existing in-memory behavior.

A separate memory source is the number of active reader connections
and their private caches. Measure resident memory, queued requests,
cache pressure and deadline behavior before changing any default.
Treat process peak, on-disk files and client footprint separately.
A drop in a benchmark's generator allocations would not demonstrate
a daemon improvement.

## Write path

Trace Capture outliers against reader activity, server time, WAL
growth and durable acknowledgement. Prefer bounded resource reuse
where it reduces pressure. Keep the same durable transaction,
idempotency and reply boundary. Report the single-agent and
100-agent throughput targets independently. No change in crash or
power-loss semantics is acceptable in exchange for throughput.
