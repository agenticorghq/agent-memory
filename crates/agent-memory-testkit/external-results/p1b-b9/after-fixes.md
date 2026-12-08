# P1b capacity after the three engine fixes (PROVISIONAL, shared 4-core VM)

Same bench as B9 (`bench capacity --designs a --pool 64`, design A, rate limits off, release build,
15 s per cell; raw table in `capacity-after-fixes.md`). The VM is shared with other builders: the
1-minute load was **1.49 at the start** of the table run (waited about 8 minutes for it to fall from
4.6), and rose to 21 during it (the bench's own 100 client threads plus neighbours). The disk is the
same virtual disk (bare `fdatasync` p50 0.17 ms). Targets are for the 8-core NVMe reference runner.

## Fixes (one commit each)

1. `backpressure::admit` and the post-write meta read `Store::pending_memories`, an in-memory counter
   per store (SQLite: tallied inside the write transaction, applied when `COMMIT` succeeds, savepoint
   rollbacks undo it; counted from the real query on open; reconciled from it every 30 s by the
   housekeeping thread). Chosen over a TTL cache because the thresholds stay exact (a cache lets
   about 400 acks through at 2,000 acks/s per 200 ms) and the change is contained in the store's
   write transaction. `pipeline_depth` stays the exact query for status and workers. The
   post-write meta also ran `pipeline_depth` on every request, not only `admit`; both use the counter.
2. mmap slots are held until the holder has been idle 30 s (`mmap_hold`); `Store::tune` applies the
   new `mmap_size` to idle readers in place instead of closing them. `mmap_stores` stays 32 (mmap is
   page-cache address space, not heap, so no memory budget change is needed).
3. The registry record is cached in the manager's open entry; `EpochBackend` advances an epoch
   around `create`, `archive`, `detach`, `attach` and every record-changing `RegistryChange`;
   5 s TTL as a bound for changes made behind the manager.

## Before and after

| load | before (B9 run 1, load 1.19) | after (load 1.49) | target |
| --- | ---: | ---: | ---: |
| 1 agent, 16 clients | 352 acks/s (p50 40.97 ms, p95 93.11) | **3,508** (p50 4.13, p95 8.41) | 2,000: **pass** |
| 100 agents, 1 writer each | 367 acks/s (p50 324 ms, p95 458) | **3,026** (p50 27.3, p95 76.1) | 10,000: short, 3.3x |

Repeat runs of the 100-agent cell: 2,734 (under `time -v`, load about 30 from neighbours) and
1,862 (under `strace -f`). Zero busy, zero failed. CPU per ack fell from 6.6 ms to about 0.95 ms
(`time -v`: user 23.4 s, system 15.6 s for 41,000 acks; 1.18 M voluntary context switches, 29 per
ack against 200 before).

## Next bottleneck (100 agents)

Not a lock any more. gdb samples of the 100-agent cell (6 samples, all threads): the commit-pool
threads are in `fsync` under `pagerWalFrames` (218 samples of about 500 client-side), the lanes wait
on the commit (`Condvar::wait` 470), and `sqlite3Malloc` mutex contention is down to 55 samples (was
about 1,000 of the sampled stacks in B9). `strace -c -f` shows **194,000 `pwrite64` for 5,100 `fsync`
and 30,000 `fcntl` over a 6 s window**: about 38 WAL frames written per commit, i.e. each `remember`
dirties about 38 pages (the row, its FTS and trigram index pages, the outbox, ops log, jobs) and
SQLite writes each frame with its own `pwrite`. System time is 40 % of the CPU. So the remaining cost
is write amplification per acknowledgement in the schema (about 150 KB of WAL per ack) plus one
`fsync` per commit on a shared virtual disk, not engine code that a contained change removes.
Reducing it means fewer index pages touched at intake (deferring lexical indexing to the pipeline
stage, a schema and ingestion decision), which I did not attempt; durability is untouched.

CPU was not fully saturated (about 56 % of 4 cores in `time -v`, with neighbours using the rest), so
the 4-core VM alone does not explain the whole gap; the reference runner's cores and NVMe will move
this cell, but I cannot say by how much from here.

## A1b-5 capacity items (provisional)

- One agent at least 2,000 acks/s: **passes** on this VM (3,508).
- 100 agents at least 10,000 acks/s: **not met** on this VM (3,026); the next bottleneck is above.
