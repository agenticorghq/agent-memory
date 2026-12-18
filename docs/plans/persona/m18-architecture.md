# M18 · Bounded erasure memory, low-latency Recall/Capture, durable capacity, and evidence recovery

[Starting measurements](m17-results.md) · [Plan and release criteria](m18-plan.md) · [Handoff](../../../START_HERE.md)

M17 cleared warm daemon memory (`383.4 MiB`), achieved `0/44` unsupported
returns on fresh histories, and improved disclosed Recall to `1,813/1,936`.
Three release blockers remain open:

1. **100k vector secure-cleanup memory**: peak RSS reached `731.3 MiB`
   (`342.1 MiB` baseline + `400.3 MiB` anonymous RAM spike during `VACUUM`
   on a `400.8 MiB` database) against a `512 MiB` ceiling.
2. **Latency and durable capacity**: under scheduled arrivals, Short Recall
   was `25.32 / 60.91 ms` (p50 / p99), Long Recall was `36.03 / 88.43 ms`
   (targets `< 25 / < 75 ms`), Capture p99 rose to `31.50 / 25.32 ms`
   (target `< 15 ms`, including a reproducible stall on consecutive Captures
   at Trial 2 indices 199 and 200), and 100-agent durable capacity stayed at
   `2,555 acks/s` against `10,000 acks/s`.
3. **Fresh-history Recall**: M17 scored `158/176` (`89.8%`, `18` false
   abstentions, `0/44` unsupported returns) against the `>= 173/176` target.

M18 addresses all three blockers without weakening durability, erasure
privacy, abstention guardrails, token budgets, deadlines, or the Rust-only
runtime policy.

## Track 1 · Bounded-memory anonymous-scratch secure deletion

### Root cause

`SqliteStore` sets `PRAGMA temp_store = MEMORY` so ordinary writer and reader
operations never create named temporary files on disk. During `VACUUM` on a
100k vector store (`~400 MiB`), SQLite materializes a full temporary database
copy in RAM, pushing RSS to `731.3 MiB`. Switching `temp_store = FILE` on
bundled SQLite 3.54.1's default Unix VFS is unsafe because `unixOpen` falls
back to named `etilqs_*` files and ignores `unlink()` failure before writes.
Changing `temp_store` on the main writer connection also drops `temp.keep`,
and `VACUUM INTO '/proc/self/fd/N'` fails with `ELOOP` under `O_NOFOLLOW`.

### Architecture

1. **Platform anonymous scratch (`crates/agent-memory-platform/src/sys.rs`)**:
   Add `pub fn open_anonymous_temp(dir: &Path) -> io::Result<std::fs::File>`
   re-exported from `agent-memory-platform`.
   * On Linux, open `dir` with `O_RDONLY | O_DIRECTORY | O_CLOEXEC` and
     attempt `openat(dir_fd, ".", O_TMPFILE | O_EXCL | O_RDWR | O_CLOEXEC, 0o600)`.
     Verify via `fstat(fd)` that the inode is a regular file with
     `st_nlink == 0` and mode `0600` before returning.
   * Only when the kernel/filesystem rejects `O_TMPFILE` with
     `EOPNOTSUPP`, `EINVAL`, `EISDIR`, or `ENOSYS` (never on `ENOSPC`,
     `EACCES`, `EIO`, or `EMFILE`), fall back to creating a unique random
     name via `openat(dir_fd, name, O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC | O_NOFOLLOW, 0o600)`
     with zero bytes written, calling mandatory `unlinkat(dir_fd, name, 0)`,
     and verifying `fstat(fd)` (`S_ISREG`, `st_nlink == 0`, `mode == 0600`).
     If unlink or verification fails, close the descriptor and return an
     error before byte 0 is ever written.
   * On macOS, use the same `openat(O_CREAT | O_EXCL | O_NOFOLLOW, 0600)` +
     mandatory `unlinkat` + `fstat(st_nlink == 0)` protocol.

2. **Dependency-clean hook injection (`crates/agent-memory-store-sqlite/src/lib.rs`)**:
   `agent-memory-store-sqlite` cannot depend on `agent-memory-platform`
   because `agent-memory-platform` links `ring`, which `engineering.rs`
   forbids in the store closure. Following `PrefetchHook` and `SyncfsHook`,
   add `pub struct AnonTempHook(pub Arc<dyn Fn(&Path) -> io::Result<std::fs::File> + Send + Sync>)`
   to `SqliteConfig`, wired from `agent-memory-server`, `agent-memory-testkit`,
   and `agent-memory-bench`. When `None` (standalone `SqliteStore::open`),
   provide a built-in safe Unix fallback (`OpenOptions::create_new(true).mode(0o600)`
   + mandatory `remove_file` + `file.metadata()?.nlink() == 0`).

3. **Fail-closed scoped VFS (`crates/agent-memory-store-sqlite/src/store/anon_vfs.rs`)**:
   Add one tightly scoped file (~200 lines) listed in `.github/unsafe.allow`
   with `#![deny(unsafe_code)]` on `agent-memory-store-sqlite` and a
   `// SAFETY:` comment on every `unsafe` block.
   * Register `"am_anon_temp"` wrapping the default SQLite VFS once (`OnceLock`)
     using existing `rusqlite::ffi` (`libsqlite3-sys`, zero `Cargo.lock` changes).
   * Non-temp files (`main`, `-wal`, `-shm`) forward directly to the parent VFS.
   * Any temporary or delete-on-close open (`zName` null/empty, or flags
     including `SQLITE_OPEN_DELETEONCLOSE | SQLITE_OPEN_TEMP_DB | SQLITE_OPEN_TEMP_JOURNAL | SQLITE_OPEN_TRANSIENT_DB | SQLITE_OPEN_SUBJOURNAL`)
     zeroes `pFile.pMethods` first, reads a thread-local `ACTIVE_SCRATCH`
     guard (failing closed with `SQLITE_CANTOPEN` if absent or if the opener
     returns `Err`), and backs I/O via `FileExt::read_at`/`write_at`.
   * Map `ErrorKind::StorageFull` (and raw `ENOSPC`) to `SQLITE_FULL` so
     SQLite rolls back `VACUUM` cleanly. `xClose` truncates `set_len(0)`
     before closing the descriptor.

4. **Dedicated maintenance connection (`crates/agent-memory-store-sqlite/src/store/vacuum.rs`)**:
   * In `compact(&self, c, op)`, check `PRAGMA main.query_only` on `c` first
     so read-only guards fail immediately without touching the database.
   * For large databases (`>= 8 MiB`), hold `self.admin.read()` under the
     existing `checkpoint_gate` and `WriterSlot`; release idle reader caches
     and `c`'s cache/mmap.
   * Arm `ACTIVE_SCRATCH` for `self.path.parent()`, open a short-lived
     maintenance connection `m` via `Connection::open_with_flags_and_vfs` on
     `"am_anon_temp"` with `busy_timeout = 5000`, `trusted_schema = OFF`,
     `secure_delete = ON`, `synchronous` matching `self.cfg.durability`,
     `mmap_size = 0`, `cache_size = -4096` (4 MiB cap), `temp_store = FILE`,
     `persist_wal`, and `create_vocab`.
   * Execute `VACUUM` on `m`, close `m`, drop the guard, and restore `c`'s
     `mmap_size` (preserving `c`'s `temp.keep`, `temp_store = MEMORY`, active
     reader snapshots, WAL truncation, zero residual bytes, and crash
     recovery).

## Track 2 · Latency and 100-agent durable capacity

### 2A · Faster local Granite-R2 query encoding (`crates/agent-memory-embed`)

Profiling on Apple M2 ARM64 (`recall_branch_timing`, `n = 10,000`) shows
encoder execution accounts for `85–92%` of Recall latency:

| Query length | Embed alone (p50 / p95) | Recall total (p50 / p95) | `emb_run` | `lexical` | `v_search` | `fuse+pack` | Late |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `<= 8` tokens | 30.2 / 41.4 ms | 34.9 / 42.2 ms | 29.1 / 36.4 ms | 1.4 ms | 4.1 ms | 1.2 ms | 0.0% |
| `16` tokens | 40.8 / 51.7 ms | 51.4 / 75.1 ms | 44.8 / 68.5 ms | 2.4 ms | 4.6 ms | 1.4 ms | 3.3% |
| `32` tokens | 72.3 / 161.5 ms | 78.7 / 82.7 ms | 72.1 / 140.4 ms | 4.5 ms | 4.1 ms | 1.3 ms | 43.3% |

Inspection of `model.safetensors` and `granite.rs` / `granite/short.rs`
identifies four compounding costs:

1. **Unnecessary 2x weight expansion**: all 12 encoder layers on disk are
   `BF16` (`56.64 MB`), yet `Granite::load` widens them to `113.28 MB` F32
   even though the lower 16 bits of every weight are identically zero.
2. **Row-major strided loads and x86-only gating**: `short.rs` is disabled
   on ARM64 (`#[cfg(target_arch = "x86_64")]`), reads `N` strided row
   pointers (`k = 1536` -> `6 KiB` stride), dispatches Rayon 60 times per
   query, allocates ~250 Candle tensors per query, splits `Wi` into two
   separate passes, and computes unused `Q[1..s]` rows on the `cls_only`
   final layer.
3. **Redundant tokenization**: `vector.rs` calls `query_cut` and then
   `embed`, tokenizing the same short query twice when `query_prefix` is
   empty and `ids.len() <= cap`.
4. **Query-pool oversubscription**: `QueryPool(2)` runs two concurrent
   queries into a 2-thread `GraniteEmbedder::query_pool`, interleaving
   Rayon work across both queries and doubling tail latency under load.

**Design**:

* Enable `pulp` (already locked at `0.22.3`, `#![forbid(unsafe_code)]`) on
  all targets in `agent-memory-embed/Cargo.toml` (keeping `x86-v4` on
  `x86_64`).
* Pre-pack linear weights once at load into contiguous `[outputs / 16, depth, 16]`
  native BF16 (`u16`, exact lossless representation of the BF16 checkpoint,
  accumulated in `f32`), dropping the duplicate Candle weight tensors. This
  cuts resident encoder weights by `~57 MiB` and halves DRAM bandwidth per
  query while preserving `cosine >= 0.999` against PyTorch f32 and
  `> 0.99999` query-vs-document agreement.
* Implement output-vectorized `pulp` microkernels (AVX-512, AVX2, ARM64
  NEON, and portable scalar fallback) over `[tokens, depth] x [outputs/16, depth, 16]`
  with zero `X`/`Y` packing, 100% SIMD lane utilization for every token
  count `1..=34` (including `s = 1` on `cls_only`), fused `Wi` (`act`,
  `gate`, SiLU/GeLU), and flat reusable `Vec<f32>` scratch buffers across
  all 12 layers.
* Keep `QueryPool` parallelism clean (avoiding nested Rayon contention across
  concurrent queries on 2-CPU workers) and verify against live scheduled
  arrivals.

### 2B · Capture p99 and Trial 2 consecutive-Capture stall

Code audit reveals two concrete writer-lane contention sources during
mixed `Recall + Context + Capture` arrivals:

1. **Three empty background write transactions per Capture**: every
   `Capture` calls `bg.notify(agent)`, waking `pipeline::worker_round`,
   which unconditionally opens three separate write transactions
   (`index_pending`, `forget_person::claim`, `pipeline::claim`). Because
   `SqliteWriteTxn::commit_revision` advances `knowledge_clock` on every
   commit, each empty round dirties WAL pages and locks the writer slot even
   when `pending_lex == 0` and no claimable stage/forget jobs exist.
2. **Unsliced 1-second `side_effects::apply`**: every `1,000 ms`,
   `maintain.rs` submits all buffered read exposures and `Recalled` events
   in a single unsliced `Priority::SideEffect` transaction instead of
   yielding via `submit_sliced` when foreground writes arrive.

**Design**:

* Verify exact phase times (queue wait, writer acquisition, transaction,
  commit/sync, reply) on frozen M17 in Linux Docker using `tools/m17/arrivals.py`
  Trial 2 before finalizing edits.
* Gate empty `index_pending`, `forget_person`, and `pipeline::claim` rounds
  on a cheap read/pre-check before opening a write transaction.
* Slice `side_effects::apply` via `Lanes::submit_sliced` so foreground
  Captures wait at most one `<= 5 ms` slice, preserving full durability,
  idempotency, and acknowledgement semantics.

### 2C · 100-agent durable capacity (`Design A`)

Baseline on macOS APFS (`bare fdatasync p50 4.11 ms / p95 5.04 ms`, 5s,
pool 64) reaches `2,627 acks/s` (1 agent, 16 clients) and `1,905 acks/s`
(100 agents, 1 writer each). A Linux Docker probe of 100 concurrent files
doing `pwrite + fdatasync` measured `11,276 ops/s` for growing files vs
`18,096 ops/s` (`+60%`) for pre-allocated overwrites.

Bottlenecks in the `Design A` hot path:

1. `StoreManager::promote` scans all open stores under a global mutex on
   every hit for the 68 non-mmap stores.
2. Global `Lanes::stats` mutex and unnecessary `CommitPool` thread hops
   when a lane runner is already waiting exclusively for its own commit.
3. Uncached `PRAGMA synchronous` and `PRAGMA user_version` in every
   `SqliteWriteTxn::begin`, plus double savepoints (`lanes.rs` +
   `idempotency.rs`) for single-operation non-dry-run batches.
4. `Ctx::set_input` encodes protobuf and hashes blake3 even when
   `idempotency_key` is empty; `remember::handle` re-decodes `RememberOutput`
   even when `Render::Text` is not requested; `epochs::current` queries
   SQLite on every write.
5. Extending `-wal` files from 0 bytes forces filesystem metadata sync
   serialization across 100 concurrent writers.

**Design**:

* Add an O(1) earliest-evictable timestamp check in `StoreManager::promote`
  and atomic `LaneStats`.
* Cache `synchronous` mode and `user_version` on `WriterSlot` (invalidated
  on schema/tuning change).
* Elide inner savepoint in `idempotency.rs` when `!dry_run`, and elide outer
  lane savepoint for single-op batches (falling back to transaction rollback
  on error).
* Compute `input_hash` lazily only when `idempotency_key` is non-empty, and
  skip `RememberOutput::decode` unless `ctx.render_text()`.
* Execute single-batch `Design A` `COMMIT` directly on the waiting runner
  thread (avoiding two context switches per write through `CommitPool` when
  100 independent agent threads are already concurrent), while keeping
  `CommitPool` intact for async callers and passing all pool tests.
* Evaluate safe WAL chunking (`SQLITE_FCNTL_CHUNK_SIZE`) preserving
  `synchronous = FULL`, `journal_size_limit`, and all crash/power-loss
  invariants.

## Track 3 · Recover supported Recall answers without false positives

Surveying all 48 disclosed histories (`12` groups, `2,112` checkpoints) and
M17's `18` fresh-history misses isolates **five general linguistic
mechanisms** inside existing decision routes. First-stage retrieval,
candidate counts, learned thresholds, and packing budgets remain untouched.

1. **Storage and routine place facts (`decision/place.rs`)**:
   * Expand storage verb recognition beyond `keep/store/stash` to general
     placement/residence-of-object verbs (`put/leave/hang/stand/return/set/tuck/place/live/stay/go`)
     and locatives (`beneath/onto/into/next to`), excluding provenance verbs
     (`buy/make/sell/order`).
   * Support modal/subject question forms (`Where should/can/will I/we/someone
     look for/find/get/pick up ...`, `Where are/do <item> go ...`).
   * Replace rigid exact token equality on items with head-noun + modifier
     compatibility (allowing container wrappers such as `roll of`, `set of`,
     availability synonyms `spare/extra/backup/replacement`, and optional
     descriptive modifiers while rejecting different heads or conflicting
     modifiers).

2. **Two-hop linked records and handoffs (`decision/linked.rs`, `linked/handoff.rs`)**:
   * Allow `"how"` as a coordinated second-hop question with strict
     method/channel witness (`through/via/using/by/on <NP>`), and `"one"` as
     an anaphoric reference.
   * Extend `handoff::Question::parse` beyond `"Who does <Owner> <verb> ... to"`
     to subject-`who` and `which desk/crew/team` handoff queries (`Who took
     over...`, `Who is approving...`, `Which desk handles...`).
   * Resolve antecedent objects before trailing prepositional adjuncts,
     accept `re-` verbal prefixes (`paint`/`repaint`), support nested
     single-clause two-hop queries (`Where does the person X put in charge of
     Y store it?`), and `what <noun> does that person keep`.

3. **Incompatible reports (`decision/reports.rs`, `reports/{attributed,quantity,alternatives}.rs`)**:
   * Include `"form"` and `"slip"` in `document()` attribution markers.
   * Expand `alternatives::opposite` with general state/presence antonyms
     (`present`/`miss`, `instal`/`absent`, `instal`/`miss`, `fit`/`absent`,
     `intact`/`torn`/`damag`/`snap`, `lock`/`unlock`/`open`).
   * Recognize comma-fronted yes/no questions and `"had"` in `attributed.rs`.
   * Support unitless scalar readings after `"of"` / `"as"` in `quantity.rs`
     and scalar-facet `asks_quantity` queries (`What was X's final score...`).

4. **Chronology (`chronology.rs`, `chronology/{request,pair,source,roles}.rs`, `decision/plan.rs`)**:
   * Recognize `"what is/was the <noun> order of ..."` in `order_noun_prefix`
     and `"sequence"` / `"give me the elapsed days"` in `Plan::compile`.
   * Allow bare infinitives after `did` in `coordinate_subject` alongside
     `-ing` participles.
   * Expand trailing activity frame nouns beyond `work/job/project/repair` to
     `trial/test/run/session/effort/process/challenge`.
   * Propagate shared head noun phrases in modifier coordination
     (`draft and final <NP>`).
   * Map `"lay"|"laid"` -> `"instal"` in `source::action`; allow one-way
     query `"decid"` to match concrete decision verbs
     (`approv|reject|choos|select|pick`); strip polite prefixes (`do you
     remember`) in `window_request`; recognize general verbs after
     `did <Actor>` before prepositions.

5. **Competing-context ambiguity (`decision/reports.rs::competing`)**:
   * `competing()` currently computes `aligned = topic.intersection(&words).count()`
     using raw `topic`, which still contains the interrogative class noun
     (e.g., `"room"`) and generic scheduling verbs (e.g., `"book"`), even
     though `qualifiers()` and `same_qualifiers()` already strip them. This
     inflates one candidate's score by `+2` over a rival phrased with a
     different venue noun (`"lounge"`) and verb (`"arranged"`), tripping
     `n - m > 1`.
   * Align candidates on qualifier-normalized terms (excluding the class noun
     and generic venue/scheduling verbs from the score gap) while keeping
     every rival-separation and compatibility guard intact.

## Invariants and disproof criteria

* **File size and safety**: every `.rs` file in `crates/` and `apps/` stays
  `<= 800` lines; `Cargo.lock` stays frozen (zero new crates); `unsafe` stays
  restricted to `.github/unsafe.allow` (`popcount.rs`, `sys.rs`, and the new
  `anon_vfs.rs`) with `// SAFETY:` on every `unsafe` block; `engineering.rs`
  passes `9/9`.
* **No silent regressions**: any Track 3 change that produces even one
  unsupported return, weakens `evidence_matrix` (`< 1,887/1,920`), breaks
  `m13-wording.rs` (`< 108/108`), or regresses a disclosed history is fixed
  or reverted before freeze.
* **No benchmark leakage**: `docs/plans/persona/m18-independent/scenes.rs`
  (pinned at commit `04caba3`) is never opened or queried until M18 binaries
  are frozen, and is scored once with the first result retained.
