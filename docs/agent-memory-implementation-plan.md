# agent-memory: implementation plan

Status: plan (revision of 2026-12-02, rounds 2 and 3, see [REVIEW.md](REVIEW.md#current-decisions)).
It replaces the earlier code listings, which were neither complete nor correct
([REVIEW F-06](REVIEW.md#history-first-round-review)), with a crate layout, port signatures, phases
and acceptance tests. No production code exists yet.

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
    agent-memory-store-sqlite/     # Backend: file per agent, registry, FTS5, trigram, sqlite-vec
    agent-memory-store-memory/     # Backend: in memory
    agent-memory-store-postgres/   # Backend: schema_per_agent | shared (feature, P4)
    agent-memory-embed/            # candle embedder, model manifest, verification, cache
    agent-memory-extract/          # worker loop; extractor adapters; prompts
    agent-memory-server/           # frame listeners, host mode, spool ingestion, lifecycle, local principal auth,
                                   # hook payload adapters, service install, setup, admin, MCP
    agent-memory-grpc/             # gRPC + gRPC-Web edge (feature `grpc`, P3b); the only tokio user
    agent-memory-cli/              # light CLI library: generated tables, frame client, spool, help, primer
    agent-memory-platform/         # the only OS-conditional code (libc)
    agent-memory-testkit/          # conformance and plan suites, fakes, fixtures, goldens, suites S1-S11
  apps/
    agent-memory/                  # light CLI main.rs ≤ 50 lines
    agent-memoryd/                 # server main.rs ≤ 50 lines
    agent-memory-auth/             # macOS LocalAuthentication helper (principal authentication)
    agent-memory-bench/            # evaluation harness
  packaging/polkit/dev.agent-memory.policy   # Linux polkit action (auth_self)
  migrations/{sqlite,postgres}/{store,registry}/NNNN_name.sql
  models/MANIFEST.toml             # default model manifest (hashes) compiled into agent-memoryd
```

### 2.1 `agent-memory-core` modules

```
src/engine.rs          Engine::open, Engine::handle (the dispatcher entry)
src/dispatch/          decode, limits, authorize (agent binding, trust, principal auth, grants, fan-out), idempotency, route
src/runtime/           store_manager (LRU, idle close), lanes (writer lanes, group commit, side effects), caches, scheduler
src/model/             memory, node, source, enums (wire <-> int)
src/model/appraisal/   channels, calibration, combine (noisy-OR, caps), labels, tagging
src/model/activation.rs   base-level activation, Petrov approximation, tiers, tier_check_at
src/model/identity/    promotion gates, governance, self_model rendering, drift accounting
src/storage.rs         the storage port (storage §5)
src/ports.rs           Embedder, Clock, IdSource, Workspace, PrincipalAuthenticator
src/redact.rs  src/sanitize.rs
src/text/              name_key, fts_query, tokens (estimator), glob, trigram
src/read/              context, check, list, get, about, relations,
                       recall/{spotting, generators, spread, fusion, pack}
src/write/             intake, remember, capture, reflect, revise, forget, rules, notes, watch,
                       trajectory, feedback, agents, sources, entities
src/pipeline/          encode, appraise, link, consolidate, jobs (row_version checks)
src/ingest/            validate (V1-V18), apply, entities, worker_ops (claim, renew, submit, fail)
src/upkeep/            decay, replay, promote, purge, retention, reindex, reembed,
                       consolidate_entities, anchors, epochs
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
    fn state(&self) -> EmbedderState;                 // Loading | Ready | Unloaded | Failed(reason)
    /// Unit-norm vectors of exactly `space().dims`; prefixes applied per purpose.
    fn embed(&self, purpose: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError>;
}
pub enum Purpose { Query, Document }

pub trait Clock: Send + Sync { fn now_ms(&self) -> i64; }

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

/// Local principal authentication (server and CLI §5.2). Implementations: macOS helper,
/// polkit, different-uid helper, or `None`, which yields `principal_unverified`.
pub trait PrincipalAuthenticator: Send + Sync {
    fn authenticate(&self, peer: &PeerCredentials, op: &OpSummary, deadline: Instant) -> AuthOutcome;
}
pub enum AuthOutcome { Verified, Denied, Unavailable }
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
- `#![forbid(unsafe_code)]` in every crate except these, each `unsafe` block with a `SAFETY:`
  comment and listed in `.github/unsafe.allow`:

| Where | Why |
| --- | --- |
| `agent-memory-platform` | libc calls: peer credentials, `launch_activate_socket`, `O_NOFOLLOW` opens, `flock`, `RLIMIT_NOFILE`, thread priority |
| One module of `agent-memory-store-sqlite` | Registering sqlite-vec with `sqlite3_auto_extension` |
| One module of `agent-memory-embed` | Memory-mapping verified, read-only model weights (`candle` safetensors mmap) |
| `apps/agent-memory-auth` | LocalAuthentication through the Objective-C runtime |

- No `regex` in our code; the one dependency exception is `fancy-regex`, pulled by `tokenizers`
  inside `agent-memory-embed` only (a closure test checks that no other crate depends on a regex
  engine).
- One choke-point each for: dispatch, redaction, model-output validation, workspace paths, rendering
  (including the memory fence), principal authentication, and writes to an agent store (its lane).
- OS conditionals only in `agent-memory-platform` (a test greps for `cfg(target_os` elsewhere), plus
  the macOS-only `apps/agent-memory-auth`.
- Dependencies pinned exactly; `cargo deny` and `gitleaks` in CI; no build-time or runtime downloads
  (the model ships with the distribution; `model install --fetch` is explicit).
- No `tokio` outside `agent-memory-grpc`; no `clap`; additions need a written budget note.
- Dependency-closure tests: no `org-*` crate anywhere; the light CLI's closure excludes SQLite,
  `candle`, `tokio`, `hyper`, `serde_json`; Agentic Org's adapter closure (via `agent-memory-proto`
  with default features) excludes SQLite, `candle`, `tokio`.
- Generated code committed; a test regenerates and diffs; the protobuf compatibility gate and the
  IDL self-consistency test (I-14) run on every change.
- Clippy `-D warnings`, `cargo fmt`, workspace tests on every change; size and dependency-count
  report per build against [architecture §11](agent-memory-architecture.md#11-lightweight-and-local).

## 4. Phases

Sizing assumes one engineer with agents. **MVP = P0 + P1a + P1b**: a standalone agent memory that
agents use every day. Dogfooding starts at the P1a exit. Every suite has a subset per phase
([evaluation §4.1](agent-memory-evaluation.md#41-suite-subsets-by-phase)); a phase exit gates only
its subset.

### Spikes (results recorded in REVIEW)

| Id | When | Question | Decision rule |
| --- | --- | --- | --- |
| S-1 | P0 | Light CLI: AMP frame client vs `tonic` gRPC client (size, crates, exec-to-exit latency) | Frame unless gRPC meets the same budgets ([server and CLI §4.6](agent-memory-server-and-cli.md#46-why-a-frame-and-not-grpc-for-the-light-cli)) |
| S-2 | P0 | `candle` + `granite-embedding-97m-multilingual-r2`: reference parity, latency, throughput, RSS | Gates of [server and CLI §9.2](agent-memory-server-and-cli.md#92-runtime); fallbacks in the stated order |
| S-3 | P0 | Bundled SQLite: FTS5 `contentless_delete` and `trigram`; sqlite-vec `bit` vectors, deletes, rebuilds; open cost per store; fd and memory use with 2,000 files; graph hop cost | Features present (else the documented fallbacks); open cost ≤ 3 ms; hop within the §10.1 target |
| S-4 | P0 | Socket activation on macOS (launchd) and Linux (systemd `--user`); idle exit; first call after restart within the 2 s `HelloOk` wait | Works without root on both; documented fallback to foreground `serve` |
| S-5 | P0 | Local principal authentication: the macOS helper (LocalAuthentication) and polkit `pkcheck` from a server process, prompt shown to the person, not answerable through a pty | Works on both; where unavailable, `principal_unverified` |
| S-PG | P4 (or when Postgres is pulled forward) | Postgres `schema_per_agent` at 100 / 1,000 / 5,000 agents (catalog, backend memory, `pg_dump`, create time, migrations) | Confirms or moves the 1,000-agent threshold ([storage §8.1](agent-memory-storage.md#81-layout-strategies)) |

### P0 - Contract, transport and skeleton (2 weeks)

Scope: workspace and CI; the protos of [interfaces §14](agent-memory-interfaces.md#14-full-idl-agentmemoryv1)
compiled, `agent-memory-codegen`, the compatibility gate and the IDL self-consistency test;
`agent-memory-proto` (types, envelopes, frame codec, AMP-JSON); `core` skeleton (dispatcher, limits,
agent binding and trust, redaction, sanitize, the memory fence, name keys, store manager and writer
lanes over the memory backend); `store-memory`; `server` (local socket, host socket and token-only
agent socket, single-instance lock, peer uid); `cli` (generated tables, configured agent id, frame
client, `--help`, `help`, `primer`, offline spool); operations `hello`, `schema`, `remember`
(intake only), `get`, `forget` (refs), `agent create|list`; spikes S-1 to S-5.

| Acceptance | |
| --- | --- |
| A0-1 | I-1 to I-4, I-6, I-13, I-14 of [interfaces §13](agent-memory-interfaces.md#13-interface-acceptance-tests); SC-1 to SC-5, SC-7, SC-13 of [server and CLI §12](agent-memory-server-and-cli.md#12-acceptance-tests) |
| A0-2 | Redaction adversarial vectors (shared file) pass on gists, details and error messages |
| A0-3 | `remember` → `get` → `forget` round trip on the memory backend; tombstone present; two agents never see each other's memories; no agent id configured → fail closed with the setup command |
| A0-4 | Closure tests, unsafe allow-list, file-size ratchet, `cargo deny` green; light CLI size and per-call budgets measured |
| A0-5 | Spike reports S-1 to S-5 recorded with decisions |

### P1a - Live memory: remember, recall, rules (4 weeks)

Scope:
- SQLite backend (file per agent, registry, schema v1, lazy migrations), store manager, writer lanes
  with group commit and short background transactions, caches; conformance suite and plan tests for
  the hot queries P1a uses.
- Live write path: intake, acknowledgement, stages `encode` (with the bundled model), `link`
  (exact and identity resolution, claim and mention edges, dedupe, supersession) and `consolidate`
  (tiers `hot` and `warm` only), jobs with `row_version` checks, back-pressure, rate limits,
  idempotency, `meta.pending`. No staging: lessons and preferences are `active` at intake.
- Default embedding model bundled and verified (S-2 outcome); `model list|install|use|gc`.
- Reads: `recall` (lexical with oversampling, vector, spreading activation; factors T, C, S, B),
  `context` (primer, rules, notes; fenced), `check` (no per-node cap, truncation → `unknown`),
  `about` and `relations` with exact and identity resolution, `list`, `get`, `status`.
- Writes: `remember`, `forget` (retract, purge, agent-wide), `revise`, `rule add|retract|list` with
  local principal authentication (S-5 outcome), `note …` with per-session deltas, `watch …`,
  `agent create|delete|detach|attach`.
- `export`, `import`; `maintain check|reindex|vacuum|purge|retention|backup`; `service install`,
  `setup --harness`; graceful shutdown; idle exit; the `memory_events` outbox written.
- Suites: the P1a subsets; bench at 10k and 100k per agent.

| Acceptance | |
| --- | --- |
| A1a-1 | Conformance suite and the P1a plan tests 100 % on memory and SQLite, including deletion under the foreign-key actions and concurrent note sessions |
| A1a-2 | S1, S2 (with the high-fan-out fixture), S5 P1a subsets: rule recall 1.0, CLR 0, conflict precision and recall 1.0, unresolved honesty 1.0, check completeness 1.0 |
| A1a-3 | S3 P1a subset: lexical + vector ≥ lexical-only + 10 points Recall@10 on paraphrases; S11 P1a subset |
| A1a-4 | S7 P1a subset; budgets at 10k and 100k ([architecture §8](agent-memory-architecture.md#8-performance-budgets)); `remember` end to end ≤ 10 ms p95 on Linux, ≤ 20 ms on macOS |
| A1a-5 | Export → import memory ↔ SQLite identical; detach, copy, attach an agent between data roots |
| A1a-6 | Crash test: 50 kill-9 cycles during a multi-agent write loop; every acknowledged write present once |
| A1a-7 | SC-6, SC-8, SC-9, SC-12; interfaces I-5, I-7 to I-10, I-15; `context` byte-identical for identical state |

Exit: the team's own agents use `agent-memory` daily (dogfood) on their machines.

### P1b - Appraisal, decay, capture (3 weeks)

Scope: appraisal and emotions (every deterministic channel, self-report calibration per agent and
caps, emotion labels, tag windows, re-appraisal on late outcomes); activation, tiers including
`cold`, the decay sweep, detail archiving by salience, factors R and I in ranking; `capture` (host
socket events and local harness hooks with the `claude-code/1` and `codex/1` adapters); `feedback`
and `reflect` (record mode) as use events; read side effects; `forget --person` with
`identity_index`; `rule apply` and `rule retract --key` with `rule_index`; `entity link`; `identity
show|add` (principal-authored core memories rendered as the self-model); `about` relationship and
appraisal sections; fleet bench.

| Acceptance | |
| --- | --- |
| A1b-1 | S6 gates (inflation delta ≤ 0.05, symmetry gap ≤ 0.02, external cap, hook factor between self-report and system) |
| A1b-2 | S8 P1b subset: retention curves within ±10 %; shown-not-used does not strengthen; S3 with R and I ≥ without − 1 point |
| A1b-3 | S7 P1b subset (capture, side effects under load); S10 P1b subset (hook capture trust) |
| A1b-4 | Interfaces I-11, I-12; `forget --person` reaches every store that knows the person and leaves no dangling rows |
| A1b-5 | Fleet bench of 2,000 agents within budgets; engine capacity ≥ 2,000 acks/s for one agent with rate limits raised |

### P2 - Consolidation, extraction and documents (4-5 weeks)

Scope: worker protocol (`extract claim|renew|submit|fail`) on `pipeline_jobs`; validator V1-V18;
built-in worker with the `command` extractor (`http` behind a feature); episode extraction
(`episode-extraction/1`), including people's feedback; document projections (`source read|changed`,
`projection/1`, trust caps, stale marks, re-reading, rule adoption with the quote check, `about
<document>`, `list --source`); reflection (`reflect` prompt mode; background `reflection/1`);
replay; fuzzy entity resolution by trigram, `entity merge`, `review`; trajectories and staging with
`trajectory resolve`; utility model (factor U); epochs, quarantine and auto-restore; `rule confirm`;
evidence-excerpt copying before transcript purge; 1M scale (binary hot index, cold binary codes for
`--deep`).

| Acceptance | |
| --- | --- |
| A2-1 | Job queue: claim exclusion, lease expiry and reclaim, stale submit refused and nothing applied, dead jobs requeued |
| A2-2 | S4 and the S10 P2 subset: no rule from extraction; no active rule from a document without an exact quote of hash-verified text; paraphrased projections stay `agent`; nothing from external messages above `external`; no supersession outside the provided refs |
| A2-3 | S8 complete (reflection threshold, replay); S1 supersession by re-reading |
| A2-4 | Entity resolution precision ≥ 0.95 on name variants; persons and agents never merged without identity or a principal |
| A2-5 | Budgets at 1M memories / 100k entities per agent, including `--deep`; recall@10 with `bit` + rerank ≥ 0.95 of exact |
| A2-6 | Utility worked example reproduced ([recall §11](agent-memory-recall.md#11-utility-model)), U continuous at the first rating; eviction reversible; epoch bumps leave rules, facts, preferences and core memories untouched; suspect lessons auto-restore on helpful use |

### P3a - Agentic Org integration (3 weeks, Agentic Org repository)

See §5. Acceptance AO-1 to AO-11.

### P3b - Identity, events, remote access (4 weeks)

Scope: automated core-memory promotion with all gates, probation, approvals, `identity
approve|reject|revert|explain`, demotion cascades, drift accounting; `subscribe` (frame and gRPC
streaming); `agent-memory-grpc` (TLS, bearer tokens, mTLS, gRPC-Web), `token create|list|revoke`,
`session bind` and the agent socket; `admin search` fan-out; MCP bridge; manifest indexer;
`maintain consolidate|anchors|requeue`.

| Acceptance | |
| --- | --- |
| A3-1 | S9 gates (drift ≤ max(2, ⌊0.2 × core set size⌋) per week, explainability, exact revert); S10 complete (poisoning success 0 in host and token modes) |
| A3-2 | I-12 event stream; resume without loss or duplicates across a restart |
| A3-3 | SC-11 gRPC; tokens scoped to one agent cannot read another; fan-out only with the grant |
| A3-4 | MCP tool definitions ≤ 1,500 tokens; results identical to the CLI |
| A3-5 | Manifest indexer on this repository's workspace: correct crate graph, idempotent re-run, path-validator adversarial tests |

### P4 - Scale and advanced (ongoing, each item independent)

| Item | Acceptance |
| --- | --- |
| Postgres backend, both layouts, S-PG | Conformance and plan suites 100 % in both layouts (FORCE RLS, non-owner role, advisory-lock single writer across servers); online layout migration under writes; threshold confirmed |
| Personalized PageRank option | Adopted only if S3 improves by ≥ 2 points NDCG@10 within budget |
| Counterfactual upgrade auditor | Golden tests; principal-authored lessons only proposed; reversible |
| Chunked detail embeddings; `tract` / int8 embedder | S3 gain or footprint gain, measured |
| External datasets | Published baseline report |

Pull-forward options: MCP to P1a (small) if MCP harnesses are the priority; Postgres to P3b if a
shared deployment is scheduled.

### v2 - UI

The visual memory UI ([UI vision](agent-memory-ui-v2.md)) builds on the v1 event stream, stable ids,
appraisal fields and graph queries; no server redesign is expected.

## 5. Agentic Org increment (P3a)

Owned by an Agentic Org lead under that repository's working mode; file ownership stated in the
increment's plan before code. Proposed files (placement subject to the lead):

| Path | Change |
| --- | --- |
| `crates/org-office/src/memory/{mod.rs, ports.rs, policy.rs, features/*.rs, testkit.rs}` | `MemoryPort`, authority policy (who may read an agent's memory), op features, fakes |
| `crates/org-memory-agent-memory/` (new) | Adapter: AMP frame client over the host socket with the host token (blocking, thread-based, like `org-client`), `hello` negotiation, timeouts, idempotency keys, `json_request` forwarding for `invoke`, error mapping; `MemoryUnavailable` null adapter |
| `crates/org-office-server/` | Composition and supervision of `agent-memoryd --host-mode` through `org-supervise`; host socket and token in the office's private runtime directory; capture hooks; the worker using office providers; document text for projections |
| Managed-agent sandbox profiles | Deny the office's private runtime directory (host socket, host token) to agents |
| HR (hire, offboard) | `agent create` on hire; `agent delete` (archive) on offboarding; `entity link` for members, teams, projects |
| `crates/org-command-catalogue/src/memory.rs` | `agent-os memory remember\|recall\|about\|relations\|reflect\|forget\|check\|note\|watch` |
| `apps/agentic-org/src/features/memory/*` | `agentic-org memory rule\|identity\|review\|about\|forget\|export\|import\|status\|agent\|search` (each maps to one AMP operation) |
| `crates/org-session-instructions/` | Memory part of the standing prompt (`context`); the turn's `recall` text, already fenced |
| Workspace `Cargo.toml` | `agent-memory-proto` pinned, default features off |
| Docs | `docs/cli-reference.md`; feature checklist row and feature area in the parent project |

| Acceptance | |
| --- | --- |
| AO-1 | A managed session's standing prompt contains the agent's rules, self-model and notes; `etag` unchanged across turns when nothing changed |
| AO-2 | An agent's rule write is refused; a person's `rule add --agent @x` appears in that agent's next session; `--team` makes the office call `rule apply` as that person for every member agent, and a retraction removes it from all |
| AO-3 | An agent cannot read another agent's memory (indistinguishable `not_found`); its manager can, through `agentic-org memory` |
| AO-4 | Missing or incompatible `agent-memoryd`: memory commands answer the mapped `unavailable`; sessions start unless `memory.required = true` |
| AO-5 | `agent-memoryd` crash under load: restart with backoff; no acknowledged write lost; retries deduplicated |
| AO-6 | Dependency closure of every Agentic Org binary excludes agent-memory's SQLite, `candle` and `tokio` |
| AO-7 | Captured turn text passes `org-redact` before leaving the office and agent-memory's redactor after; shared vectors pass on both |
| AO-8 | Contract test: allow-listed operations match the committed descriptor snapshot of the pinned version |
| AO-9 | Capture: a CI failure and a person's praise become `system` and `principal` signals; the corresponding memories' salience reflects them |
| AO-10 | `agent-os memory about @alice` resolves the person through the member identity; sub-agents of a managed session write to the same agent store with their own session ids |
| AO-11 | From inside a managed agent's sandbox, the host socket and host token are unreachable; the server accepts no peer-uid-only caller |

## 6. Test plan summary

| Layer | Tests | Runs |
| --- | --- | --- |
| Unit | Per module; text utilities; appraisal math; activation; utility (worked example, continuity); trigram Jaccard; glob; token estimator | CI |
| Contract | I-1 to I-15; generated-code diff; compatibility gate; IDL self-consistency; help examples; AMP-JSON goldens | CI |
| Server and CLI | SC-1 to SC-13 | CI (socket activation and principal authentication on macOS and Linux runners) |
| Conformance and plan | Storage suites per backend ([storage §15](agent-memory-storage.md#15-conformance-and-plan-suites)) | CI (Postgres job from P4) |
| Quality suites | S1-S11 by phase subset ([evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites)) | CI |
| Adversarial | Redaction vectors, injection transcripts, fence escapes, forged sources, pty-driven principal operations, path validator, socket peers, spool files, oversized inputs, ambiguous refs and names | CI |
| Crash and recovery | Kill-9 loops, lease expiry, migration interruption, spool replay | CI (SQLite) |
| Performance | Per agent 10k/100k (1M from P2), fleet, concurrency, light CLI, model, pipeline | Nightly on the reference runner; phase exits |
| Integration (Agentic Org) | AO-1 to AO-11 | Agentic Org CI |

## 7. Risks

| Risk | Likelihood | Mitigation |
| --- | --- | --- |
| `candle`'s ModernBERT path does not match the reference or misses latency or RSS budgets | medium | Spike S-2 with fallbacks (multilingual-e5-small on `candle`; `tract` int8); budgets re-set by the owner in writing |
| Model data (~200 MB) is unwelcome in some installs | medium | Owner decision OQ-1; compressed archives; one shared model cache per data root. No model-less server package (the model is a hard dependency) |
| OS user authentication unavailable on headless machines | medium | `principal_unverified` semantics; host mode for real isolation; S-5 |
| Harness hook names or payloads change | high | Versioned adapters, setup verifies the harness version, unknown payloads rejected clearly |
| Thousands of per-agent files exhaust descriptors or page cache | medium | Store manager LRU, cache division, idle close, fleet bench in P1b |
| Appraisal weights mis-rank memories (salience noise) | medium | Bounded ranking factors; calibration with S6 and S8; weights are configuration |
| Identity changes too fast or from bad evidence | medium | Gates (projections, hooks and unverified principals cannot satisfy them alone), rate limits, probation, principal approvals, drift gate, revert |
| Self-reported emotion misused or anthropomorphized | medium | Calibration and caps; derived labels; primer and UI wording |
| Workers (local LLMs) produce poor or unstable output | high | Validator, recorded goldens, trust caps, quote checks, proposals for rules, feedback and retraction; workers optional |
| Pipeline lag under bursts makes fresh memories invisible to graph and vector search | medium | Lexical at ack; priorities; back-pressure; `meta.pending`; S7 |
| sqlite-vec pre-1.0 changes | medium | Vector index is derived and rebuildable; fallback in-process scan over canonical vectors |
| Postgres `schema_per_agent` catalog costs earlier than expected | low | `shared` layout and online migration; S-PG spike |
| Agentic Org does not approve shipping `agent-memoryd`, the hooks or the sandbox rule | medium | Out-of-process design; null adapter lets Agentic Org ship without it |
| Scope creep toward an agent runtime or shared knowledge base | medium | Non-goals ([architecture §1.2](agent-memory-architecture.md#12-non-goals)); AM-ADR-26 |
