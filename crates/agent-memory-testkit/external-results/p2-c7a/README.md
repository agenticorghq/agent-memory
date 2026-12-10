# P2 C7a: lexical indexing off the acknowledgement path (decision D1), PROVISIONAL

Shared 4-core VM (owner decision D2: no reference runner), bare `fdatasync` p50 about 0.10 ms.
`agent-memory-bench capacity --designs a` (design A, rate limits off, commit pool 64, release build,
15 s per cell), runs taken one after another in the same session, the data root on the VM disk.

| load | before (main 435e5b3), two runs | after (C7a), two runs | target |
| --- | ---: | ---: | ---: |
| 1 agent, 16 clients | 4,006 / 4,221 acks/s | 5,013 / 5,115 | 2,000: pass |
| 100 agents, 1 writer each | 2,747 / 3,007 acks/s | 3,421 / 3,602 | 10,000: short, about 2.8x |

p95 of the 100-agent cell: 49.2-51.7 ms before, 42.7-44.2 ms after.

An experiment before the build (the three FTS insert triggers dropped outright) gave 5,241 and
3,825: the queue keeps nearly all of that gain (one small row in `memory_lex_pending` instead of an
FTS5 segment per commit).

**Recall cost of the queue.** Lexical search on a 5,000-memory store, release build, 50 searches:
5.73 ms with nothing queued, 6.76 ms with 1,000 memories queued (the scan's limit), so at most about
1 ms more when the pipeline is behind.

**What remains.** About 38 WAL frames per ack less the FTS pages: the memory row and its 17
indexes, `memory_events`, `ops_log` and `pipeline_jobs`, plus one `fsync` per commit for an agent
with one writer. The 100-agent target needs the reference runner's NVMe and cores to judge; on this
VM the bench's own 100 client threads keep the load near 20.
