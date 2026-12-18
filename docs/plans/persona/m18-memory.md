# M18 · Memory use during reads and secure deletion

[Results](m18-results.md) · [Architecture](m18-architecture.md) ·
[Storage contract](../../agent-memory-storage.md)

**The 100k vector archive memory blocker is resolved.** Peak RSS on the
full 100k vector archive dropped from `736.9 MiB` (M17) to **`297.5 MiB`**
(M18) — **`-439.4 MiB` (`-59.6%`)** and `214.5 MiB` below the `512 MiB`
budget — with `0` residual temporary files and full `secure_delete = ON`
+ `synchronous = FULL` durability.

## Anonymous unlinked VFS and dedicated maintenance `VACUUM`

M17 kept `temp_store = MEMORY` for `VACUUM` because SQLite's default Unix
VFS falls back to a named `0600` file if `O_TMPFILE` or unlink fails,
which could leave a full unlinked copy of deleted memories on disk. On a
100k vector store (~`400 MiB`), that in-memory image added `~400 MiB` of
anonymous RSS during the final cleanup cycle (`731.3–736.9 MiB` peak).

M18 eliminates that spike without relaxing erasure guarantees:

1. **[`anon_vfs.rs`](../../../crates/agent-memory-store-sqlite/src/store/anon_vfs.rs)**
   registers a thin delegating SQLite VFS (`am_anon_unix`, wrapped around
   the default Unix VFS; allow-listed in `.github/unsafe.allow` with
   `// SAFETY:` invariants on every `unsafe` block). On any temporary file
   open (`SQLITE_OPEN_TEMP_DB`, `TEMP_JOURNAL`, `TRANSIENT_DB`,
   `SUBJOURNAL`, `MAIN_JOURNAL` with `DELETEONCLOSE`), it:
   - Opens an anonymous unlinked descriptor via `O_TMPFILE` on Linux
     (or `O_CREAT | O_EXCL | O_RDWR | O_NOFOLLOW` `0600` followed
     immediately by `unlink()` on macOS/fallback).
   - Verifies `fstat(fd).st_nlink == 0` **before returning byte 0** to
     SQLite.
   - Fails closed (`SQLITE_CANTOPEN` / `SQLITE_IOERR`) on open, unlink,
     `fstat`, non-zero `nlink`, or `ENOSPC` errors — never falling back to
     a named file and never silently degrading to `temp_store = MEMORY`.
2. **[`vacuum.rs`](../../../crates/agent-memory-store-sqlite/src/store/vacuum.rs)**
   runs `VACUUM` on a dedicated short-lived maintenance connection opened
   with `am_anon_unix`, `PRAGMA temp_store = FILE`, `PRAGMA mmap_size = 0`,
   `PRAGMA cache_size = -4096`, `PRAGMA secure_delete = ON`, and
   `PRAGMA synchronous = FULL`. While holding the writer gate (preserving
   the writer's `TEMP` tables and restoring all idle-reader mappings on
   both success and failure), it drains dirty pages, runs `VACUUM` in
   bounded RAM, checkpoints/truncates the WAL, and closes the maintenance
   connection so the kernel immediately reclaims all unlinked scratch
   blocks.

## Paired Linux archive peak memory (1k / 10k / 100k)

Each cell ran in its own process inside the 2-vCPU Linux ARM64 container
(`sqlite --server`, polling `/proc/<pid>/status` every `100 ms`). All 12
runs passed `44/44` with `0` residual temp files in `/tmp`.

| Records | Vectors | M17 Peak RSS (RssAnon) | M18 Peak RSS (RssAnon) | Delta | Residual tmp |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1k | Off | 31.3 MiB (13.9) | 31.5 MiB (15.2) | +0.2 MiB | 0 |
| 10k | Off | 61.3 MiB (40.8) | 60.4 MiB (29.5) | −0.9 MiB | 0 |
| 100k | Off | 346.1 MiB (332.9) | **177.0 MiB** (144.3) | **−169.1 MiB (−48.9%)** | 0 |
| 1k | On | 286.7 MiB (251.0) | 287.5 MiB (233.7) | +0.8 MiB | 0 |
| 10k | On | 294.9 MiB (268.9) | 287.3 MiB (241.5) | −7.6 MiB | 0 |
| 100k | On | **736.9 MiB** (720.0) | **297.5 MiB** (270.1) | **−439.4 MiB (−59.6%)** | 0 |

From 1k to 100k vectors, M18's peak process RSS grew by only **`+10.0 MiB`**
(`287.5 → 297.5 MiB`) compared to **`+450.2 MiB`** on M17 (`286.7 → 736.9 MiB`).

## Fail-closed erasure and fault-injection tests

* `store::vacuum::tests::maintenance_preserves_temp_schema_mmap_and_reader_snapshots`
  verifies live reader snapshots across newer writes, preserved writer
  `TEMP` tables, mapping restoration on failure, zero residual marker
  bytes after deletion + cleanup, empty WAL, and `PRAGMA integrity_check`.
* `store::vacuum::tests::anonymous_vacuum_fails_closed_on_open_linked_mode_and_unguarded_errors`
  injects (1) open `ENOSPC` (`StorageFull`), (2) a faulty hook returning a
  linked file (`st_nlink == 1`), and (3) unguarded mid-vacuum errors; every
  case fails closed before writing scratch data, preserves the live DB and
  writer `TEMP` tables, and leaves zero named scratch files.
* A separate Linux `tmpfs` (`size=2m`) fault-injection check during Track 1
  development confirmed `VACUUM` fails closed with `DiskFull`, intact
  database integrity, and `0` residual files when scratch space is
  exhausted mid-copy.

As in M17, these checks verify application-level erasure across SQLite
files and anonymous kernel scratch descriptors; they do not claim
physical SSD wear-leveling sanitization.
