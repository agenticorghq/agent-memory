# M12 · Release assessment

**Hold release.** On four new histories both engines passed
**161/176**, below the minimum of **173**. The candidate improved
previously seen cases, but all four new conflicts went unrecognized.
In the long-query workload 16 Recall calls timed out waiting for a
reader. A personal agent should still check the cited sources before
changing a plan, acting on a preference or treating a request as
confirmed.

| Measure | M10/M11 | M12 | Release condition |
|---|---:|---:|---|
| First run on the same four new histories | 161/176 | 161/176 | ≥173 |
| Negative Recall probes exposing evidence | 4/44 | 3/44 | 0 |
| New disagreements correctly flagged | 0/4 | 0/4 | 4/4 |
| Mandatory rules and privacy or erasure checks | 20/20 and 16/16 | 20/20 and 16/16 | All pass |
| Previously disclosed histories | 1,028/1,056 | 1,044/1,056 | 19 gains, 3 losses |
| Short Recall p50 / p95 / p99, ms | 31.37 / 46.82 / 82.39 | 32.74 / 51.12 / 90.17 | p50 <25, p99 <75 |
| Short Capture p99, ms | 38.28 | 54.53 | <15 |
| Failed calls on short / long lists | 0 / 0 | 0 / 16 | 0 on both |
| Maximum daemon RSS on short / long lists, MiB | 538.4 / 526.9 | 487.3 / 528.6 | ≤512 on both |
| Durable acknowledgments/s for one agent | 2,749 | 2,763 | ≥2,000 |
| Durable acknowledgments/s for 100 agents | 1,322 | 1,419 | ≥10,000 |

The [design](m12-architecture.md) and [verification plan](m12-verification.md)
preceded implementation. The candidate is `facc733`. The baseline uses
the prior M10/M11 engine, including a build of `55222ab` for the new
histories. Timing rows above use fresh pairs on the same worker.
The [scoreboard](m12-scoreboard.json) includes the case-level differences,
category counts, matched token costs, trial results, execution failures
and hashes. All four tracks share this one candidate.

## What changed and what the review found

1. **Claims and linked evidence.** Recall now checks locally supported
   values, competing claims and the connection between two sources.
   Linked results need both witnesses through final packing. The
   property matrix still withholds 35 supported answers per backend.
2. **Event time.** Recall checks event roles and date windows before
   certifying an interval. The [controls](m12-controls.md) caught an
   important cost. On 16 original histories the number of explicit
   day differences fell from 24 to one. The host should surface the
   unverified status instead of calculating dates from report order.
3. **Reader isolation and durable throughput.** The default SQLite
   store can lend three of four readers to long Recall snapshots.
   Context, Brief and Recall
   reuse the privacy validation snapshot for the response revision.
   [All Context calls](m12-service.md) completed in both builds.
   The [reader follow-up](m12-service.md#follow-up-test-of-the-reservation)
   did not reproduce the timeouts at either admission limit. Complete
   Recall service remains unreliable. A `busy` response is a service failure,
   never a statement about what the agent remembers.
   SQLite reuses prepared statements and avoids unnecessary receipt
   copies. There was no change to the commit
   boundary or synchronization mode. The nine-agent recovery run
   lost or duplicated none of 146,881 acknowledged writes across 50
   process kills. The many-agent throughput target remains open.
4. **Independent evaluation.** A separate author supplied four
   histories before implementation. The [first comparison](m12-independent.md)
   lists every miss. The new engine exposed evidence on one fewer
   negative probe, but complete primary evidence at ten fell from
   61/68 to 59/68. The matched score did not improve.

## Verification and release decision

The [scale and verification record](m12-scale.md) covers the disk-space
failure, clean rerun, CLI, fleet and archive tests. The locked workspace
rerun passed 982 tests. All five opt-in tests and code generation passed.
Each of the six archive conditions scored 44/44 through 100k memories.
Each regular trace run passed 7,238 checks and skipped 61. The legacy
extraction replay lacked 20 required recordings. Network namespace,
block-level and physical power-loss tests still need a suitable host.

For the next review, keep negative probes and paired histories in
every experiment. Separate missing sources from selection failures,
measure whether a new event rule restores verified intervals without
inventing dates, and test incompatible claims against matched examples
that differ only in scope. Use another independently authored set to
judge generalization. For performance, trace reader hold time during
embedding alongside all failures and vector delays. Repeat durable
capacity and fault tests on the reference storage host before changing
commit concurrency. Keep the existing [host guidance](m10-m11-host.md)
in effect.
