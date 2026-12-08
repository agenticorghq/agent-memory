# P1a implementation plan: network access, credentials and the rest of live memory

Status: **done** (2026-12-08): every package is merged, A13 (the exit) at `cc91c11`, and round 20
closed it out (round 19 recorded every package but A13 merged while A13 was in flight). Planned in round 17; round 18: access by credential only, so A7
is withdrawn and its admin keys and audit fold into A1, and recall plans to a deadline, A14 and
A1a-9. Built by Sonnet builders in separate git worktrees (§5); reviewed and merged by the
coordinator. **No paid LLM runs**: every check below is deterministic or measures the engine itself.

| Package | State (round 19) |
| --- | --- |
| A1 credentials in `registry.db`, admin keys, the audit | Merged (`8622f57`, with the audit-1 fix of finding 1) |
| A2 background runtime | Merged (`1fa9fde`) |
| A3 fleet store manager, background migrator | Merged (`624ffbd`; the eviction race fix at `1470dbb`) |
| A4 durable-commit design B, LazyFS, the decision bench | Merged (`eca76c1`); design A stays the default (provisional, D2) |
| A5 model download | Merged (`eca76c1`) |
| A6 enrollment, `login`, self-approval, keyring cache | Merged (`83da412`) |
| A7 | Withdrawn (round 18) |
| A8 host tokens, revocation, `tls rotate` | Merged (`83da412`) |
| A9 notes and watchpoints | Merged (`1fa9fde`) |
| A10 `forget --subject`, `maintain`, purge, outbox, `status`, shutdown | Merged (`1fa9fde`) |
| A11 the admin management API | Merged: `agent delete` at `83da412`, the rest (export, upload, import, detach, attach, `agent move`) at `0764b02` |
| A12 bench corpora, the pending E1 gates | Merged (`1470dbb`); A1a-8 and A1a-3's NQ part met |
| A13 through the server, budgets, A1a-9, crash loop, dogfood | Merged (`cc91c11`): A1a-9 met on the shared VM (`vector_late` at most 0.4 %), provisional until D2; closeout in round 20 |
| A14 deadline-driven recall, the query cap | Merged (`1fa9fde`; the timing harness and experiment flags at `4d79676`) |

What the builders found and the specs now say is in [REVIEW round 19](../REVIEW.md#round-19-2026-12-08-specs-in-line-with-p1a-as-built);
the audit run beside them is [audit 1](audit-1.md).

## 1. Goal and exit

The team's own agents use `agent-memory` daily on their machines, including from sandboxes over TLS
(the dogfood exit). Scope and acceptance as in [plan §4](../agent-memory-implementation-plan.md#4-phases),
amended through round 18 (round 17: `setup --harness` and I-15 moved to P1b, `forget --subject`
added; round 18: no polkit check and no Secret Service, the owner-key self-approval, the recall
deadline and the sandbox latency gate A1a-9).

| Id | Exit criterion | Work packages |
| --- | --- | --- |
| A1a-1 (rest) | The plan tests of the P1a hot queries not covered in E1; concurrent note sessions | A9, A10 |
| A1a-4 | S7 P1a subset through the server; budgets at 10k and 100k ([architecture §8](../agent-memory-architecture.md#8-performance-budgets)); `remember` end to end within [server and CLI §11](../agent-memory-server-and-cli.md#11-budgets) over the Unix socket and loopback TLS | A2, A13 |
| A1a-5 | Export → upload → import memory ↔ embedded identical; `agent move` between two servers keeps the agent id; the identity file works after the `server` update | A11 |
| A1a-6 | 50 kill-9 cycles during a multi-agent write loop, every acknowledged write present once; the LazyFS power-loss suite with negative controls passes with each durable-commit design, with the WAL-creation, reopen-after-eviction, `wal_checkpoint(TRUNCATE)` and `journal_size_limit` cases | A4, A13 |
| A1a-7 | SC-6, SC-8, SC-9, SC-13; AC-3, AC-6 to AC-14, AC-16, AC-17 (AC-10: admin by credential only; AC-11 with the `0600` file, TPM P2, no Secret Service); I-5 with token renewal, I-7 to I-10; `context` byte-identical; S10 P1a subset; S4 again through the server | A1, A5, A6, A8, A10, A13 |
| A1a-8 | S3 binary-code recall@50 ≥ 0.95 at 100k on real embeddings, on the pinned bench corpus | A12 |
| A1a-9 | `recall` end to end from a sandbox (round 18, RC-72): the light CLI in its own network namespace and in a rootless container, fresh process, `tls://` to a server on the same host, 500 calls per query-length class at 10k and 100k: p95 ≤ 99 ms in every class, `vector_late` in ≤ 5 % of calls per class; 1M reported | A14, A13 |
| A1a-3 (pending part) | The frequent-term shape within 1 point NDCG@10 of the unwindowed shape on the pinned BEIR NQ subset | A12 |
| Dogfood | Daily use by the team's agents, Unix socket and TLS (sandboxes) | A13 |

## 2. As-built baseline

What exists on `main` and `eval-first-build` (E0, E1, E2, I1, I2; I3 in progress) and in the P0
worktree, and what each package starts from.

| Area | Exists | P1a adds |
| --- | --- | --- |
| Engine operations | `remember`, `forget` (refs; retract, purge, agent-wide), `capture` (episodes), `revise`, `rule add\|retract\|list`, `get`, `list`, `check`, `recall`, `about`, `relations`, `context`, `agent create\|list\|show`, the worker protocol; route table in `agent-memory-core/src/dispatch/route.rs` | `note …`, `watch …`, `status`, `maintain`, `forget --subject`, `agent delete\|export\|upload\|import\|detach\|attach`, `model …`, `tls rotate`, `admin key add` |
| Server layer (P0, merged) | `hello`, `schema`, `enroll start\|poll`, `whoami`, `logout`, `token issue\|list\|revoke`, `device list\|revoke`, `enrollment list\|approve\|deny`, `admin key list\|revoke` in `agent-memory-server/src/ops.rs`; the owner admin key from `agent-memoryd init` (kind `owner` since round 18); automatic enrollment over the Unix socket by the peer uid and `single_user`; credentials in a JSON snapshot (`auth.rs`, `server/auth.json`); one background pipeline thread (`pipeline.rs`); listeners, drain on shutdown (`conn.rs`, `daemon.rs`) | Credentials in `registry.db`; service admin keys and `admin key add`; the owner-key self-approval in place of the peer-uid approval; the keyring cache; host-token files; the pipeline worker pool and scheduler; graceful shutdown's lease release and checkpoints |
| Registry | `registry.db` v1 already holds `stores`, `devices`, `enrollments`, `admin_credentials`, `access_tokens`, `ui_sessions`, `auth_log`, `identity_index`, `source_index`, `rule_index`, `registry_log` (`migrations/sqlite/registry/0001_initial.sql`); the port has `store_by_agent`, `apply`, `stores` | `token`, `credential`, `enrollment` lookups and the credential `RegistryChange`s; registry v2 (`admin_credentials` kinds `owner`, `service`, `fido2`, a key required) |
| Store schema | v2 (`0001_initial`, `0002_episode_evidence`): `notes`, `note_deltas`, `watchpoints`, `memory_events`, `ops_log`, `tombstones`, `exposures` already exist | Nothing expected (§6) |
| Store manager and lanes | LRU of open handles (`runtime/store_manager.rs`, `max_open`), writer lanes with group commit and `busy` at the queue bound (`runtime/lanes.rs`), design A commit pool (`runtime/commit_pool.rs`), lazy readers per store (`store-sqlite/src/store.rs`), migrations on open (`store-sqlite/src/migrate.rs`, `servable_before` flag) | Readers pooled globally (`max_open / 2`), the page-cache split, the descriptor formula, a closer thread, idle close, prefetch, `malloc_trim`, the background migrator, design B |
| Idempotency | Per (credential, agent store), inside the lane (`dispatch/idempotency.rs`) | Real credentials from the server (renewal keeps the caller) |
| Embedder | Our ModernBERT port, the `pread` loader, the manifest verified on load, two pools (`agent-memory-embed`); model directory from configuration or `AGENT_MEMORY_MODEL_DIR`; `EmbedderState` `Loading \| Ready \| Unloaded \| Failed` (`core/src/ports.rs`) | Download on demand, the content-addressed cache, `model list\|install\|use\|gc`, `Downloading` state, unload after 15 minutes; the 32-token query cap (A14) |
| Recall | The generators run in parallel with the query embedding (E1); the per-store query-embedding cache | The deadline and its cut-off, `vector_late`, the late embedding filling the cache (A14) |
| Outbox | `received`, `encoded`, `appraised`, `linked`, `consolidated`, `status_changed`, `superseded`, `forgotten`, `rule_changed` written | `note_committed`, `entity_created`, `relation_added`, `stage_failed`, and every P1a change |
| Testkit | Trace runner (engine layer), conformance and plan suites, LongMemEval harness, S10 server-layer runner (P0) | S7 through the server, every P1a subset through the server, LazyFS harness, crash loop |
| Extraction (I2) | Worker loop and adapters in `agent-memory-extract`, validator and apply in core, recorded outputs | Not in P1a's scope; hosting the worker in `agent-memoryd` is owner decision D3 (§7) |

## 3. Work packages, in dependency order

Sizes are builder-days for one Sonnet builder, tests included.

### A1. Credentials in `registry.db`, admin keys and the audit (3 days)

- **Scope**: move P0's credential state (devices, enrollments, admin keys, access tokens, the audit
  log) from `server/auth.json` into the registry's tables, with a one-time import of an existing
  snapshot at start; every credential change and `auth_log` row in one registry transaction (`FULL`).
  **Admin by credential only** (round 18, from the withdrawn A7): service admin keys
  (`agent-memoryd init --service-admin <path>`, `admin key add --kind owner|service`, the key file
  `0600` in the AMKEY format), `admin key list` with kind and state, `admin key revoke` ending that
  key's tokens on the next call; every admin action written to `auth_log` with the credential id and
  kind (`owner`, `service`); `single_user` and `admin_presence` gone from the settings (an old
  config key is ignored with a line in the server log, never an error). Keys named `owner` that P0
  stored as kind `service` before round 18 are imported as `owner`.
- **Spec**: [access §6.5](../agent-memory-access.md#65-admin-credentials), [§6.7](../agent-memory-access.md#67-revocation-and-audit), [§9](../agent-memory-access.md#9-server-side-records), [storage §7.5](../agent-memory-storage.md#75-registry-ddl-registrydb), [storage §5](../agent-memory-storage.md#5-storage-port).
- **Code**: `agent-memory-core/src/storage.rs` (Registry trait), `agent-memory-store-sqlite/src/registry.rs`, `agent-memory-store-memory/src/lib.rs`, `agent-memory-server/src/auth.rs` (persistence behind the port).
- **Ports**: `Registry::token(&self, hash: &TokenHash) -> Result<Option<AccessToken>, StoreError>`,
  `Registry::credential(&self, id: &CredentialId) -> Result<Option<Credential>, StoreError>`,
  `Registry::enrollment(&self, code_hash: &CodeHash) -> Result<Option<Enrollment>, StoreError>`
  (as in storage §5), and `RegistryChange` variants for devices, enrollments, admin keys, tokens,
  agent-wide revocation and `auth_log` rows. **IDL**: none beyond round 18's (`ADMIN_KEY_KIND_OWNER`;
  the presence fields reserved), which P0 already compiles against.
- **Migrations**: registry v2 (round 18): rebuild the small `admin_credentials` table with kinds
  `owner`, `service`, `fido2` and `public_key NOT NULL` (copy, drop, rename in one transaction; v1
  rows of kind `polkit` or `unprotected` cannot exist, since P0 never wrote them, and are refused if
  found). Its number is assigned at merge (§5).
- **Tests**: conformance cases for the credential records on memory and SQLite; restart keeps every
  credential; the snapshot import is idempotent; tokens never appear in `ops_log`, logs or exports
  (part of AC-8); AC-10 (an agent token on an admin operation is `permission_denied`; an owner or
  service key proof gives a 5-minute admin token, never cached; a revoked key gives none), AC-13
  (each admin action audited with credential id and kind), AC-17 (key files `0600`, the one-shot
  recovery `agent-memoryd admin key add --kind owner`).
- **Risks**: a half-imported snapshot (import in one transaction, rename the file after).
- **Free verification**: local; the P0 snapshot format is a test fixture.

### A2. Background runtime and the rest of the live write path (3 days)

- **Scope**: a pipeline worker pool (round-robin by priority `100 + 800 · S`, `admin` and `person`
  sources +100), the embedding background thread fed in batches of 8-32, a scheduler for periodic
  work (the hourly purge of A10, idle close of A3, sleep-cycle slots for P1b's decay sweep), lease
  reclaim at start; back-pressure thresholds (pipeline backlog warnings and `busy` at 50,000 and
  100,000 pending), token-bucket rate limits per agent (20/s, burst 200), per session (10/s,
  burst 100) and for host capture (200 events/s); `meta.pending`; background transactions in 5 ms
  slices while foreground work waits.
- **Spec**: [ingestion §3.3](../agent-memory-ingestion.md#33-timings), [§3.5](../agent-memory-ingestion.md#35-back-pressure-and-rate-limits), [§5](../agent-memory-ingestion.md#5-job-queue-and-leases), [storage §7.3](../agent-memory-storage.md#73-writer-lanes-batching-and-group-commit), [server and CLI §3](../agent-memory-server-and-cli.md#3-process-model).
- **Code**: `agent-memory-core/src/runtime/` (new `scheduler.rs`, `ratelimit.rs`; `lanes.rs` slices),
  `agent-memory-core/src/pipeline/jobs.rs` (priorities), `agent-memory-server/src/pipeline.rs`
  (from one thread to the pool), `agent-memory-core/src/dispatch/reply.rs` (`meta.pending`).
- **Ports**: none. **IDL**: none (`busy`, `retry_after_ms`, `pipeline_backlog`, `pending` exist).
- **Tests**: S7 P1a subset through the server (stage timings at nominal load, foreground acks under
  background batches, coalescing while leased, `busy` thresholds, per-session limits); unit tests of
  the token buckets on the virtual clock.
- **Risks**: starvation between agents (round-robin test with one flooding agent).
- **Free verification**: in process on the virtual clock.

### A3. The store manager for a fleet, and the background migrator (3 days)

- **Scope**: readers pooled globally (`max_open / 2`, kept with the most recently used stores),
  the fixed page-cache split (readers 1.5 MiB, writers 256 KiB), the parsed-schema share of the RSS
  budget, the descriptor formula with deferred closes and a check against `RLIMIT_NOFILE` at start,
  mmap for the 32 most recently used stores, a closer thread for eviction and idle close (10 minutes,
  `wal_checkpoint(TRUNCATE)`), prefetch of the schema and FTS structure on open, `malloc_trim` after
  evictions; the background migrator that applies `servable_before` steps to stores at low priority
  and serves them on their old schema meanwhile.
- **Spec**: [storage §7.2](../agent-memory-storage.md#72-store-manager-open-handles-pools-idle-close), [§13](../agent-memory-storage.md#13-migrations-and-versioning).
- **Code**: `agent-memory-core/src/runtime/store_manager.rs` (closer thread, budgets),
  `agent-memory-store-sqlite/src/store.rs` and `lib.rs` (reader pool, cache sizes, prefetch),
  `agent-memory-store-sqlite/src/migrate.rs` (background steps), `agent-memory-platform` (`malloc_trim`,
  `RLIMIT_NOFILE`).
- **Ports**: `Store::migrate(&self, plan: &MigrationPlan) -> Result<MigrationReport, StoreError>` (as
  in storage §5). **IDL**: none.
- **Tests**: fleet smoke at 256 open of 2,000 small stores (descriptors and RSS within the formula;
  a store with queued writes or leased jobs is never evicted); a store two steps behind is served and
  then migrated in the background; plan tests unchanged.
- **Risks**: evicting a store with a commit in flight (the guard of storage §7.2 is a test case).
- **Free verification**: local; 2,000 small stores fit on the dev VM (the fleet bench proper is P1b's B9).

### A4. Durable-commit design B and the decision bench (3 days)

- **Scope**: lanes commit with `NORMAL` and hand the batch to a WAL-sync stage (Linux `files` with
  up to 64 `fdatasync`s in flight, or `syncfs` refused unless the data root is its own file system by
  `st_dev`; macOS `F_FULLFSYNC` rounds), `SQLITE_FCNTL_PERSIST_WAL`, a directory fsync per new WAL
  inode, the `(st_dev, st_ino)` check of the stage's descriptor; acknowledgements released in commit
  order; idempotent replays wait for durability. Then the decision bench: B becomes the default only
  with ≥ 25 % more acks/s within the ack budget, or 25 % lower ack p95 at the same load, in the
  100-agent case, with no loss in the one-agent case.
- **Spec**: [storage §7.3](../agent-memory-storage.md#73-writer-lanes-batching-and-group-commit), [§7.1](../agent-memory-storage.md#71-files-and-pragmas), [evaluation §5](../agent-memory-evaluation.md#5-performance-benchmarks).
- **Code**: `agent-memory-store-sqlite/src/` (new `walsync.rs`, `write.rs` commit split),
  `agent-memory-core/src/runtime/lanes.rs`, `agent-memory-platform` (`fdatasync`, `syncfs`,
  `F_FULLFSYNC`, `fstat`), `agent-memory-testkit` (the LazyFS harness ported from spike S-7) and
  `apps/agent-memory-bench` (`bench durability`).
- **Ports**: `CommitStep` gains a variant for design B, `Synced { revision, wal: WalTicket }`, that
  the core's sync stage resolves before answering. **IDL**: none.
- **Tests**: the LazyFS suite with mandatory negative controls for A and B (A1a-6), the four
  metadata cases; the bench's report in the evaluation report.
- **Free verification**: needs Linux with `/dev/fuse`; the decision itself needs the reference
  runner (owner decision D2).
- **Risks**: an unsynced inode released as durable (the inode check and its test).

### A5. Model download on demand (3 days)

- **Scope**: the manifest pinned in the binary (exists), streaming download with range resumes,
  size and blake3 checked while streaming (an overrun refused at once), atomic install into
  `<data root>/models/<blake3>/` (`0400` files, `0500` directory), mirrors (`embedding.mirrors`,
  `AGENT_MEMORY_MODEL_MIRROR`), `download = auto | manual`, retries 5 s to 10 minutes; `model
  list|install|use|gc` with `--from <file>` (archive or directory); progress in `status` and
  `hello`, `meta.degraded: ["vector_downloading" | "vector_loading"]`, recall degrading to lexical +
  graph after `vector_wait_ms`; unload after 15 minutes without embedding work, reload ≤ 1 s; our
  `LICENSE` and `NOTICE` listed by `model list`. The Apple Silicon `accelerate` measurement waits
  for owner decision D1.
- **Spec**: [server and CLI §9.3](../agent-memory-server-and-cli.md#93-download-on-demand-pinned-by-hash), [§9.4](../agent-memory-server-and-cli.md#94-model-upgrades-and-re-embedding), [§6.3](../agent-memory-server-and-cli.md#63-idle-behaviour-and-shutdown), [interfaces §8.18](../agent-memory-interfaces.md#818-models-maintenance-search-and-status).
- **Code**: `agent-memory-embed/src/download.rs` and `cache.rs` (feature `download`), the server's
  `model` operations and loader thread in `agent-memory-server`. HTTP: the workspace's pinned
  `ureq` with `rustls` + `ring` (already in `Cargo.toml` for `agent-memory-extract`); a budget note
  for its use in `agent-memory-embed`; never in the light CLI (its closure test stays).
- **Ports**: `EmbedderState` gains `Downloading { done: u64, total: u64 }` and `Missing`
  (`core/src/ports.rs`). **IDL**: none (`ModelInfo` has state and byte counts).
- **Tests**: SC-9 against a local HTTP fixture server (an injected mid-stream failure resumes; a
  corrupted byte or a size overrun installs nothing; a mirror serving other bytes is refused;
  `--from` works offline; `download = "manual"` makes no connection, checked in a network
  namespace); degraded recall until ready.
- **Free verification**: the real 220 MB download once by hand from Hugging Face (free); CI uses the
  local fixture server.
- **Risks**: proxies and CDN redirects (`huggingface.co` and its CDN host both allowed).

### A6. Enrollment, `login`, the owner-key self-approval and the keyring token cache (2.5 days)

- **Scope**: device-code enrollment approved by the admin over TLS (expiry, single use, lockout
  after five wrong codes); **automatic enrollment by the CLI's self-approval** (round 18): when the
  person running `agent-memory init` holds the owner admin key, the CLI runs `enroll start`, then
  `enrollment approve` with an admin token from the key, then `enroll poll`, on one connection,
  audited as `enroll_auto`; the server's peer-uid approval of P0 is removed (the peer uid stays a
  hygiene check on the Unix socket and approves nothing); `agent-memory login` on a second machine
  and the `wrong_server` check;
  the kernel `@u` keyring token cache with a timeout equal to the token's remaining lifetime,
  `EKEYEXPIRED` triggering a renewal, falling back to the `$XDG_RUNTIME_DIR` file (P0) on `EPERM`
  (Docker's default seccomp) or `EDQUOT`, and to no cache without `XDG_RUNTIME_DIR`.
- **Spec**: [access §6.3](../agent-memory-access.md#63-enrollment), [§6.4](../agent-memory-access.md#64-handshake-and-access-tokens), [§5](../agent-memory-access.md#5-commands-init-whoami-login-logout).
- **Code**: `agent-memory-platform/src/keyring.rs` (`add_key`, `keyctl`: allow-listed `unsafe` in
  the platform crate), `agent-memory-cli` (`login`, the cache order), `agent-memory-server` (lockout).
- **Ports / IDL**: none.
- **Tests**: AC-3, AC-5 (self-approval with the owner key; without a readable admin key the request
  waits for an admin, over the Unix socket too), AC-6, AC-16 (Docker with the default seccomp
  profile for the `EPERM` path).
- **Risks**: keyring quotas on shared hosts (the fallback is the test).
- **Free verification**: local and in Docker.

### A7. Withdrawn (round 18)

The polkit password check, its action file and root step, the `admin_presence` opt-in, the
`PR_SET_DUMPABLE` rule and the presence self-checks are dropped by the owner (AM-ADR-77): admin is
whoever holds an admin key. Service admin keys and the audit moved to A1; the D-Bus client is no
longer needed in P1a (nor in P1b: the Secret Service is dropped too). The id stays unused so that
the other package ids keep their meaning.

### A8. Host tokens, revocation and `tls rotate` (1.5 days)

- **Scope**: `token issue` for hosts with `ttl_s ≤ 86,400` (P0) completed with `AGENT_MEMORY_TOKEN`
  and `AGENT_MEMORY_TOKEN_FILE` (rotation picked up on the next call), revocation effective on the
  next call (device, token, agent-wide on `agent delete`), `logout` deleting the local key and
  tokens; `tls rotate` promoting the next key and returning the pins.
- **Spec**: [access §6.6](../agent-memory-access.md#66-tokens-for-sandboxed-agents), [§6.7](../agent-memory-access.md#67-revocation-and-audit), [server and CLI §4.3](../agent-memory-server-and-cli.md#43-tls).
- **Code**: `agent-memory-server` (`ops.rs`, `identity.rs`), `agent-memory-cli`.
- **Ports / IDL**: none.
- **Tests**: AC-8, AC-12, AC-14, AC-4's rotation part, SC-12's second pin, SC-13 (a sandbox that
  denies the private directory reaches the TLS listener with an injected token only), I-5 with a
  token renewal.
- **Free verification**: local, two processes on one machine.

### A9. Working memory: notes and watchpoints (3 days)

- **Scope**: `note get|set|append|clear|commit` with per-session deltas, `if_etag` conflicts per
  section, `notes_max_tokens`; committed agent notes in `context`'s pinned NOTES (fenced) and the
  etag; `watch add|list|done`, firing on `touched` values or spotted entities in `context`, `recall`
  and `about` (REMINDERS, at most 5), one-shot completion; `note_committed` events.
- **Spec**: [interfaces §8.10](../agent-memory-interfaces.md#810-notes-and-watchpoints), [recall §9](../agent-memory-recall.md#9-context-and-identity-delivery), [§14](../agent-memory-recall.md#14-watchpoints-and-anchors), [ingestion §14](../agent-memory-ingestion.md#14-direct-write-semantics).
- **Code**: `agent-memory-core/src/write/notes.rs`, `write/watch.rs`, `read/context.rs`,
  `read/recall/pack.rs` (REMINDERS), `dispatch/route.rs`; both stores (`notes.rs` modules).
- **Ports**: `ReadTxn::notes(&self, scope: NoteScope, session: SessionRid) -> Result<Vec<Note>, StoreError>`,
  `ReadTxn::watchpoints(&self, active_only: bool) -> Result<Vec<Watchpoint>, StoreError>`,
  `WriteTxn::put_note_delta(&mut self, d: &NoteDelta) -> Result<(), StoreError>`,
  `WriteTxn::commit_notes(&mut self, scope: NoteScope, session: SessionRid, now: Millis) -> Result<NoteCommitReport, StoreError>`,
  `WriteTxn::put_watchpoint(&mut self, w: &NewWatchpoint) -> Result<WatchRid, StoreError>`,
  `WriteTxn::finish_watchpoint(&mut self, w: WatchRid, now: Millis) -> Result<bool, StoreError>`
  (all as in storage §5). **IDL**: none.
- **Tests**: concurrent note sessions (A1a-1); I-10 (byte-identical `context` and etag with notes);
  conformance cases; a small new trace for notes and watchpoints in the S7 or S11 P1a set (generated,
  validator green).
- **Risks**: the etag changing on a session's own uncommitted delta (deltas are outside the pinned
  text).
- **Free verification**: in process; the trace runs on both backends.

### A10. Remaining operations: `forget --subject`, `maintain`, the hourly purge, the outbox, `status`, graceful shutdown (3 days)

- **Scope**: `forget --subject` (retract or purge every memory whose subject is the entity);
  `maintain check|reindex|vacuum|purge|backup|requeue` with `--agent` or `--all`; the hourly purge
  (idempotency keys and stored responses after 24 h, events after 30 days, `mentions.current` of
  expired time-bounded memories); every P1a change written to `memory_events` (`note_committed`,
  `entity_created`, `relation_added`, `stage_failed`, ...); `status` for an agent (store, pipeline
  depth, degraded capabilities) and for the admin (open stores, model progress, warnings such as
  `pipeline_backlog`; no presence warnings since round 18); graceful shutdown completed: in-flight writes first within 5 s, job
  leases released, every open store checkpointed (`TRUNCATE`).
- **Spec**: [interfaces §8.6](../agent-memory-interfaces.md#86-forget), [§8.18](../agent-memory-interfaces.md#818-models-maintenance-search-and-status), [§10](../agent-memory-interfaces.md#10-event-stream), [ingestion §12](../agent-memory-ingestion.md#12-maintenance-and-sleep-cycles), [storage §12](../agent-memory-storage.md#12-agent-lifecycle-operations), [server and CLI §6.3](../agent-memory-server-and-cli.md#63-idle-behaviour-and-shutdown).
- **Code**: `agent-memory-core/src/write/forget.rs`, new `write/maintain.rs`, `read/status.rs`,
  event writes where the changes happen; the server's shutdown path.
- **Ports** (round 17, storage §5): `Store::check`, `Store::backup_into`, `Store::vacuum`,
  `Store::checkpoint`, `WriteTxn::rebuild_derived`, `WriteTxn::purge_expired`,
  `ReadTxn::events_since(&self, seq: EventSeq, limit: u32)`. **IDL**: none.
- **Tests**: SC-8 (graceful shutdown under load: no acknowledged write lost, leases released, stores
  checkpointed); an outbox completeness test (every P1a operation produces its events, in order:
  I-12's outbox half for P1a's events, whose stream half is P3b's A3-2); `maintain check` on a corrupted copy;
  `reindex` equals a fresh build.
- **Free verification**: local; corrupted copies made by the test.

### A11. The admin management API: delete, export and import, detach and attach, move (4 days)

- **Scope**: `agent delete` (archive: drain the lane, close, move to `trash/`, registry `archived`,
  every credential revoked; `--purge`), `agent export` (the streamed `agent-memory-export/1`, in the
  order of storage §14, footer hash), `agent upload` (chunked, resumable by offset) and `agent
  import` (header and footer verified, batches of 1,000 with a resumable checkpoint, `skip |
  overwrite | fail`, redaction re-run, derived indexes rebuilt, vectors imported only for a matching
  space), `agent detach|attach`, and the client-side `agent move` (export, upload, import on the target
  with the same agent id, archive here, the new `server` block for identity files).
- **Spec**: [interfaces §8.16](../agent-memory-interfaces.md#816-admin-management-api), [storage §12](../agent-memory-storage.md#12-agent-lifecycle-operations), [§14](../agent-memory-storage.md#14-export-and-import), [access §7](../agent-memory-access.md#7-admin-management-api).
- **Code**: `agent-memory-core/src/write/agents.rs`, new `export.rs` and `import.rs`; both stores;
  `agent-memory-server` (streaming responses, upload sessions); `agent-memory-cli` (`agent move`).
- **Ports**: `ReadTxn::export(&self, opts: &ExportOpts, sink: &mut dyn RecordSink) -> Result<ExportStats, StoreError>`,
  `WriteTxn::import(&mut self, r: &ExportRecord, policy: ConflictPolicy) -> Result<ImportEffect, StoreError>`
  (storage §5); `Backend::detach`, `Backend::attach` (round 17, storage §5). **IDL**: none.
- **Tests**: A1a-5 (memory ↔ SQLite round trip identical, by the deterministic order); AC-14's
  `agent delete` part; an archived agent answers `not_found`; import refuses a bad footer and resumes
  after a kill; `agent move` between two servers in one test.
- **Risks**: export of a large store holding a read transaction too long (export in pages by rid).
- **Free verification**: two servers on one machine.

### A12. Bench corpora and the pending E1 gates (1.5 days)

- **Scope**: scripts that rebuild the pinned 100k (and 1M) real-embedding scale set from S-6's
  pinned Simple English Wikipedia revision with the pinned model, and the pinned BEIR NQ subset
  (100k passages with every judged one); cached on the bench runner, never committed; then A1a-8 and
  A1a-3's NQ gate.
- **Spec**: [evaluation §4](../agent-memory-evaluation.md#4-deterministic-quality-suites), [§5](../agent-memory-evaluation.md#5-performance-benchmarks).
- **Code**: `crates/agent-memory-testkit/tools/` (corpus scripts), `apps/agent-memory-bench`.
- **Free verification**: public datasets; embedding 100k sentences takes about 15 minutes on four
  cores (1M about 1.8 h), no API.
- **Risks**: dataset revisions moving (pinned revisions and sha256).

### A13. Through the server, budgets, the sandbox latency bench, crash loop and the dogfood exit (3.5 days)

- **Scope**: every P1a subset again through the server (S1-S5, S11 at the server layer; S4 again for
  A1a-7), S7 and S10 P1a subsets through the server (S10 line 33's end-state count passes once the
  token steps run); I-7 to I-10; budgets at 10k and 100k; the kill-9 crash loop (50 cycles, many
  agents); **the end-to-end sandbox latency bench** (A1a-9, round 18): `bench recall-e2e` runs the
  light CLI in its own network namespace (a veth pair) and in a rootless container, a fresh process
  per call over `tls://` to a server on the same host, 500 calls per query-length class (≤ 8, 16,
  32, 64, 128 and 512 tokens), cache-cold and cache-warm, at 10k and 100k (1M reported), one client
  and 4 sandboxes at once; it reports p50 / p95 / p99, the server's share, the network hop and the
  `vector_late` rate, and re-sets `recall.fusion_reserve_ms` from the measured fusion time; the
  dogfood rollout: `agent-memoryd init` (the owner admin key, no root step), identity files
  committed in the team's repositories, sandboxes over TLS with injected tokens, a short runbook.
- **Spec**: [evaluation §4.1](../agent-memory-evaluation.md#41-suite-subsets-by-phase), [architecture §8](../agent-memory-architecture.md#8-performance-budgets), [plan §6](../agent-memory-implementation-plan.md#6-test-plan-summary).
- **Code**: `agent-memory-testkit` (server layer for every trace), `apps/agent-memory-bench`.
- **Tests**: A1a-4, A1a-6's crash part, A1a-7, A1a-9; the dogfood exit is a week of daily use with
  the issues triaged.
- **Free verification**: budgets measured on the dev VM are provisional until the reference runner
  (D2); network namespaces and rootless containers run on the dev VM.

### A14. Deadline-driven recall and the query cap (2 days)

- **Scope** (round 18, RC-72): recall's deadline `D` (`recall.deadline_ms`, default 80 ms, or
  `RequestMeta.deadline_ms`) and its cut-off `D − recall.fusion_reserve_ms` (15 ms); at the cut-off
  the pipeline fuses the generators that are done and leaves out a vector branch still running, with
  `meta.degraded: ["vector_late"]`; rules, lexical and graph are never cut (recall waits for them,
  which is the 1M case); V stops at the cut-off, the query embedding finishes and fills the per-store
  cache unless more than 4 wait on the query pool; the graph's second wave uses whatever V has; the
  query embedded from its first 32 tokens (`recall.query_embed_max_tokens`), the cache keyed by the
  truncated token ids; an explicit `deadline_ms` whose L or G is not done answers
  `deadline_exceeded`.
- **Spec**: [recall §3.5](../agent-memory-recall.md#35-deadline-driven-recall), [architecture §8](../agent-memory-architecture.md#8-performance-budgets), [§12](../agent-memory-architecture.md#12-configuration), [interfaces §3.2](../agent-memory-interfaces.md#32-response).
- **Code**: `agent-memory-core/src/read/recall/` (the orchestration and the cut-off; not `pack.rs`,
  which is A9's), `agent-memory-embed` (truncation to the cap, the query pool's queue bound),
  `agent-memory-core/src/config.rs` (the `[recall]` keys).
- **Ports**: `Embedder::embed_query` takes the cap and returns a handle that can be awaited with a
  timeout (the work goes on after the wait gives up). **IDL**: the `vector_late` word in
  `ResponseMeta.degraded`'s closed list (a comment; round 18, done).
- **Tests**: on the virtual clock with a fake embedder of fixed latency: in time → V fused; late →
  `vector_late`, the cache filled afterwards and the next identical query fused with V; a slow
  lexical generator is waited for; `deadline_ms` of 30 ms with a slow L answers `deadline_exceeded`;
  a 600-token query is embedded from 32 tokens and searched lexically on all of them; rules are
  never dropped. The retrieval suites (S3 P1a subset, E2 LongMemEval retrieval, local models only)
  run with the cap and report any loss against the uncut query.
- **Risks**: a vector branch late on most calls of a slow machine (the 5 % gate of A1a-9 catches it;
  the remedies are `ort` or a lower cap, owner's choice).
- **Free verification**: in process; the bench on the dev VM.

## 4. Order and dependencies

```
A1 ──┬─ A6 ── A8 ─┐
     └─ A11 ──────┤
A2 ──┬─ A10 ──────┤
     └────────────┼─ A13 (exit)
A3 ── A4 ─────────┤
A5 ───────────────┤
A9 ───────────────┤
A12 ──────────────┤
A14 ──────────────┘
```

A1 and A2 come first (credentials and the background runtime are what the rest stands on). A3, A5,
A9, A12 and A14 need nothing from them and start at once. A7 is withdrawn (round 18).

## 5. Parallelism: worktrees and shared files

Shared files and the rule for each:

| Shared file | Rule |
| --- | --- |
| `Cargo.toml`, `Cargo.lock` | Only A5 adds a dependency use (`ureq` in `agent-memory-embed`, already pinned). Any other addition goes through the coordinator first; builders rebase on it |
| `agent-memory-core/src/dispatch/route.rs` | Append-only, one line per operation, kept in catalogue order; conflicts resolve by taking both sides |
| `agent-memory-core/src/storage.rs` (the port) and both stores | Each package adds its methods in its own block with a `// P1a-Ax` comment, and its implementations in a new module per package (`store-sqlite/src/notes.rs`, `export.rs`, ...), never by editing another package's module; every new port method gets its conformance case in the same commit |
| `migrations/` | One registry migration (A1's registry v2, round 18); its number is assigned at merge time by the coordinator (the next free number after `main`, which I3 may advance), never in the worktree. No store migration is expected |
| `agent-memory-server/src/ops.rs` | Access packages (A1, A6, A8) only; other server operations go in new modules (`model.rs`, `admin_api.rs`) |
| `agent-memory-core/src/read/recall/` | A14 owns the orchestration (start, cut-off, fusion inputs); A9 adds REMINDERS in `pack.rs` only |
| Fixtures | Traces are generated by their tool; a builder adding steps regenerates and runs `validate.py` before pushing |

Suggested split for three Sonnet builders (two: merge tracks 2 and 3):

| Builder | Track | Packages, in order | Crates mostly touched |
| --- | --- | --- | --- |
| 1 | Access and admin API | A1 → A6 → A8 → A11 (3 + 2.5 + 1.5 + 4 = 11 days) | `agent-memory-server`, `agent-memory-cli`, `agent-memory-platform`, the registry in both stores; for A11 `core/src/write/agents.rs`, `export.rs`, `import.rs` |
| 2 | Engine | A2 → A9 → A10 → A14 (3 + 3 + 3 + 2 = 11 days) | `agent-memory-core` (runtime, write, read, recall), the stores' new modules, `agent-memory-testkit` |
| 3 | Storage and model | A3 → A4 → A5 → A12 (3 + 3 + 3 + 1.5 = 10.5 days) | `agent-memory-store-sqlite` (store, migrate, walsync), `core/src/runtime/store_manager.rs`, `agent-memory-embed`, the bench |

Round 18 re-split: A7 is gone, so track 1 takes A11 (the admin management API, mostly server and
credentials) from track 2, and track 2 takes the new A14 (recall). In all about 36 builder-days (35
before: A7's 3 days withdrawn; A1 +1, A6 +0.5, A13 +0.5 and A14 +2 added). A13 (3.5 days) is done
last by whichever builder finishes first, with the coordinator. A14 and A5 both touch
`agent-memory-embed`: A14 owns the query path (cap, queue bound), A5 the download and cache. Hot spot: builders 2 and
3 both touch `agent-memory-core/src/runtime/`: builder 3 owns `store_manager.rs` and the commit path
of `lanes.rs`; builder 2 owns `scheduler.rs`, `ratelimit.rs` and the slicing in `lanes.rs`, and
merges after builder 3's A3.

## 6. Store migrations

No store migration expected: schema v1 already holds every table P1a writes (`notes`,
`note_deltas`, `watchpoints`, `memory_events`, `tombstones`). The registry gets one (round 18, A1):
v2 rebuilds `admin_credentials` for the kinds `owner`, `service` and `fido2` with a required key
([storage §7.5](../agent-memory-storage.md#75-registry-ddl-registrydb)). Anything new
follows [storage §13](../agent-memory-storage.md#13-migrations-and-versioning): a new table, never
`ADD COLUMN` on a large table, `servable_before = true`, its number assigned at merge.

## 7. Open owner decisions

| # | Decision | Recommendation |
| --- | --- | --- |
| D1 | **macOS in P1a.** The login-Keychain keystore and the macOS budgets depend on spike S-5's macOS half, which the owner paused, and the `accelerate` measurement needs Apple Silicon | Ship P1a Linux-first: macOS uses the `0600` file keystore with the documented risk until the owner resumes S-5's macOS half; measure `accelerate` when a Mac is available. The dogfood exit is on Linux |
| D2 | **The reference runner.** Fsync-bound budgets (A1a-4), the design B decision (A4), the LazyFS and block-level tests, and P1b's fleet bench need an 8-core Linux machine with NVMe and `/dev/fuse` | Provide one (a dedicated box or a cloud VM with local NVMe) before the P1a exit; until then numbers from the shared VM are reported as provisional, and design A stays the default |
| D3 | **Extraction while dogfooding.** I2 built the extraction worker, but hosting it in `agent-memoryd` (P2's `agent-memoryd worker`) would spend tokens on every conversation, and paid runs are off | Keep `extractor = "none"` in P1a; wire `agent-memoryd worker` with the owner's key only when the owner turns paid usage back on (a small package, about 1 day) |
| D4 | **Dogfood from the P0 exit.** Single-user machines over the Unix socket work after P0 | Start dogfooding on single-user Linux machines at the P0 exit (local socket, P0's automatic enrollment); keep the P1a exit for sandboxes over TLS. Earlier use finds the real problems sooner |
| D5 | ~~The polkit action needs one root step~~ | **Resolved (round 18, owner): no polkit check at all.** Admin is whoever holds an admin key (the owner key file from `init`, or a host's service key); every admin action is audited with the credential id; FIDO2 stays an optional later hardening (P2 or later). Nothing to install as root (AM-ADR-77) |
