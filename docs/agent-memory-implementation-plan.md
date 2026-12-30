# agent-memory: implementation plan

Status: plan (revision of 2026-12-08, rounds 2 to 22, see [REVIEW.md](REVIEW.md#current-decisions); round 19: P0 done, P1a merged but for A13; round 20: P1a done; round 21: P1b's features complete; round 24: P1b done, P1 complete, the 100-agent capacity gate not met on the shared VM and the block-level test deferred (D2)).
It replaces the earlier code listings, which were neither complete nor correct
([REVIEW F-06](REVIEW.md#history-first-round-review)), with a crate layout, port signatures, phases
and acceptance tests. The build has started with phase E0 (eval-first order, §4; owner decision,
round 12).

## 1. Where the code lives

Decided (REVIEW Q1, AM-ADR-11): this repository, **`agenticorghq/agent-memory`**, Apache-2.0, with
its own Cargo workspace, CI and releases. agent-memory depends on no Agentic Org crate. The Agentic
Org side (port, adapter, catalogue rows, operator commands, hooks) lives in the Agentic Org
repository and follows its rules (§5).

## 2. Crate and module layout

```
agent-memory/
  Cargo.toml                       # workspace; exact-pinned [workspace.dependencies]; edition 2021
  deny.toml  .gitleaks.toml  .github/large-files.allow
  proto/agentmemory/v1/*.proto     # the single source of truth (interfaces §14)
  crates/
    agent-memory-proto/            # generated prost types, envelopes, frame codec, catalogue; AMP-JSON behind `json`
    agent-memory-codegen/          # tool, not shipped: protox → generated code, schemas, CLI tables
    agent-memory-core/             # engine (sync): model, read, write, pipeline, runtime, ports
    agent-memory-store-sqlite/     # embedded Backend: file per agent, registry, FTS5, trigram (no sqlite-vec)
                                   #   (agent-memory-store-turso later, once Turso meets the entry criteria)
    agent-memory-store-memory/     # Backend: in memory
    agent-memory-store-postgres/   # Backend: schema_per_agent | shared (feature, P4)
    agent-memory-embed/            # candle embedder: our ModernBERT port (f32), pread loader, tokenizer,
                                   # model manifest, verification, cache (not candle-transformers)
    agent-memory-extract/          # worker loop; extractor adapters; prompts
    agent-memory-server/           # listeners (Unix socket, TLS), auth (tokens, device and admin key proofs),
                                   # enrollment, lifecycle, model download, hook adapters, setup, admin, MCP
    agent-memory-http/             # HTTP/JSON API edge (feature `http`, P3b): axum, generated routes, SSE,
                                   # browser sessions; the only tokio user
    agent-memory-cli/              # light CLI library: identity files and resolution, credentials, frame client
                                   # over the Unix socket and TLS (rustls + ring), spool and replay, generated
                                   # tables (lexopt), help, primer; opt-level z
    agent-memory-platform/         # the only OS-conditional code (libc, Security.framework): peer creds, keystores
    agent-memory-testkit/          # conformance and plan suites, fakes, fixtures, goldens, suites S1-S11
  apps/
    agent-memory/                  # light CLI main.rs ≤ 50 lines
    agent-memoryd/                 # server main.rs ≤ 50 lines
    agent-memory-keys/             # P2 helper: TPM keystore (tss-esapi); FIDO2 admin keys (libfido2) later,
                                   #   optional; spawned only for admin commands and token renewals
    agent-memory-auth/             # later "signed builds" milestone only: Secure Enclave keys, Touch ID
    agent-memory-bench/            # evaluation harness
  migrations/{sqlite,postgres}/{store,registry}/NNNN_name.sql
  models/MANIFEST.toml             # model manifests (files, sizes, hashes, mirrors) compiled into agent-memoryd
```

### 2.1 `agent-memory-core` modules

```
src/engine.rs          Engine::open, Engine::handle (the dispatcher entry)
src/dispatch/          decode, limits, authorize (role, agent binding, content trust, act_as, fan-out), idempotency, route
src/runtime/           store_manager (LRU, idle close), lanes (writer lanes, group commit, side effects), caches,
                       codes (resident binary-code vector index, popcount scan), scheduler
src/model/             memory, node, source, enums (wire <-> int)
src/model/appraisal/   channels, calibration, combine (noisy-OR, caps), labels, tagging
src/model/activation.rs   base-level activation, Petrov approximation, tiers, tier_check_at
src/model/identity/    formation and evolution, gates, lineage weights, self_model rendering, drift budget, change feed
src/storage.rs         the storage port (storage §5)
src/ports.rs           Embedder, Clock, IdSource, Workspace
src/redact.rs  src/sanitize.rs
src/text/              name_key, fts_query, tokens (estimator), glob, trigram
src/read/              context, check, list, get, about, relations,
                       recall/{spotting, generators, spread, fusion, pack}
src/write/             intake, remember, capture, reflect, revise, forget, forget_person (pseudonymisation),
                       rules, identity_edit, notes, watch, trajectory, feedback, agents, sources, entities
src/pipeline/          encode, appraise, link, consolidate, jobs (row_version checks), control (pause and drain for the testkit)
src/ingest/            validate (V1-V18), apply, entities, worker_ops (claim, renew, submit, fail)
src/upkeep/            decay, replay, identity, purge, retention (opt-in), reindex, reembed,
                       consolidate_entities, anchors, epochs, forget_person jobs
src/render/            text, fence, sections, budget
src/utility.rs         Beta model, normalized ranking factor, transitions
```

Each operation module owns its logic and unit tests; no operation module imports another; shared
helpers live in `text/`, `model/`, `render/`. No file over 800 lines (1,000 hard cap).

### 2.2 Port signatures (core)

The storage port is in [storage §5](agent-memory-storage.md#5-storage-port). The others:

```rust
pub trait Embedder: Send + Sync {
    fn space(&self) -> &EmbeddingSpaceSpec;          // model, weights hash, dims, pooling, prefixes, max tokens
    fn max_batch(&self) -> usize;
    fn state(&self) -> EmbedderState;                 // Missing | Downloading{done, total} | Loading | Ready | Unloaded | Failed(reason)
    /// Unit-norm vectors of exactly `space().dims`; prefixes applied per purpose.
    fn embed(&self, purpose: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError>;
    /// P1a A14: the first `cap` tokens of a query and the cache key (blake3 of the cut token ids);
    /// the default cuts at whitespace words, a model with a tokenizer at tokens (recall §3.5).
    fn query_cut(&self, text: &str, cap: usize) -> QueryCut;
}
pub enum Purpose { Query, Document }

/// One clock for everything time-dependent: validity, stages, decay, and the server's token and
/// enrollment expiry (a token is valid while now < expires_at). The bench injects a VirtualClock.
pub trait Clock: Send + Sync { fn now_ms(&self) -> i64; }

/// Read-after-write control for tests and the bench only (feature `testkit`, never on the wire):
/// pause holds every stage job after intake; drain runs an agent's jobs until every memory is
/// consolidated (or the deadline passes) and reports what is still pending.
pub trait PipelineControl {
    fn pause(&self, agent: Option<&AgentId>);
    fn resume(&self, agent: Option<&AgentId>);
    fn drain(&self, agent: Option<&AgentId>, deadline: Instant) -> Result<DrainReport, DrainError>;
}

pub trait IdSource: Send + Sync {
    fn uuid_v7(&self, now_ms: i64) -> Uuid;
    fn token_128(&self) -> [u8; 16];
}

/// Workspace files for anchors, manifests, local sources and hook transcripts. The path
/// choke-point: beneath `root`, no `..`, no symlink escape, regular files only, bounded reads.
pub trait Workspace: Send + Sync {
    fn stat(&self, root: &WorkspaceRoot, rel: &RelPath) -> Result<FileStat, FsError>;
    fn read_bounded(&self, root: &WorkspaceRoot, rel: &RelPath, max: u64) -> Result<Vec<u8>, FsError>;
    fn walk(&self, root: &WorkspaceRoot, globs: &[Glob], limits: WalkLimits) -> Result<Vec<RelPath>, FsError>;
}
```

In `agent-memory-server` (access [§6](agent-memory-access.md#6-credentials)):

```rust
/// Verifies P-256 key proofs (TLS exporter or nonce) by device keys and admin keys (owner, service),
/// and issues, checks and revokes tokens. The only authority: no OS user, session or password check
/// (round 18); the Unix socket's peer uid is checked by the listener as hygiene, never here.
pub trait CredentialService: Send + Sync {
    fn verify_proof(&self, proof: &KeyProof, challenge: &Challenge) -> Result<Caller, AuthError>;
    fn issue(&self, caller: &Caller, ttl: Duration) -> Result<IssuedToken, AuthError>;
    fn check(&self, token: &str) -> Result<Caller, AuthError>;        // role, agent, credential
}

/// Fetches pinned model files (HTTPS with ranges); every byte is verified against the manifest.
pub trait ModelFetcher: Send + Sync {
    fn fetch(&self, url: &Url, range: Option<Range<u64>>, sink: &mut dyn Write) -> Result<u64, FetchError>;
}
```

In `agent-memory-cli` (keystores implemented in `agent-memory-platform`):

```rust
/// Non-exportable where the platform allows (TPM through the agent-memory-keys helper from P2;
/// Secure Enclave with signed builds later); `protection()` says which. Linux: the 0600 key file.
pub trait Keystore {
    fn protection(&self) -> KeyProtection;
    fn create(&self, label: &KeyLabel, user_presence: bool) -> Result<PublicKey, KeyError>;
    fn sign(&self, label: &KeyLabel, message: &[u8]) -> Result<Signature, KeyError>;
    fn delete(&self, label: &KeyLabel) -> Result<(), KeyError>;
}
/// Short-lived access tokens between CLI invocations (login-Keychain item, the kernel `@u`
/// keyring, or a 0600 file in the runtime directory); never admin tokens.
pub trait TokenCache {
    fn get(&self, key: &CacheKey) -> Option<CachedToken>;
    fn put(&self, key: &CacheKey, token: &CachedToken);
    fn remove(&self, key: &CacheKey);
}
```

In `agent-memory-extract`:

```rust
pub trait Extractor: Send + Sync {
    /// One job: extraction (episode-extraction/1), projection (projection/1) or reflection (reflection/1).
    fn run(&self, job: &JobInput, deadline: Instant) -> Result<JobPayload, ExtractError>;
    fn identity(&self) -> ExtractorId;                // { model, version } recorded on every memory
}
/// Fetches source text for projection jobs (workspace files for the built-in worker; the host's
/// documents for a host worker). agent-memory never stores the text.
pub trait SourceText: Send + Sync {
    fn chunk(&self, uri: &SourceUri, anchor: &Anchor, expected_hash: &Blake3) -> Result<String, FetchError>;
}
/// The worker is a client of the worker operations, never a side door into storage.
pub fn run_worker(client: &dyn WorkerClient, extractor: &dyn Extractor, text: &dyn SourceText,
                  opts: WorkerOpts) -> WorkerReport;
```

## 3. Engineering rules (adopted from the host repository)

- File size: production `.rs` ≤ 800 lines target, 1,000 hard cap, enforced by a ratchet test.
- `#![forbid(unsafe_code)]` in every crate except the files and crates below, each `unsafe` block
  with a `SAFETY:` comment and listed in `.github/unsafe.allow`. The owner allows documented
  `unsafe` for special cases only (round 14, AM-ADR-74): a crate that holds one such file uses
  `#![deny(unsafe_code)]` with `#[allow(unsafe_code)]` on that module alone. The engineering test
  fails on `unsafe` anywhere else and on any crate that relaxes `forbid` without a listed file:

| Where | Why |
| --- | --- |
| `agent-memory-platform` | libc calls: peer credentials (`SO_PEERCRED`, `SO_PEERPIDFD`), `O_NOFOLLOW` opens, `renameat2`, `flock`, `RLIMIT_NOFILE`, thread priority, kernel keyring (`add_key`, `keyctl`), `malloc_trim` after the model loads; Security.framework calls for login-Keychain generic-password items (no entitlements). TPM device access and FIDO2 are in the `agent-memory-keys` helper, through `tss-esapi` and the libfido2 binding |
| `apps/agent-memory-auth` (signed-builds milestone only) | Secure Enclave keys and LocalAuthentication through the Objective-C runtime |
| `agent-memory-core/src/runtime/codes/popcount.rs` | Runtime POPCNT for the code-index scan ([storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3)): on x86-64, `is_x86_feature_detected!("popcnt")` selects a scan compiled with `#[target_feature(enable = "popcnt")]`, otherwise a scalar fallback; aarch64 uses `count_ones` (its `cnt` instruction is baseline, no `unsafe`). The core is `deny(unsafe_code)` with `allow` on this module only |

- No `regex` in our code. The dependency exception, inside `agent-memory-embed` only, names
  `tokenizers`, `regex` (with `regex-automata`, `regex-syntax`, `aho-corasick`), `fancy-regex`,
  `zip` and `rand` (with `rand_distr`, `float8`): pulled by `tokenizers` and by `candle-core` 0.11.1
  itself (S-2). A closure test checks that no other crate depends on them. `candle` and `tokenizers`
  are pinned exactly; the reference-vector test and the token-id parity test against the Python
  tokenizer are mandatory, because `tokenizers`' `fancy-regex` feature is implicit.
- The model loader uses no `unsafe`: a `pread` loader (no `mmap`). Vector search's only `unsafe`
  is the call into the POPCNT scan after the CPU feature is detected (the allow-list row above);
  everything else in the scan is safe code. `candle`'s `QTensor::quantize` ignores a tensor's layout offset; we do not quantize,
  and never quantize views.
- One choke-point each for: dispatch, redaction, model-output validation, workspace paths, rendering
  (including the memory fence), authentication (credentials), text rewriting for
  pseudonymisation, and writes to an agent store (its lane).
- OS conditionals only in `agent-memory-platform` (a test greps for `cfg(target_os` elsewhere), plus
  the macOS-only `apps/agent-memory-auth` once signed builds are scheduled.
- Dependencies pinned exactly; `cargo deny` and `gitleaks` in CI (with the shipped rule for agent
  identity files); no build-time downloads; the only runtime download is the embedding model,
  pinned by hash in the binary and verified while streaming.
- No `tokio` outside `agent-memory-http`; no gRPC stack (`tonic`, `tonic-web`); no `clap`
  (`lexopt`); no `candle-transformers`; additions need a written budget note.
- Dependency-closure tests: no `org-*` crate anywhere; the light CLI has ≤ 25 linked crates and
  excludes SQLite and any other database, `candle`, `tokio`, `hyper`, `serde_json`, `aws-lc-rs`
  (22 to 30 ms of jitter-entropy seeding per process, S-1), OpenSSL, `zbus`, `dbus`/`libdbus-sys`,
  `tss-esapi` and any FIDO2 or HID library (S-5: those go to the `agent-memory-keys` helper); its TLS
  is `rustls` with `ring`; Agentic
  Org's adapter closure (via `agent-memory-proto` with default features) excludes the embedded
  database, `candle`, `tokio`.
- Generated code committed; a test regenerates and diffs; the protobuf compatibility gate and the
  IDL self-consistency test (I-14) run on every change.
- Clippy `-D warnings`, `cargo fmt`, workspace tests on every change; size and dependency-count
  report per build against [architecture §11](agent-memory-architecture.md#11-lightweight-and-local).

## 4. Phases

Sizing assumes one engineer with agents. **MVP = E0 + E1 + E2 + P0 + P1a + P1b, in that order**: a
standalone agent memory that agents use every day, built **eval-first** (owner decision, round 12,
AM-ADR-73): the engine and the evaluation harness come before the server, the CLI and the access
layers, so quality is measured early, in process, on the fixtures and on LongMemEval. Dogfooding
starts at the P1a exit. Every suite has a subset per phase
([evaluation §4.1](agent-memory-evaluation.md#41-suite-subsets-by-phase)); a phase exit gates only
its subset. The P1a subsets are gated in two steps: the engine's at the E1 exit, the server's and
the rest at the P1a exit.

### Spikes (results recorded in REVIEW)

| Id | When | Question | Decision rule |
| --- | --- | --- | --- |
| S-1 | **Closed** | Light CLI transport ([results](../spikes/cli-transport/RESULTS.md)) | AMP frame over the Unix socket and TCP + TLS 1.3 (`rustls` + `ring`) in one binary; not gRPC; no TLS resumption or 0-RTT now; budgets confirmed ([server and CLI §4.4](agent-memory-server-and-cli.md#44-light-cli-transport-decided-by-spike-s-1)) |
| S-2 | **Closed** | Embedding runtime ([results](../spikes/embed-candle/RESULTS.md)) | `candle` f32 with our ModernBERT port, `pread` loader, 2 + 1 threads; latency and throughput re-budgeted by the owner; `ort` is the owner-selectable alternative ([server and CLI §9.2](agent-memory-server-and-cli.md#92-runtime-decided-by-spike-s-2)) |
| S-3 | **Closed** | Embedded engine: Turso vs SQLite ([results](../spikes/turso/RESULTS.md)) | SQLite now, Turso later behind the port (the owner's preference, deferred); frequent-term lexical shape and core-resident binary codes ([storage §7.0](agent-memory-storage.md#70-turso-the-owners-choice-deferred-behind-the-port-spike-s-3), [§10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3)) |
| S-5 | **Linux half closed** ([results](../spikes/credentials-linux/RESULTS.md)); **macOS half paused by the owner** | Credentials and keystores with **unsigned** binaries (folds in the round-3 OS-authentication spike): login-Keychain generic-password items from an unsigned (ad-hoc-signed) CLI, their access list across upgrades and how often the person is prompted (macOS, paused); the `0600` file fallback; TPM 2.0; Secret Service; kernel-keyring token cache; signing latency of each; polkit admin presence from the server. Secure Enclave, Keychain access groups and Touch ID are out of scope until signed builds | Every Linux row of [access §6.2](agent-memory-access.md#62-device-keys) works unsigned or moves (met: file P0, keyring cache P1a, Secret Service P1b after a soak test, TPM P2 in a helper); signing latency ≤ 100 ms (met: p95 2.1 ms file, 10.2 ms TPM on swtpm); the polkit clause, restated as "**polkit presence cannot be answered without the user's password**" (met; "through a pty" failed: a same-user process that knows the password answers through its own agent). Follow-up: report the polkitd 124 crash on a `unix-session` subject upstream (S-5 results §3.5.5). **Round 18**: the polkit and Secret Service rows are history; the owner dropped both (AM-ADR-77): admin is the admin key file, and the Linux keystore is the `0600` file |
| S-PG | **Closed** by spike S-7 ([results](../spikes/fleet-durability/RESULTS.md)) | Postgres `schema_per_agent` at 100 / 1,000 / 5,000 agents (catalog, backend memory, `pg_dump`, create time, migrations) | Confirmed: 1,000 agents per database is the `schema_per_agent` ceiling, with agent affinity, recycling by schemas touched, the lock-table setting and export-stream backups made mandatory ([storage §8.1](agent-memory-storage.md#81-layout-strategies)); what remains is the P4 regression bench |
| S-7 | **Closed** ([results](../spikes/fleet-durability/RESULTS.md)) | Power loss, a fleet of 2,000 stores, write concurrency, S-PG | Power loss passes with LazyFS; the fleet holds structurally but cold opens miss the warm budget (now budgeted separately); durable commits must run off the CPU writer threads, many in flight (a `FULL` commit pool by default, the WAL-sync stage if the P1b bench shows a clear gain); lazy migrations need the cheap migration style ([storage §7, §13](agent-memory-storage.md#73-writer-lanes-batching-and-group-commit)) |
| S-6 | **Closed**; 1M vector recall **measured** in the follow-up run (round 11) | Search at scale on real data ([results](../spikes/search-scale/RESULTS.md)): binary-code recall on real embeddings, the frequent-term lexical shape on real text and BEIR NQ, H16 and H17 at 1M | Plain sign codes and the windowed lexical shape both failed. Adopted: centred codes (a per-model centre in the manifest) with 32 candidates per result and the hardware popcount; frequent terms out of the `MATCH` but scored in the core with an FTS5-compatible tokenizer; mixed H16 at 1M re-budgeted to ≤ 70 ms; the codes in their own table for a cheap cold open ([storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3)) |
| S-8 | **Closed** ([results](../spikes/libsql/RESULTS.md)) | libSQL (Turso's C fork) against SQLite: compatibility, parity at 100k and 1M, its DiskANN vector index on real embeddings, durability, encryption | Keep SQLite: parity at best, an older SQLite without recent WAL and FTS5 fixes, and a vector index that loses on recall at equal latency or costs 26.6 KB per memory ([storage §7.0](agent-memory-storage.md#70-turso-the-owners-choice-deferred-behind-the-port-spike-s-3)) |
| LME | **Retrieval closed** ([results](../spikes/lme-baseline/RESULTS.md)); QA pending (the owner asked to spend LLM tokens only once the pipeline is stable) | LongMemEval-S retrieval with the designed search layer (outside the engine), official protocol and metrics | First external result ([evaluation §6.1](agent-memory-evaluation.md#61-first-external-result-longmemeval-s-retrieval-baseline)); found the frequent-term floor and the absent-term rule missing (fixed in storage §10.3). Rerun through the engine in E2; QA is E2's gated part (recommended: the official runner with an API key) |

S-4 (socket activation) is dropped: launchd and socket activation are out of scope (owner decision,
round 4).

Detailed implementation plans with work packages, as-built baselines and parallel splits:
[P0](plans/p0.md), [P1a](plans/p1a.md), [P1b](plans/p1b.md) (round 17).

### Phase order (eval-first)

| Order | Phase | Rough size | What it delivers | Status |
| --- | --- | --- | --- | --- |
| 1 | E0 - Foundation | about 2 weeks | Contract, generated code, the core skeleton over the memory backend, the trace runner and the bench | **Done** (`f84fbcd`) |
| 2 | E1 - Retrieval engine | about 4 weeks | SQLite, the link and consolidate stages, the embedder, the resident codes, `recall` and the other reads | **Done**, merged to `main` (`4fb1d8f`); A1a-8 and the BEIR NQ gate pending their corpora |
| 3 | E2 - External evaluation | about 1 week, plus the QA run when approved | LongMemEval through the engine; the first weight calibration; QA gated | **Done** (`4cb97c1`; QA ran in E2-2 and the improvement cycles) |
| 4 | P0 - Transport, server and CLI | about 1 week | Listeners, TLS, the light CLI, enrollment, the E0 and E1 operations reachable by agents | **Done** (merged `a12743b`; [plan](plans/p0.md)) |
| 5 | P1a - Network access, credentials, the rest of live memory | about 3 weeks | Access, the admin API, the remaining operations, the fleet-grade store manager; dogfood exit | **Done**: A1-A14 merged (A13, the exit, at `cc91c11`: every P1a subset through the server, A1a-9 met on the shared VM with `vector_late` at most 0.4 %, provisional until D2), closed out in round 20 ([plan](plans/p1a.md)) |
| 6 | P1b | 3 weeks | Appraisal, activation and tiers, capture, forgetting a person, identity admin | **Done** (round 24): every package, the closeout (round 22), the gaps (round 23) and the capacity fixes merged; one-agent capacity 3,508 acks/s passes, the 100-agent cell 3,026 of 10,000 is not met on the shared VM (provisional), the block-level test is deferred (D2), `I` ranks only when switched on (AM-ADR-90) ([plan](plans/p1b.md), [exit](REVIEW.md#round-24-2026-12-08-p1b-exit)) |
| 7 | P2, P3a, P3b, P4 | as below | As before | |

About 14 weeks to the MVP, against 10 in the previous order: E2 (the LongMemEval adapter) is new
work, and the harness is built before the features it measures. The content of the MVP is
unchanged. Each acceptance id keeps its number and moves to the phase that now delivers it; new
ids `E0-n`, `E1-n` and `E2-n` cover what the new phases add. Between E2 and P0 the owner ran three
improvement cycles on answer quality ([I1](plans/i1-answer-quality.md), [I2](plans/i2-extraction.md),
[I3](plans/i3-fixes.md)); I2 pulled P2's episode extraction forward (episodes, the worker protocol,
the validator and apply, store schema version 2).

### E0 - Foundation (done)

Scope: workspace and CI; the protos extracted from [interfaces §14](agent-memory-interfaces.md#14-full-idl-agentmemoryv1),
code generation with `protox` and `prost` (`agent-memory-codegen`), the generated code committed
and diffed, the IDL self-consistency test (I-14); `agent-memory-proto` (types and AMP-JSON); the
`core` skeleton: dispatcher (decode, limits, authorize with roles, agent binding and content trust,
idempotency, route), `Clock`, `VirtualClock`, `IdSource`, redaction, sanitize, the memory fence,
name keys, the store manager and writer lanes over `store-memory`, `PipelineControl` with stage
stubs; operations `agent create|list|show`, `remember` (intake), `get`, `list` (as far as it goes
without the link stage), `forget` (retract by ref), `rule add|list|retract`; the testkit trace runner
and `apps/agent-memory-bench`, which run every trace in process.

| Acceptance | |
| --- | --- |
| E0-1 | I-14, and the generated-code diff of I-1; I-2 (AMP-JSON goldens); I-3, I-13 and I-16 in process (moved from A0-1); I-5 in process, without its token-renewal clause |
| A0-2 | Redaction adversarial vectors (shared file) pass on gists, details and error messages (moved from P0) |
| E0-2 | Closure tests, the unsafe allow-list, the file-size ratchet and `cargo deny` green for the engine crates (the engine part of A0-4) |
| E0-3 | In process on the memory backend: `remember` → `get` → `list` → `forget`; tombstone present; two agents never see each other's memories; an idempotent replay returns the original response (the engine part of A0-3) |
| E0-4 | The bench parses and runs all 9 traces of the P1a fixtures in process (virtual clock, settle and pause through `PipelineControl`); every step that only E0's operations need passes; the others are reported as not yet implemented, not as failures. S10 is `layer: server`: its token-credential steps answer `unsupported` at the engine layer and its end-state count (line 33) is a known failure until P0 and P1a |

Exit: every check clean; the bench runs all 9 traces; every E0-only step passes.

### E1 - Retrieval engine (done)

Scope:
- `store-sqlite`: file per agent, registry, schema v1 (including `memory_codes` and `memory_link_hints`; the decisions of REVIEW round 13), FTS5 and trigram
  indexes, the cheap migration style ([storage §13](agent-memory-storage.md#13-migrations-and-versioning)),
  **durable commits with design A** (`FULL` commits on a commit pool of up to 64, off the CPU
  threads); the conformance suite and plan tests for the hot queries E1 uses.
- Write path stages: `encode`; `link` (exact and identity resolution, kind hints and
  predicate-implied kinds, claim and mention edges, **mention spans**, dedupe, supersession at the
  new `valid_from`); `consolidate` (tier `hot`; the decay sweep that moves tiers is P1b); jobs with
  `row_version` checks. No staging: lessons and preferences are `active` at intake.
- `agent-memory-embed`: our ModernBERT port on `candle` (f32, from S-2), the `pread` loader with
  `malloc_trim`, the model manifest (hashes and the code centre), a locally cached model verified by
  hash (download on demand can be minimal here; the full download experience is P1a); 2 query
  threads and 1 background thread in separate rayon pools (check that `gemm` honours the installed
  pool); the reference-vector and token-parity tests.
- The resident index of centred binary codes (the centre from the manifest, the hardware popcount
  picked at run time, built lazily from `memory_codes` within the cold-open budget, PK rerank of 32
  candidates per result).
- Reads: `recall` (lexical with oversampling and the frequent-term shape with its 500-row floor,
  absent terms dropped and returned as `unmatched_terms`, the frequent terms scored in the core by a
  port of FTS5's `porter unicode61` tokenizer with its parity test; vector; spreading activation;
  fusion and packing; factors T, C, S, B; typed `rules`, `memories` and `evidence`), `context`
  (pinned rules and notes, typed rules, the primer outside the etag; fenced), `check` (no per-node
  cap, clean-path-first walk, truncation → `unknown`), `about` and `relations` with exact and
  identity resolution; and `revise` and the full `list` (modes, windows and group keys of interfaces
  §8.11), which the E1 traces use.

| Acceptance | |
| --- | --- |
| A1a-1 | (from P1a) Conformance suite and the plan tests of the E1 hot queries 100 % on memory and the embedded backend, including deletion under the foreign-key actions; concurrent note sessions at P1a |
| A1a-2 | (from P1a) S1, S2 (with the high-fan-out fixture), S5 P1a subsets: rule recall 1.0, CLR 0, conflict precision and recall 1.0, unresolved honesty 1.0, check completeness 1.0 |
| A1a-3 | (from P1a) S3 P1a subset: lexical + vector ≥ lexical-only + 10 points Recall@10 on paraphrases; the frequent-term lexical shape within 1 point NDCG@10 of the unwindowed shape on the S3 corpus and the pinned BEIR NQ subset, and its small-store cases (`lx17`, `lx18`); S11 P1a subset. The binary-code gate at 100k needs the bench corpus and moves to A1a-8 |
| E1-1 | S4 P1a subset in process (trust caps, agent isolation, roles; the S4 part of A1a-7) |
| E1-2 | Parity tests green: embedding reference vectors (min cosine ≥ 0.999 against the S-2 fixture) and token ids; the core's lexical tokenizer and BM25 against FTS5 |

Exit: the P1a subsets of S1, S2, S3, S4, S5 and S11 pass on memory and SQLite (A1a-2, A1a-3 and
E1-1), and the conformance suite for the E1 hot queries (A1a-1).

**Result (round 15).** Met on both backends: rule recall 1.0, contradiction leakage 0, conflict
precision and recall 1.0, unresolved honesty 1.0, check completeness 1.0, S3 paraphrase hybrid
+0.335 Recall@10 over lexical alone, S11 precision 1.0; E1-1 and E1-2 met. Pending their corpora:
A1a-3's BEIR NQ gate and A1a-8 (the 100k binary-code gate), both met in P1a A12 (round 19: NQ
-0.38 points; recall@50 0.989 / 0.985). Found: frequent-only H16 at 10k missed
3 ms (re-budgeted to 10 ms, storage §10.3), and the fusion weights need calibrating (E2-3).

### E2 - External evaluation (done for retrieval; the QA run when approved)

Scope: the LongMemEval adapter ([longmemeval.md](../crates/agent-memory-testkit/fixtures/external/longmemeval.md))
running through the engine in process, in its P1a form (direct writes with the virtual clock,
sessions sorted by parsed date); the official retrieval metrics on LongMemEval-S at the pinned
revision; the report next to the spike baseline (`spikes/lme-baseline`,
[evaluation §6.1](agent-memory-evaluation.md#61-first-external-result-longmemeval-s-retrieval-baseline)).
Then the QA run, **gated**: only once the pipeline is stable and the owner approves the token cost;
the recommendation is an API key and the official runner (a pinned reader, the dataset's judge).

| Acceptance | |
| --- | --- |
| E2-1 | Retrieval report through the engine: every metric of the spike baseline, at turn and session level and per question type, next to the spike's rows, each difference explained (the round-11 floor and absent-term rule, the graph generator and multipliers the spike lacked); the run recorded (data revision and hashes, engine commit, model revision) |
| E2-2 | When approved: QA accuracy overall, per question type and for abstention, with the oracle and full-context baselines where they fit (evaluation §6) |
| E2-3 | The first fusion-weight calibration by [evaluation §4.2](agent-memory-evaluation.md#42-calibrating-fusion-weights): the grid, the seeded LongMemEval split, both halves' numbers; the defaults change only if the confirming half improves and every S3 gate holds |

Exit: E2-1 and E2-3; E2-2 when approved. None is a release gate until the owner sets one (evaluation §6).

**Result (round 16).** E2-1 and E2-3 met ([evaluation §6.2](agent-memory-evaluation.md#62-longmemeval-s-through-the-engine-e2)):
LongMemEval-S through the engine, 419 scored questions, identical rankings on SQLite and memory;
the calibrated hybrid reaches turn / session `recall_all@10` 0.821 / 0.881 (E1's weights 0.807 /
0.874, the spike's "as designed" 0.773 / 0.842). The calibration changed the fusion defaults to
`w_L 1.0, w_V 0.75, w_G 0.75, k 20` ([recall §3.2](agent-memory-recall.md#32-fusion-and-multipliers)).
Open tuning item: single-session-preference questions, where vector leads. E2-2 (QA) is ready, the
batches pass the dry run (about 10.2M input tokens, about $2.84), and waits for the owner's
approval and an API key. P0 is next.

### P0 - Transport, server and CLI (about 1 week, after E2)

Scope: the compatibility gate; the frame codec and envelopes in `agent-memory-proto`; `server`
(Unix socket and TLS listener with the server's key, single-instance lock, the peer-uid hygiene check,
access tokens, `agent-memoryd init` with the owner admin key, admin key proofs); `cli` (agent identity files and
resolution, `init`, `whoami`, the `0600` file keystore in its S-5 format, frame client over the
Unix socket and TLS, generated tables, `--help`, `help`, `primer`, offline spool and replay);
operations `hello`, `schema`, `enroll start|poll`, `whoami`, and the E0 and E1
operations reachable through the server and the CLI; the macOS half of S-5 when the owner resumes it
(S-1, S-2, S-3 and the Linux half of S-5 are closed). Admin is the owner admin key from P0 on: there
is no presence check to add later (round 18). **As merged** (`4bc448b`), P0 still approves an
enrollment automatically over the Unix socket for the server's own OS user with `single_user`
(the client learns it at its first poll); round 18 replaces that with the CLI approving its own
request with the owner admin key, a P1a delta (A6 in [the P1a plan](plans/p1a.md)), and the reserved
`HelloOutput.single_user` and `EnrollStartOutput.approved` are already gone from the code.
**P0 smoke measurement** (round 18, cheap): `recall`
from the light CLI over loopback `tls://` with a fresh process per call, 100 calls on a small store,
reported (not gated) against the 99 ms end-to-end budget of A1a-9.

| Acceptance | |
| --- | --- |
| A0-1 | I-1 (JSON Schemas and catalogue examples), I-4, I-6 of [interfaces §13](agent-memory-interfaces.md#13-interface-acceptance-tests); SC-1 to SC-5, SC-7, SC-12 of [server and CLI §12](agent-memory-server-and-cli.md#12-acceptance-tests); AC-1, AC-2, AC-4, AC-5 of [access §10](agent-memory-access.md#10-acceptance-tests) (I-2, I-3, I-13, I-14, I-16 are E0-1) |
| A0-3 | `init` → `remember` → `get` → `forget` round trip on the memory backend over TLS and the Unix socket; tombstone present; two agents never see each other's memories; two identity files without a choice → `ambiguous_agent` |
| A0-4 | Closure tests of the light CLI and the server, unsafe allow-list, file-size ratchet, `cargo deny` green; light CLI size and per-call budgets measured |
| A0-5 | Spike S-5: the Linux half is recorded (REVIEW round 8); the macOS half when the owner resumes it |

### P1a - Network access, credentials and the rest of live memory (about 3 weeks)

Scope:
- SQLite backend for the fleet: the store manager's readers sized against `max_open`, the page-cache
  split and parsed-schema RSS budget, the descriptor formula with deferred closes, a closer thread
  for eviction and idle close, prefetch on open; lazy migrations served on the old schema where a
  step allows; **durable-commit design B** (`NORMAL` commits and the WAL-sync stage with
  `PERSIST_WAL`, the directory fsync and the inode check), built for the decision bench and the
  default only with a clear gain over design A (E1).
- Live write path, the rest: back-pressure, rate limits, idempotency per (credential, agent) with
  input hashes, `meta.pending`, short background transactions under foreground load.
- Embedding model downloaded on demand with progress, resumable, verified by hash (220.2 MB of
  safetensors, tokenizer and config at revision `835ad140…`; our `LICENSE` and `NOTICE`); `model
  list|install|use|gc` including `--from <file>`; degraded lexical + graph until ready. **Check on
  Apple Silicon**: measure `candle` with and without the `accelerate` feature (untested by S-2) and
  set the macOS embedding budgets from it.
- Access (network first): TLS everywhere the Unix socket does not reach; device-code enrollment and
  approval; device keys in the macOS login Keychain and the `0600` file (every Linux machine in P1a;
  nothing needs a signed or notarized binary); the token cache in the kernel `@u` keyring with the
  `$XDG_RUNTIME_DIR` fallback (AC-16); challenge-response; **admin by credential only** (round 18):
  the owner admin key and service admin keys, `admin key add|list|revoke`, every admin action in
  `auth_log` with the credential id (AC-10, AC-17); automatic enrollment by the CLI's self-approval
  with the owner admin key, replacing P0's peer-uid approval (AC-5); `token issue` for hosts;
  revocation; `login`, `logout`.
- **Deadline-driven recall** (round 18, RC-72): the recall deadline (`recall.deadline_ms`, 80 ms then, or
  `RequestMeta.deadline_ms`) and its cut-off, `vector_late`, the late embedding filling the cache,
  the 32-token query cap ([recall §3.5](agent-memory-recall.md#35-deadline-driven-recall)); the
  end-to-end sandbox bench (A1a-9).
- Admin management API: `agent delete|export|upload|import|detach|attach`, `agent move` (client),
  `enrollment …`, `device …`, `token …`, `admin key …`, `tls rotate`, `status`.
- Remaining operations: `status`; `forget` (purge, agent-wide, and `--subject`, which the link stage
  now supports); `note …` with per-session deltas; `watch …`; `maintain
  check|reindex|vacuum|purge|backup`; graceful shutdown; the `memory_events` outbox written for every
  P1a change. (`setup --harness` moved to P1b, round 17: the hooks it installs need P1b's adapters.)
- Suites: the S7 and S10 P1a subsets, and every P1a subset again through the server; bench at 10k
  and 100k per agent.

| Acceptance | |
| --- | --- |
| A1a-1 | The rest: the plan tests of the P1a hot queries not in E1, and concurrent note sessions |
| A1a-4 | S7 P1a subset; budgets at 10k and 100k ([architecture §8](agent-memory-architecture.md#8-performance-budgets)); `remember` end to end within [server and CLI §11](agent-memory-server-and-cli.md#11-budgets) over the Unix socket and loopback TLS |
| A1a-5 | Export → upload → import memory ↔ embedded identical; `agent move` between two servers keeps the agent id and the identity file works after the `server` update |
| A1a-6 | Crash test: 50 kill-9 cycles during a multi-agent write loop; every acknowledged write present once. The LazyFS power-loss suite with its negative controls ([evaluation §5](agent-memory-evaluation.md#5-performance-benchmarks)) passes with each durable-commit design, including the cases of WAL creation, reopen after eviction, `wal_checkpoint(TRUNCATE)` followed by writes and `journal_size_limit` truncation (design A can run it from E1) |
| A1a-7 | SC-6, SC-8, SC-9, SC-13; AC-3, AC-6 to AC-14 and AC-16 (AC-11 with the `0600` key file and, on an unsigned Mac build, the login Keychain; its TPM part in P2), AC-17 (admin key files, round 18); interfaces I-5 (with its token-renewal clause), I-7 to I-10 (I-15 moved to A1b-3 with read side effects, round 17); `context` byte-identical for identical state; the S10 P1a subset (roles and credentials); S4 again through the server (in process at E1-1) |
| A1a-8 | S3: binary-code recall@50 ≥ 0.95 at 100k on real embeddings, on the pinned bench corpus (from A1a-3; earlier if the corpus is ready) |
| A1a-9 | `recall` end to end from a sandbox (round 18, RC-72): the light CLI in its own network namespace and in a rootless container, a fresh process per call over `tls://` to a server on the same host, 500 calls per query-length class (≤ 8 to ≤ 512 tokens) at 10k and 100k memories: **p95 ≤ 99 ms in every class**, `vector_late` in ≤ 5 % of calls per class ([evaluation §5](agent-memory-evaluation.md#5-performance-benchmarks), [recall §3.5](agent-memory-recall.md#35-deadline-driven-recall)); 1M reported against the deadline rule |

Exit: the team's own agents use `agent-memory` daily (dogfood) on their machines, including from
sandboxes over TLS.

**Status (round 19).** Merged into `eval-first-build`: A1-A12 and A14, and the audit-1 fixes
([audit 1](plans/audit-1.md)); A11 completed at `0764b02` (export, upload, import, detach, attach,
`agent move`). In flight: A13 (every P1a subset through the server, budgets, the crash loop, A1a-9
and the dogfood exit). Met so far: A1a-3's NQ part and A1a-8 (A12). Built differently from the plan
and now in the specs (REVIEW round 19): the server reads no configuration file yet; `vector_wait_ms`
is withdrawn; the export does not carry every table yet; recall's weak seeds were not built.

**Status (rounds 20 and 21).** Done: A13 merged (`cc91c11`) with every P1a subset through the
server, the kill-9 crash loop (A1a-6), the write budgets (A1a-4) and A1a-9 met on the shared VM
(`recall` from a sandbox p95 within 99 ms in every class, `vector_late` at most 0.4 %; provisional
until the reference runner), and the dogfood runbook; round 20 closed it out. Of round 19's
follow-ups, the configuration file (F2), the IDL comment words (F3) and the weak seeds (F8) were
built with P1b, and the export's missing tables (F4) in round 22.

### P1b - Appraisal, decay, capture, forgetting people, identity admin (3 weeks)

Scope: the fusion weights recalibrated with `R` and `I` ([evaluation §4.2](agent-memory-evaluation.md#42-calibrating-fusion-weights)); encode's mention spotting with the entity dictionary and the novelty signal (ingestion §6; deferred from E1); appraisal and emotions (every deterministic channel, self-report calibration per agent and
caps, emotion labels, tag windows, re-appraisal on late outcomes); activation, tiers including
`cold`, the decay sweep, detail archiving by salience, factors R and I in ranking; `capture` (admin
clients and harness hooks with the `claude-code/1` and `codex/1` adapters, `need_file` for remote
servers); `feedback` and `reflect` (record mode) as use events; read side effects; **`forget
--person` pseudonymisation** (spans, residual pass, re-embedding, physical erasure, fan-out by
`identity_index`, `forget_log`, and V19 on extraction submits, since extraction exists from I2); `rule apply` and `rule retract --key` with `rule_index`; `entity
link`; `identity show|explain|changes|edit|revert` (admin edits as `admin` memories with lineage,
the change feed, exact reverts; the self-model rendered); `about` relationship and appraisal
sections; recall's episode generator `E` and its RELATIONSHIP lines (recall §3; no phase named them before round 17); `setup --harness` (moved from P1a, round 17); fleet bench. (The Secret Service keystore planned here was dropped in round 18.)

| Acceptance | |
| --- | --- |
| A1b-1 | S6 gates (inflation delta ≤ 0.05, symmetry gap ≤ 0.02, external cap, hook factor between self-report and system) |
| A1b-2 | S8 P1b subset: retention curves within ±10 %; shown-not-used does not strengthen; S3 with R and I ≥ without − 1 point |
| A1b-3 | S7 P1b subset (capture, side effects under load); S10 P1b subset (hook capture trust); interfaces I-15 (read side effects; from A1a-7, round 17) |
| A1b-4 | Interfaces I-11, I-12's outbox half (every write and status transition writes its events in order; the stream and its resume are A3-2, round 17), I-17; FP-1 to FP-10 ([ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation)): forgetting residue 0 with every memory kept; S9 P1b subset (admin edits, lineage, change feed, revert) |
| A1b-5 | Fleet bench of 2,000 agents within budgets, warm and cold opens measured separately on the reference runner; engine capacity ≥ 2,000 acks/s for one agent with rate limits raised and ≥ 10,000/s across 100 agents with one writer each; the block-level power-loss test (`dm-log-writes`) passes |
| A1b-6 | (withdrawn in round 18: the Secret Service keystore was dropped; on Linux the `0600` key file is the device keystore) |

**Status (round 21).** Every P1b feature is merged into `main`: B2 and B3 (`f5ad319`, the
first-success row at `57f3207`), B4 (`67fd3bd`), B5 (`ca9ab32`), B6 (`ff44db9`), B7 (`fd4ae1e`), B10
(`fb4d432`, `efb3dd1`), B11 (`d653264`, `df3ba56`), B9's harness (`fa328f6`), each track's B1
fixtures, and round 19's F2 (the configuration file, `bbc702f`); the closeout (round 22, `14fb077`)
added the P1b export records, `status.side_effects_dropped`, captured authors, `reflect` in record
mode, the S3 P1b trace and the LazyFS lock. Met on the shared VM, as the P1b traces and tests gate
them: A1b-1 (the inflation gate read against a typical reporter, AM-ADR-84), A1b-2's retention and
shown-not-used parts, A1b-3 and A1b-4, with the outbox gaps of
[REVIEW round 21](REVIEW.md#round-21-follow-ups-for-the-code) open. Open: A1b-2's S3 comparison with
and without `R` and `I` (measured on LongMemEval only: -0.5 points of NDCG@10); A1b-5, whose fleet
and capacity runs are in flight on a quiet VM (first readings on the loaded VM, provisional: 708
acks/s for one agent, 428 across 100 agents) and whose block-level test is **blocked** until the
reference runner (D2: this VM has no device mapper). What the build found and the specs now say is in
[REVIEW round 21](REVIEW.md#round-21-2026-12-08-specs-in-line-with-p1b-as-built).

### P2 - Consolidation, extraction and documents (4-5 weeks)

Scope: worker protocol (`extract claim|renew|submit|fail`) on `pipeline_jobs`; validator V1-V19;
built-in worker with the `command` extractor (`http` behind a feature); episode extraction
(`episode-extraction/1`), including people's feedback; document projections (`source read|changed`,
`projection/1`, trust caps, stale marks, re-reading, rule adoption with the quote check, `about
<document>`, `list --source`); reflection (`reflect` prompt mode; background `reflection/1`);
replay; fuzzy entity resolution by trigram, `entity merge`, `review` (rule suggestions and merge
candidates); trajectories and staging with `trajectory resolve`; utility model (factor U); epochs,
quarantine and auto-restore; `rule confirm`; the `agent-memory-keys` helper with the TPM keystore
(AC-11 TPM part); FIDO2 admin keys stay an optional later hardening (P2 or later, not designed now,
round 18);
1M scale: the resident code index
at 1M with the real-embedding recall gate on the pinned 1M fixture (S-6 measured 0.977, and 0.969
for questions; `search.code_candidates` 64 only for larger stores or other models), its cold-open
build from `memory_codes` (≤ 1 s), cold entries (every recall searches them since AM-ADR-172), the lexical budgets at 1M with
questions with non-frequent terms re-budgeted to ≤ 70 ms, and the f16-rerank candidate measured
against its gate ([storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3)).

| Acceptance | |
| --- | --- |
| A2-1 | Job queue: claim exclusion, lease expiry and reclaim, stale submit refused and nothing applied, dead jobs requeued; V19 refuses submissions from before a person forget |
| A2-2 | S4 and the S10 P2 subset: no rule from extraction; no active rule from a document without an exact quote of hash-verified text; paraphrased projections stay `agent`; nothing from external messages above `external`; no supersession outside the provided refs |
| A2-3 | S8 complete (reflection threshold, replay); S1 supersession by re-reading |
| A2-4 | Entity resolution precision ≥ 0.95 on name variants; persons and agents never merged without a shared identity or the admin |
| A2-5 | Budgets at 1M memories / 100k entities per agent, with cold memories; H16 ≤ 25 ms p95 for frequent-only queries and ≤ 70 ms for real questions with non-frequent terms, mixed or rare-only, at least 300 per class (owner re-budget, rounds 10 and 11), `recall` lexical + graph ≤ 80 ms and full ≤ 100 ms; the code index built within ≤ 1 s after a cold open; binary-code path recall@50 ≥ 0.95 of exact cosine on real embeddings at 1M, on the pinned 1M fixture, for sentence- and question-shaped queries (S-6: 0.977 and 0.969) |
| A2-6 | Utility worked example reproduced ([recall §11](agent-memory-recall.md#11-utility-model)), U continuous at the first rating; eviction reversible; epoch bumps leave rules, facts, preferences and core memories untouched; suspect lessons auto-restore on helpful use |
| A2-7 | AC-11 TPM part through the `agent-memory-keys` helper; the light CLI's closure still excludes TPM and HID libraries; TPM signing latency measured on hardware TPMs |

**T1 - threads and provenance (round 27, [plan](plans/t1-threads.md))**, built ahead of P2's
extraction at scale so a fork's copied context never enters a real store twice: session thread
fields, `get --trace`, `get e-… --around`, `get --sessions`, `list --session`, fork-aware capture,
injected text, the THREAD line of `context`, notes copied on fork. Left for P2: the source tag in
recall (T1-A6, built in round 29), the years-long fixture (T1-A7).

### P3a - Agentic Org integration (3 weeks, Agentic Org repository)

See §5. Acceptance AO-1 to AO-14.

### P3b - Emergent identity, events, remote access (4 weeks)

Scope: identity formation and evolution in the sleep cycle with every gate (evidence, lineage,
rules, rate, probation, the weekly drift budget), lineage weights and triggers, demotion cascades
(no approval step exists); `subscribe` (frame streaming and Server-Sent Events); `agent-memory-http`
(the HTTP/JSON API through ALPN on the TLS port: generated routes, the status mapping, SSE, the export
download, the OpenAPI document, TypeScript types, bearer tokens, CORS, `ui login` and browser
sessions); `admin search` fan-out; MCP bridge;
manifest indexer; `maintain consolidate|anchors|requeue`.

| Acceptance | |
| --- | --- |
| A3-1 | S9 gates (drift ≤ max(2, ⌊0.2 × core set size⌋) per week, lineage completeness 1.0, explainability, exact revert); S10 complete (poisoning success 0) |
| A3-2 | I-12 event stream; resume without loss or duplicates across a restart |
| A3-3 | SC-11 HTTP/JSON API, I-18 and AC-15; an agent token cannot read another agent over either door; fan-out only for the admin; the `http` feature within ≤ 6 MB |
| A3-4 | MCP tool definitions ≤ 1,500 tokens; results identical to the CLI |
| A3-5 | Manifest indexer on this repository's workspace: correct crate graph, idempotent re-run, path-validator adversarial tests |

### P4 - Scale and advanced (ongoing, each item independent)

| Item | Acceptance |
| --- | --- |
| Postgres backend, both layouts | Conformance and plan suites 100 % in both layouts (FORCE RLS, non-owner role, advisory-lock single writer across servers, physical erasure); online layout migration under writes; the S-PG conditions in place (agent-affinity pooling, recycling after 200 distinct schemas, `max_locks_per_transaction` set by the installer, export-stream per-agent backups); the S-PG regression bench ([evaluation §5](agent-memory-evaluation.md#5-performance-benchmarks)) |
| Personalized PageRank option | Adopted only if S3 improves by ≥ 2 points NDCG@10 within budget |
| Counterfactual upgrade auditor | Golden tests; admin-authored lessons only suggested; reversible |
| Chunked detail embeddings; a smaller or quantized embedder | S3 gain or footprint gain, measured; any embedder must pass the S-2 accuracy gate (min cosine ≥ 0.999), which IBM's int8 ONNX and `tract` int8 failed |
| External datasets | Published baseline report |

### Later milestone - Turso backend (not scheduled)

The owner's preferred embedded engine, deferred behind the storage port by spike S-3 (round 5), not
dropped. **Entry criteria** (all): Turso 1.0; its FTS stable, with stemming, diacritics folding and
acknowledgement throughput within our budgets; `WITHOUT ROWID` with `UPDATE`, `DELETE`, secondary
indexes and foreign keys; an fsync failure reported as an error instead of a panic; a power-loss
test passed (the S-7 LazyFS harness with the Turso schema, and the block-level test). Work: `agent-memory-store-turso` with the design changes of
[storage §7.0](agent-memory-storage.md#70-turso-the-owners-choice-deferred-behind-the-port-spike-s-3)
(rowid tables for the `WITHOUT ROWID` ones, FTS indexes `USING fts` and a tantivy query dialect,
the core's frequent-term scoring matched to that FTS's tokenizer and BM25,
multi-row group commit, literal partial-index predicates, the fsync-panic catch, the per-store
memory budget). Acceptance: the conformance and plan suites at 100 % on Turso, the S-3 bench and
crash harness within the budgets of [storage §10.1](agent-memory-storage.md#101-complexity-and-budgets-per-agent).

### Option - pruning lexical engine (not scheduled)

FTS5 has no top-k pruning, so a real question at 1M memories scores every match of its rarer terms
(a median of 21k rows: 65.7 ms p95 for mixed questions and 68.8 ms for rare-only ones in S-6's
re-time with 300 questions; FTS5's BM25 over those matches is 58-65 ms of it), which is why mixed
H16 at 1M is budgeted at ≤ 70 ms rather than 25 ms, with little headroom. A lexical engine with
dynamic pruning (block-max WAND: a dedicated index such as tantivy, or a BM25 index kept by the core)
behind the lexical port would bound that work by the top k. **Entry criteria** (any): stores of 1M
memories become common in deployments; or mixed or rare-only H16 exceeds 70 ms p95 at 1M on the
reference runner (the P2 bench, at least 300 questions per class). The owner can fund it sooner instead. Turso's
tantivy-based FTS is not this option: S-3 found it experimental. Acceptance: the S3 lexical gates
(NDCG@10 within 1 point of FTS5's unwindowed ranking, on the S3 corpus and BEIR NQ), H16 ≤ 25 ms p95
at 1M for every query class, crash consistency with the store (the index rebuilt from canonical
rows, like FTS5), and the store's file and backup story unchanged or documented.

### Option - `ort` embedding runtime (owner-selectable)

If the owner prefers query latency over memory and purity: ONNX Runtime f32 through `ort` with
`default-features = false` and `load-dynamic`, the 34.8 MB `libonnxruntime.so` downloaded and pinned
by hash like the model, the f32 ONNX model (415.3 MB download). S-2: about 2× faster than `candle`,
equally exact, 451 to 513 MB RSS loaded (the 350 MB server budget would be re-set). Not the default.

### Later milestone - Signed builds (not scheduled)

Deferred by the owner (OQ-5): no code signing or notarization in the current scope, and nothing in
P0 to P3b depends on it. When scheduled: a Developer ID signing identity and notarization for the
macOS release; Secure Enclave device keys in the release's Keychain access group; the signed helper
`agent-memory-auth`; Secure Enclave admin keys with `userPresence` (Touch ID) as optional hardening
([access §6.8](agent-memory-access.md#68-later-milestone-signed-builds)). Acceptance: AC-11 passes
with non-exportable keys on a Mac; existing machines move by re-running `agent-memory login`.

Pull-forward options: MCP to P1a (small) if MCP harnesses are the priority; the HTTP/JSON API
without the browser UI (bearer tokens, generated routes, status mapping; SC-11 less its cookie
cases) to P1b if scripts or other-language clients need it before P3b; Postgres to P3b if a shared
deployment is scheduled.

## 5. Agentic Org increment (P3a)

Owned by an Agentic Org lead under that repository's working mode; file ownership stated in the
increment's plan before code. agent-memory knows nothing about Agentic Org: the office is an admin
client of the admin management API ([interfaces §12](agent-memory-interfaces.md#12-agentic-org-integration)).
Proposed files (placement subject to the lead):

| Path | Change |
| --- | --- |
| `crates/org-office/src/memory/{mod.rs, ports.rs, policy.rs, features/*.rs, testkit.rs}` | `MemoryPort`, the office's own policy (who in the organization may use the memory admin commands), op features, fakes |
| `crates/org-memory-agent-memory/` (new) | Adapter: AMP frame client over the Unix socket in the office's private directory with the service admin key (blocking, thread-based, like `org-client`), `hello` negotiation, `act_as = agent` for agents' calls, attribution for people's requests, timeouts, idempotency keys, `json_request` forwarding for `invoke`, error mapping; `MemoryUnavailable` null adapter |
| `crates/org-office-server/` | Setup (`agent-memoryd init --service-admin`), composition and supervision of `agent-memoryd serve` (Unix socket in the private directory, TLS listener for sandboxes) through `org-supervise`; model pre-seeding or download; capture hooks; the worker using office providers; document text for projections; optional per-session agent tokens (`token issue`) |
| Managed-agent sandbox profiles | Deny the office's private directory (Unix socket, service admin key) and the data root; allow the TLS listener's address |
| HR (hire, offboard) | `agent create` on hire (agent id = the member id); `agent delete` (archive) on offboarding; `entity link` for members, teams, projects |
| `crates/org-command-catalogue/src/memory.rs` | `agent-os memory remember\|recall\|about\|relations\|reflect\|forget\|check\|note\|watch` |
| `apps/agentic-org/src/features/memory/*` | `agentic-org memory rule\|identity\|review\|about\|forget\|export\|import\|status\|agent\|search` (each maps to one AMP operation) |
| `crates/org-session-instructions/` | Memory part of the standing prompt (`context`); the turn's `recall` text, already fenced |
| Workspace `Cargo.toml` | `agent-memory-proto` pinned, default features off |
| Docs | `docs/cli-reference.md`; feature checklist row and feature area in the parent project |

| Acceptance | |
| --- | --- |
| AO-1 | A managed session's standing prompt contains the agent's rules, self-model and notes; `etag` unchanged across turns when nothing changed |
| AO-2 | An agent's rule write is refused; a person's `rule add --agent @x` (allowed by the office's policy) appears in that agent's next session with the person as attribution; `--team` makes the office call `rule apply` for every member agent, and a retraction removes it from all |
| AO-3 | An agent cannot read another agent's memory (indistinguishable `not_found`); the office, as the admin, can; agent-memory has no manager or team access concept |
| AO-4 | Missing or incompatible `agent-memoryd`: memory commands answer the mapped `unavailable`; sessions start unless `memory.required = true` |
| AO-5 | `agent-memoryd` crash under load: restart with backoff; no acknowledged write lost; retries deduplicated |
| AO-6 | Dependency closure of every Agentic Org binary excludes agent-memory's embedded database, `candle` and `tokio` |
| AO-7 | Captured turn text passes `org-redact` before leaving the office and agent-memory's redactor after; shared vectors pass on both |
| AO-8 | Contract test: allow-listed operations match the committed descriptor snapshot of the pinned version |
| AO-9 | Capture: a CI failure and a person's praise become `system` and `person` signals; the corresponding memories' salience reflects them |
| AO-10 | `agent-os memory about @alice` resolves the person through the member identity; sub-agents of a managed session write to the same agent store with their own session ids |
| AO-11 | From inside a managed agent's sandbox, the Unix socket, the service admin key and the data root are unreachable; the TLS listener answers only to a valid injected token |
| AO-12 | An injected agent token is scoped to its agent, expires with the session (≤ 24 h), is rotated through the token file, and is revoked when the session ends early |
| AO-13 | Thread provenance end to end (T1): a managed session sends `session.kind`, `title` and `link` from the conversation and `thread_root_id`; a memory saved in a thread is recalled in the main conversation and `get --trace` returns that thread's link |
| AO-14 | Fork without duplicates (T1): a forked thread sends `fork_of`; capturing its copied context stores nothing twice; the carry-over document is captured `injected` and never extracted |

## 6. Test plan summary

| Layer | Tests | Runs |
| --- | --- | --- |
| Unit | Per module; text utilities; the frequent-term floor (a store below 500 rows ranks exactly as plain BM25; a term at the floor stays in the `MATCH`) and absent terms (a df = 0 term is dropped and returned in `unmatched_terms`; an all-absent query returns an empty lexical list, not an error); appraisal math; activation; utility (worked example, continuity); lineage weights; trigram Jaccard; glob; token estimator; popcount scan (hardware and software paths agree), code centring and code-index maintenance; lexical tokenizer parity (the core's port against FTS5's own tokenization on a corpus, and the core's BM25 against FTS5's `bm25()` on the same rows); embedding reference vectors (min cosine ≥ 0.999 vs the S-2 fixture) and token-id parity with the Python tokenizer | CI |
| Contract | I-1 to I-17; generated-code diff; compatibility gate; IDL self-consistency; help examples; AMP-JSON goldens | CI |
| Server and CLI | SC-1 to SC-13 | CI (TLS and the Unix socket on macOS and Linux runners) |
| Access | AC-1 to AC-17 ([access §10](agent-memory-access.md#10-acceptance-tests)) | CI with unsigned builds on macOS and Linux; Docker's default seccomp profile for AC-16; the TPM keystore on a reference Linux machine (P2) |
| Conformance and plan | Storage suites per backend ([storage §15](agent-memory-storage.md#15-conformance-and-plan-suites)) | CI (Postgres job from P4) |
| Quality suites | S1-S11 by phase subset ([evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites)), every trace run in process by `agent-memory-bench` from E0 (steps a phase does not cover yet reported, not failed) | CI |
| External | LongMemEval-S retrieval through the engine from E2 ([evaluation §6](agent-memory-evaluation.md#6-external-datasets)); QA only when approved | On demand; reported, not gated |
| Forgetting | FP-1 to FP-10 ([ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation)), including the byte scan | CI |
| Adversarial | Redaction vectors, injection transcripts, fence escapes, forged sources, admin operations attempted with an agent credential, a revoked admin key or no credential on the server's own Unix socket, replayed device proofs, forged and expired tokens, identity files with secrets, path validator, socket peers, spool files, oversized inputs, ambiguous refs and names | CI |
| Crash and recovery | Kill-9 loops, lease expiry, migration interruption, interrupted model download, interrupted forget job, spool replay; the LazyFS power-loss suite with its negative controls (Linux runners with `/dev/fuse`, about 10 minutes), each with the explicit cases of WAL creation, reopen after eviction, `wal_checkpoint(TRUNCATE)` followed by writes and `journal_size_limit` truncation | CI; the block-level metadata test (`dm-log-writes`, the same cases) on the reference runner |
| Performance | Per agent 10k/100k (1M from P2), fleet, concurrency, light CLI over the Unix socket and TLS (fresh processes, interleaved), model (2-thread query latency, tokens/s per background thread), pipeline, forgetting; Apple Silicon with `accelerate` | Nightly on the reference runner; phase exits |
| Integration (Agentic Org) | AO-1 to AO-12 | Agentic Org CI |

Model-dependent tests (embedding reference vectors, token parity, the vector path of the suites,
the binary-code gates) skip with a printed reason when the model is not cached, and **fail** with
`AGENT_MEMORY_REQUIRE_MODEL=1`, which CI sets wherever the model is cached and the reference runner
always sets ([evaluation §2](agent-memory-evaluation.md#2-harness)); no phase exit counts a run
that skipped them.

## 7. Risks

| Risk | Likelihood | Mitigation |
| --- | --- | --- |
| We own a ModernBERT port, and `candle`'s CPU path has rough edges (`candle-transformers` hard-codes GeGLU; `QTensor::quantize` ignores layout offsets; gemm re-packs weights every call; element-wise ops single-threaded) | medium | Pin `candle` exactly; the reference-vector test on every upgrade; f32 only, no quantization; upstream the activation fix and the quantize bug report; `ort` as the owner-selectable alternative |
| Embedding throughput (≥ 1,000 tokens/s per thread) bounds ingestion | high | Saving never waits for the embedding; vectors deferred to `reembed` jobs above the nominal load; `embedding.background_threads`; 512-token truncation |
| The model download is blocked (air-gapped machines, proxies, an unavailable mirror) | medium | Configurable mirrors verified by hash; `model install --from <file>`; hosts pre-seed the cache; degraded lexical + graph mode with progress and the fix in `status` |
| Turso, the owner's preferred engine, stays immature for our needs (FTS, `WITHOUT ROWID`, vector index, durability fixes) | medium | SQLite now; Turso behind the port with explicit entry criteria (§4, later milestone); the S-3 harness reruns per release |
| Keystores push the light CLI over its budget | low (S-5) | The file keystore and the keyring cache add 21 KB and no crate; TPM, which needs C libraries, is in the `agent-memory-keys` helper |
| Unsigned macOS builds have no non-exportable keys (owner decision, OQ-5) | certain (current scope) | Login-Keychain items with prompts for other binaries; a host sandbox or a server under its own OS user; the threat model says it plainly; the signed-builds milestone when the owner schedules it |
| A same-OS-user agent uses another agent's credentials, reads the store files or uses the owner admin key | high (standalone, without a sandbox) | By design the server isolates by credential only (round 18, AM-ADR-77); documented plainly ([access §8](agent-memory-access.md#8-threat-model)); audit with credential ids; real isolation through a host sandbox or a dedicated server user |
| Pseudonymisation misses a name variant | medium | Mention spans plus the residual pass over every text; FP-1 byte scan; the re-identification caveat stated |
| Harness hook names or payloads change | high | Versioned adapters, setup verifies the harness version, unknown payloads rejected clearly |
| Thousands of per-agent files exhaust descriptors or page cache | medium (S-7: descriptors fine, the page cache is the limit) | About 1,080 descriptors at 256 open with 64 readers; a fleet larger than RAM makes closed-store requests cold (+21 / 76 ms p50 / p95 on S-7's VM): cold opens budgeted separately, readers kept with recently used stores, prefetch on open, eviction off the request path, fleet bench in P1b on the reference runner |
| Many agents writing at once are fsync-bound | high while fsyncs are held by the CPU threads (S-7: 730 acks/s, ack p95 292 ms for 100 agents) | Durable commits off the CPU threads with many in flight: a `FULL` commit pool by default, the WAL-sync stage if the bench shows a clear gain; one writer per agent in the 100-agent bench; budgets re-measured on the reference runner's NVMe |
| The WAL-sync stage misses a metadata or inode case (design B) | medium if B is chosen | `PERSIST_WAL`, a directory fsync per new WAL inode, the `(st_dev, st_ino)` check, `syncfs` only on a dedicated file system; the explicit power-loss cases in LazyFS and `dm-log-writes`; design A stays the default unless B clearly wins |
| A schema migration that alters a large table stalls stores | high on SQLite (S-7: 1.6 s per 10k store, about 53 minutes for 2,000) | The migration style of [storage §13](agent-memory-storage.md#13-migrations-and-versioning): no `ADD COLUMN` on large tables, extension tables, stores served on the old schema where a step allows, per-table checks, backups only before rewrites |
| Appraisal weights mis-rank memories (salience noise) | medium | Bounded ranking factors; calibration with S6 and S8; weights are configuration |
| Identity changes too fast or from bad evidence | medium | Gates (projections, hooks and external-derived memories cannot satisfy them alone), lineage on every change, rate limits, probation, the weekly drift budget, the admin's change feed, edits and exact reverts |
| Self-reported emotion misused or anthropomorphized | medium | Calibration and caps; derived labels; primer and UI wording |
| Workers (local LLMs) produce poor or unstable output | high | Validator, recorded goldens, trust caps, quote checks, rule suggestions only, feedback and retraction; workers optional |
| Pipeline lag under bursts makes fresh memories invisible to graph and vector search | medium | Lexical at ack; priorities; back-pressure; `meta.pending`; S7 |
| Binary-code vector recall on real embeddings is lower than needed at 1M | occurred (S-6); **mitigated, measured at 1M** | S-6 on 1M real vectors: plain sign codes failed (0.848 at k' = 8k; 0.946 for questions even at k' = 32k); centred codes with k' = 32k give 0.977, and 0.969 for questions (worst 5 % of queries 0.86-0.88), 22.7 ms p95. The P2 gate re-reads it on the pinned fixture; larger stores or other models take k' = 64k (0.991 / 0.988, 28 ms), then a 2-bit second stage (153 MB per 1M) |
| FTS5 frequent-term queries at 1M (S-3: 122 ms p95 against 25 ms) | occurred (S-3, S-6); **mitigated; 1M mixed re-budgeted** | S-6: frequent terms out of the `MATCH`, scored in the core (-0.35 points NDCG@10; frequent-only 6.3 ms p95 at 1M); questions with non-frequent terms at 1M re-budgeted to ≤ 70 ms p95 (65.7 ms mixed, 68.8 ms rare-only, 300 questions). Small stores: a 500-row floor and absent terms dropped (the LongMemEval baseline). Residual: little headroom at 1M (the pruning engine's trigger); the core tokenizer must stay at parity with FTS5 (parity test) |
| Postgres `schema_per_agent` catalog costs earlier than expected | certain above ~1,000 agents; medium below (S-PG) | 1,000 agents per database as a ceiling; agent affinity and recycling by schemas touched (1.4 GiB per backend at 5,000 schemas without them); `max_locks_per_transaction` for whole-database dumps; export-stream per-agent backups (`pg_dump -n` took 29 s per agent at 1,000); `shared` when agents are created often (240 ms per `schema_per_agent` creation) and above 1,000 |
| Agentic Org does not approve shipping `agent-memoryd`, the hooks or the sandbox rule | medium | Out-of-process design; null adapter lets Agentic Org ship without it |
| Scope creep toward an agent runtime, shared knowledge base or richer access model | medium | Non-goals ([architecture §1.2](agent-memory-architecture.md#12-non-goals)); AM-ADR-26; two roles only (AM-ADR-37) |
