# M17 · Memory use during reads and secure deletion

[Architecture](m17-architecture.md) · [Storage contract](../../agent-memory-storage.md)

## Connections and resident memory

The store manager's SQLite mapping limit applies **per connection**.
During a diagnostic run on an indexed 100k store, Linux
`/proc/<pid>/smaps` showed five simultaneous 64 MiB mappings of
`memory.db` in M16. One sample had 89,280 KiB of resident mapped
database pages. Some of those pages mapped the same underlying data.
Summing resident pages across the mappings overstates the number of
distinct physical pages. The process high-water budget still counts
those mappings. This run overlapped compilation and has no timing
weight in the service results.

[The default](../../../crates/agent-memory-core/src/runtime/store_manager.rs)
is now 16 MiB per hot connection. This cuts the mapping ceiling from
320 MiB to 80 MiB for four ordinary readers and a writer on one store.
It leaves the connection counts, explicit tuning, cache sizes and
global reader budget alone. These ceilings cover mapped file regions.
They cannot independently bound the process, its model, index or
SQLite scratch memory.

## Why the first two erasure experiments were rejected

We used synthetic records and the SQLite 3.54.1 library from the
locked build. The erasure requirement includes removing residual
content from the live database and its WAL. Another untracked copy
would defeat that requirement.

* A 94,433,280-byte database in WAL mode with FULL sync and a 4 MiB
  cache reached 106,400 KiB peak RSS with `temp_store=MEMORY`.
  File-backed scratch reached 11,664 KiB. Both passed integrity
  checks. The usual Linux open used `O_TMPFILE`. When the test injected
  `ENOSPC` at that open and `EIO` at the fallback unlink, the bundled
  Unix VFS continued writing a named 0600 file. Vacuum, checkpoint
  and integrity check all succeeded. The 94,433,280-byte copy was
  still present. A successful preliminary open cannot exclude this
  later failure.
* In a second probe we enabled incremental auto-vacuum before creating
  any tables, set 512-byte pages, enabled secure deletion and loaded
  130 rows. After deleting 30 marked rows, incremental vacuum and
  WAL truncation, the 26,624-byte database still contained the marker
  for row 93. Full vacuum and truncation produced a 22,528-byte
  database containing none of the markers.

## Shipped behavior

[The writer](../../../crates/agent-memory-store-sqlite/src/store.rs)
explicitly enables `secure_delete` before migration. The bundled
library default was off. Secure cleanup retains snapshot removal,
FTS optimization, full in-memory vacuum and a checked WAL truncation.
Both ordinary compaction and secure cleanup use the same writer
serialization and checkpoint gate.

For databases at least 8 MiB, [compaction](../../../crates/agent-memory-store-sqlite/src/store/vacuum.rs)
asks SQLite to release clean pages from the writer and idle readers
and temporarily removes their mappings. It restores idle readers'
limits immediately and the writer's after vacuum, including the
failure path. Readers in use keep their snapshot. An idle reader
whose settings cannot be restored is closed. A failed writer restore
marks the mapping for reapplication when the writer is checked out.
The operation never changes the process temporary directory or drops
the writer's temporary tables.

The regression test holds a live reader across a newer write, forces
a failed vacuum on a read-only writer and checks a temporary table
and mapping limits. It then checkpoints a marker into the file,
confirms its presence, deletes it, runs cleanup, checks for residual
bytes and an empty WAL, and runs an integrity check.

```sh
cargo test --release --locked -p agent-memory-store-sqlite --lib store::vacuum
```

The memory cost of rebuilding the entire database remains proportional
to its size. A larger archive can still exceed the process budget even
with every idle page released. A future file-backed solution must fail
before its first data write if it cannot guarantee anonymous scratch.
The tests above cover application-level erasure on SQLite files. They
cannot establish physical media sanitization.

## What exceeded 512 MiB

On the 100k vector archive the benchmark process reported a peak
of 748,864 KiB (731.3 MiB), down from 814,104 KiB (795.0 MiB) on
M16. This includes the workload generator and embedded server.
The [separate daemon](m17-service.md) peaked at 374.4 MiB during
scheduled traffic. The archive result still fails the memory gate.

An observer read the benchmark's Linux process status approximately
every 250 ms throughout the 2,013-second run. The table shows MiB
relative to the sample with the highest resident set. Thirteen of
8,012 samples exceeded the limit. The largest observed value differs
from the benchmark peak by 200 KiB. These are separate kernel
measurements, both well above budget.

| Seconds from peak | Resident | Anonymous | File-backed |
| ---: | ---: | ---: | ---: |
| −6.03 | 342.1 | 316.1 | 26.1 |
| −2.51 | 498.0 | 483.6 | 14.4 |
| −1.51 | 698.6 | 684.2 | 14.4 |
| 0.00 | 731.5 | 716.4 | 15.1 |
| +1.00 | 336.0 | 321.2 | 14.9 |

During the rise, anonymous memory grew by 400.3 MiB while mapped
file residency decreased. The database file measured 400.8 MiB
at maximum combined file size. The size and timing of the increase
are consistent with full in-memory vacuum. Process samples do not
identify the owner of every allocation. Eliminating all 15.1 MiB
of mapped pages at that point would still leave over 716 MiB of
anonymous memory. Further lowering the mapping limit alone cannot
close this gap.
