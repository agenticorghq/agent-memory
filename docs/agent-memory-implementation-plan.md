# agent-memory: implementation plan

Status: revised plan (review of 2026-12-02). Replaces the earlier "complete unabridged Rust source"
(part 03) and the code listings of parts 04-06: those listings were neither complete nor correct
([REVIEW F-06](REVIEW.md#3-findings)) and are superseded by the interfaces, module layout and tests
below. Owner decisions that block or shape this plan are in [REVIEW §6](REVIEW.md#6-open-questions-for-the-owner).

## 1. Where the code lives

**Recommended**: a separate repository `agent-memory` with its own Cargo workspace, CI and
releases. It matches "fully standalone", keeps its SQLite build independent of Agentic Org's, and
avoids changing Agentic Org's architecture non-negotiables (four binaries; SQL only in
`org-office-sqlite` and `org-host-sqlite`).

**Acceptable interim**: an independent workspace under `agent-memory/` in this repository, listed in
the root `Cargo.toml` `[workspace] exclude`, with its own `Cargo.lock` and CI job, and a test that
forbids any `org-*` dependency. Moving it out later is a `git subtree split`.

Either way, the Agentic Org side adds only the port, the adapter crate, catalogue rows, operator
commands and session hooks (§5), in this repository, following its own rules.

## 2. Crate and module layout

```
agent-memory/
  Cargo.toml                      # workspace; exact-pinned [workspace.dependencies]; edition 2021
  deny.toml  .gitleaks.toml  .github/large-files.allow
  crates/
    agent-memory-proto/           # serde types, catalogue, JSON Schema, errors, versions (no I/O)
    agent-memory-core/            # engine and ports (no SQL, no network, no async runtime)
    agent-memory-store-sqlite/    # Backend: rusqlite (bundled), FTS5, sqlite-vec (feature)
    agent-memory-store-memory/    # Backend: in memory
    agent-memory-store-postgres/  # Backend: postgres + pgvector (feature, P4)
    agent-memory-embed/           # Embedder adapters: candle | onnx | http; model install
    agent-memory-extract/         # worker loop, Extractor adapters: command | http; prompts
    agent-memory-server/          # CLI grammar, stdio and socket JSON lines, MCP
    agent-memory-platform/        # the only OS-conditional code (libc): peer uid, O_NOFOLLOW, modes
    agent-memory-testkit/         # conformance suite, fakes, fixtures, golden extractions, suites S1-S5
  apps/
    agent-memory/                 # main.rs ≤ 50 lines
    agent-memory-bench/           # evaluation harness
  migrations/{sqlite,postgres}/NNNN_name.sql
```

### 2.1 `agent-memory-proto`

```
src/lib.rs            narrow pub API
src/envelope.rs       Request, Response, Meta, ErrorBody
src/errors.rs         ErrorCode (closed list), retryability
src/version.rs        PROTOCOL_MAJOR, PROTOCOL_MINOR, EXTRACTION_SCHEMA, EXPORT_FORMAT
src/catalogue.rs      OpSpec { name, writes, min_trust, primary_field, use_when, help, examples, phase }
src/ops/{context,recall,check,get,list,remember,revise,forget,retain,trajectory,feedback,
         rule,note,watch,bank,extract,epoch,maintain,export,model,ingest}.rs   input and output types
src/extraction.rs     retain-extraction/1 types and prompt-input envelope
src/export.rs         export record types
src/schema.rs         JSON Schema generation (schemars, pinned) and the schema-snapshot test hook
```

### 2.2 `agent-memory-core`

```
src/lib.rs            pub use: Engine, EngineConfig, Caller, ports::*, storage::*, model::*
src/engine.rs         Engine::open, Engine::handle (the dispatcher entry)
src/dispatch/         decode.rs, limits.rs, authorize.rs (view, grants, trust), idempotency.rs, route.rs
src/model/            item.rs, bank.rs, node.rs, episode.rs, note.rs, watch.rs, space.rs, enums.rs (wire <-> int)
src/storage.rs        Backend, ReadTxn, WriteTxn, filters, StoreError (the storage port)
src/ports.rs          Embedder, Clock, IdSource, Workspace
src/redact.rs         redaction choke-point (+ redact_tests.rs with shared vectors)
src/sanitize.rs       model-facing text normalization
src/text/             name_key.rs, fts_query.rs, tokens.rs (estimator), glob.rs, minhash.rs
src/read/             context.rs, check.rs, list.rs, get.rs, recall/{spotting,generators,fusion,pack}.rs
src/write/            remember.rs, revise.rs, forget.rs, retain.rs, rules.rs, notes.rs, watch.rs,
                      trajectory.rs, feedback.rs, banks.rs
src/ingest/           validate.rs (V1-V15), apply.rs, entities.rs, extract_ops.rs (claim/renew/submit/fail)
src/upkeep/           purge.rs, retention.rs, reindex.rs, reembed.rs, consolidate.rs, anchors.rs, epochs.rs
src/render/           text.rs, xml.rs
src/utility.rs        Beta model and transitions
```

Each op module owns its logic and its unit tests (`<op>/tests.rs`); no op module imports another op
module; shared helpers live in `text/`, `model/`, `render/`. No file over 800 lines (1,000 hard cap).

### 2.3 Port signatures (core)

The storage port is specified in [storage §3](agent-memory-storage.md#3-storage-port). The others:

```rust
pub trait Embedder: Send + Sync {
    /// Identity: model, weights hash, dims, pooling, prefixes, truncation.
    fn space(&self) -> &EmbeddingSpaceSpec;
    fn max_batch(&self) -> usize;
    /// Unit-norm vectors of exactly `space().dims`, prefixes applied per purpose.
    fn embed(&self, purpose: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError>;
}
pub enum Purpose { Query, Document }

pub trait Clock: Send + Sync { fn now_ms(&self) -> i64; }

pub trait IdSource: Send + Sync {
    fn uuid_v7(&self, now_ms: i64) -> Uuid;
    fn token_128(&self) -> [u8; 16];
}

/// Workspace files for anchors and manifests. The implementation is the path choke-point:
/// beneath `root`, no `..`, no symlink escape, regular files only, bounded reads.
pub trait Workspace: Send + Sync {
    fn stat(&self, root: &WorkspaceRoot, rel: &RelPath) -> Result<FileStat, FsError>;
    fn read_bounded(&self, root: &WorkspaceRoot, rel: &RelPath, max: u64) -> Result<Vec<u8>, FsError>;
    fn walk(&self, root: &WorkspaceRoot, globs: &[Glob], limits: WalkLimits) -> Result<Vec<RelPath>, FsError>;
}
```

In `agent-memory-extract`:

```rust
pub trait Extractor: Send + Sync {
    fn extract(&self, input: &PromptInput, deadline: Instant) -> Result<RetainExtraction, ExtractError>;
    fn identity(&self) -> ExtractorId;   // { model, version } recorded on every item
}
/// The worker is a client of the engine's extraction ops, never a side door into storage.
pub fn run_worker(engine: &Engine, extractor: &dyn Extractor, opts: WorkerOpts) -> WorkerReport;
```

## 3. Engineering rules (adopted from the host repository)

- File size: production `.rs` ≤ 800 lines target, 1,000 hard cap, enforced by a ratchet test.
- `#![forbid(unsafe_code)]` in every crate except `agent-memory-platform` (libc calls) and one
  module of `agent-memory-store-sqlite` that registers sqlite-vec (`sqlite3_auto_extension`); each
  `unsafe` block carries a `SAFETY:` comment.
- One choke-point each for: dispatch, redaction, extraction validation, workspace paths, rendering.
- OS conditionals only in `agent-memory-platform` (a test greps for `cfg(target_os` elsewhere).
- Dependencies pinned exactly in `[workspace.dependencies]`; `cargo deny` and `gitleaks` in CI; no
  build-time or runtime downloads (models only through `model install`).
- No `tokio`, `clap` or `regex` in the default build; additions need a written budget note.
- Clippy `-D warnings`, `cargo fmt`, workspace tests on every change; dependency-closure test: no
  `org-*` crate ever.
- Size and dependency-count report per build in CI against [architecture §11](agent-memory-architecture.md#11-lightweight-and-local).

## 4. Phases

Sizing assumes one engineer with agents; phases P3a and P3b can run in parallel.

### P0 - Contract and skeleton (1-2 weeks)

Scope: workspace and CI; `proto` (envelope, errors, versions, catalogue, schemas for P0 ops);
`core` (engine, dispatcher, limits, authorization for local mode, redaction, sanitize, name keys,
`Clock`/`IdSource`); `store-memory`; `server` (CLI one-shot, `serve --stdio`, `--help`, `help`,
`schema`, `guide`); ops `hello`, `schema`, `bank.create|list`, `remember`, `get`, `forget`.

| Acceptance | |
| --- | --- |
| A0-1 | I-1, I-2, I-3, I-4, I-6 of [interfaces §10](agent-memory-interfaces.md#10-interface-acceptance-tests) pass |
| A0-2 | Redaction adversarial vectors (shared file) pass on `remember` text and on error messages |
| A0-3 | `remember` → `get` → `forget` round trip on the memory backend; tombstone present; dedupe on repeat |
| A0-4 | Dependency-closure test (no `org-*`), file-size ratchet, `forbid(unsafe_code)`, `cargo deny` green |

Out: SQLite, recall, extraction, embeddings.

### P1 - Local MVP (3-4 weeks)

Scope: `store-sqlite` with schema v1 and the migration runner; `status`, `context`, `recall`
(lexical + graph + episodes, no vectors), `check`, `list` (items, count, timeline, around, as-of),
`revise`, `retain` (store-only), `rule.add|list|retract`, `note.*`, `watch.*`, `bank.delete`,
`maintain check|reindex|vacuum|purge|retention|backup`, `export`, `import`; rendering and budgets;
conformance suite on memory and SQLite; bench harness with suites S1, S2, S5 and the 10k/100k
synthetic stores.

| Acceptance | |
| --- | --- |
| A1-1 | Conformance suite 100 % on memory and SQLite backends |
| A1-2 | Suites S1, S2, S5 pass their gates (SIR = 1.0, CLR = 0, conflict precision and recall = 1.0, unresolved honesty = 1.0) |
| A1-3 | Notes N-1..N-3 and I-10: `context` byte-identical for identical state; `append` semantics; commit folds |
| A1-4 | Export → import memory ↔ SQLite: identical canonical dumps; footer hash verified; tombstones respected |
| A1-5 | Migration fixture test (v0 test fixture → v1) and refusal of a newer store without writes (I-8) |
| A1-6 | Crash test: 50 kill-9 cycles during writes; integrity check passes; all acknowledged writes present |
| A1-7 | Budgets at 10k and 100k: `context` ≤ 10 ms, `check` ≤ 10 ms, lexical `recall` ≤ 30 ms p95 warm; CLI one-shot `recall` ≤ 60 ms p95 at 100k |
| A1-8 | Lean build ≤ 8 MB stripped; token estimator within +0/+30 % of a real tokenizer on the S3 corpus |
| A1-9 | Spike results recorded: FTS5 `contentless_delete` available in the pinned SQLite (else fallback implemented); sqlite-vec partition-key and delete behaviour confirmed for P2 |

Exit: the team's own agents use the standalone CLI in this repository (dogfood).

### P2 - Semantic recall and extraction (3-4 weeks)

Scope: `embed` (candle adapter, `model install|list|use`, spaces), vector generator and fusion,
`maintain reembed`; extraction ops (`extract.*`), validator V1-V15, entity resolution with LSH,
built-in worker with `command` extractor (and `http` behind a feature); trajectories and
`trajectory.resolve`; `rule.confirm` and rule proposals; suites S3 and S4 (trust and injection
parts); recorded-extractor golden files.

| Acceptance | |
| --- | --- |
| A2-1 | Queue Q-1..Q-4: claim exclusion, expiry reclaim with new token, stale submit refused and nothing applied, dead letters searchable but never surfaced as pending |
| A2-2 | S4 trust and injection: zero rules created by extraction; external evidence never above `external`; no supersession outside `current_items`; no writes outside the episode bank |
| A2-3 | S3: lexical + vector ≥ lexical-only + 10 points Recall@10 on the paraphrase subset; no NDCG regression on the rest |
| A2-4 | Re-embed: switch is atomic; no query compares vectors of two spaces; recall works throughout |
| A2-5 | Budgets: `recall` with exact vectors ≤ 60 ms p95 at 100k (excluding query embedding); query embedding p50/p95 recorded; default build ≤ 25 MB (or owner re-budget) |
| A2-6 | Entity resolution: LSH candidate query bounded (≤ 50); fixture precision ≥ 0.95 on name variants; short keys exact only |

### P3a - Agentic Org integration (3 weeks, Agentic Org repository)

See §5. Acceptance AO-1..AO-8.

### P3b - Daemon, utility, epochs, maintenance, MCP (3 weeks)

Scope: `serve --socket` (peer uid, modes), CLI forwarding; `feedback`, exposures, utility model;
`epoch.bump`; `maintain consolidate|anchors|requeue`; `ingest.manifests`; `mcp`; incremental export
(`--since`).

| Acceptance | |
| --- | --- |
| A3-1 | I-9 socket security; CLI forwards when a socket answers `hello` within 50 ms, otherwise opens the store |
| A3-2 | S4 utility and epochs: worked example of [recall §7](agent-memory-recall.md#7-utility-model) reproduced; eviction reversible; rules and facts never touched; stack-scoped bumps |
| A3-3 | Manifest indexer on this repository's workspace: correct crate graph incl. `[workspace.dependencies]` and target-specific tables; idempotent re-run; removed dependency superseded; path validator adversarial tests (symlink escape, FIFO, oversized file) |
| A3-4 | MCP tool definitions ≤ 1,500 tokens; tool calls produce the same results as the CLI |

### P4 - Scale and advanced (ongoing, each item independently)

| Item | Acceptance |
| --- | --- |
| Postgres backend (+pgvector, RLS) | Conformance 100 % with documented capability differences; migration fixture; multi-host claim test (`SKIP LOCKED`) |
| 1M-item scale (int8 vector index with f32 rescoring, or Postgres HNSW) | Budgets of [architecture §8](agent-memory-architecture.md#8-scale-envelope-and-performance-budgets) at 1M |
| Counterfactual upgrade auditor | Golden tests; principal-authored items only proposed; reversible |
| Role-bank promotion (explicit, approved) | No cross-project leakage in S4 isolation tests |
| Entity summaries (observations), optional scene clustering | Only if S3 shows a gain ≥ 2 points |
| Context kit crate (pruner, blob store, prefix builder) | Its own CHR/CWTL suite with a real tokenizer |
| External datasets (LongMemEval, BEAM) | Published baseline report |

Pull-forward options: MCP to P1 if standalone use in MCP harnesses is the priority (small);
Postgres to P3 if a shared deployment is needed before then.

## 5. Agentic Org increment (P3a)

Owned by an Agentic Org lead under `AGENTS.md` working mode; file ownership stated in the
increment's plan before code. Proposed files (placement subject to the lead and doc-68):

| Path | Change |
| --- | --- |
| `crates/org-office/src/memory/{mod.rs, ports.rs, policy.rs, features/*.rs, testkit.rs}` | `MemoryPort`, bank and view policy from membership, op features; fakes implementing only the port |
| `crates/org-memory-agent-memory/` (new) | Adapter: AMP over stdio, `hello` negotiation, in-flight map, timeouts, idempotency keys, error mapping, child supervision through `org-supervise`; `MemoryUnavailable` null adapter |
| `crates/org-command-catalogue/src/memory.rs` | `agent-os memory recall|remember|check|feedback|revise|forget|note|watch` rows |
| `apps/agentic-org/src/features/memory/*` | `agentic-org memory rule|review|forget|export|import|status|epoch` |
| `crates/org-session-instructions/` | Optional memory part in the standing prompt; fenced memory block in turn input |
| `crates/org-office-server/` | Composition: configured binary path → adapter, else null adapter; extraction worker using office providers |
| Workspace `Cargo.toml` | `agent-memory-proto` pinned in `[workspace.dependencies]` |
| Docs | `docs/cli-reference.md`, feature checklist row (parent `backlog/docs/doc-3`), feature area (doc-4) |

| Acceptance | |
| --- | --- |
| AO-1 | A managed session's standing prompt contains the memory part for its view; `etag` unchanged across turns when nothing changed |
| AO-2 | An agent's `agent-os memory` rule write is refused (`forbidden`); a person's `agentic-org memory rule add` succeeds and appears in the next session |
| AO-3 | An agent cannot read another agent's bank or a project it is not a member of (indistinguishable `not_found`) |
| AO-4 | Missing or incompatible binary: memory commands answer the mapped `unavailable`; sessions start unless `memory.required = true`, in which case they refuse with a clear error |
| AO-5 | Child crash mid-load: restart with backoff; no acknowledged write lost; retried writes deduplicated by idempotency key |
| AO-6 | Dependency closure of every Agentic Org binary excludes agent-memory's SQLite build, sqlite-vec and model runtimes |
| AO-7 | Retained turn text passes `org-redact` before leaving the office and agent-memory's redactor after; shared vectors pass on both |
| AO-8 | Contract test: allow-listed ops and mappings match the committed `agent-memory schema all` snapshot of the pinned version |

## 6. Test plan summary

| Layer | Tests | Runs |
| --- | --- | --- |
| Unit | Per op module; text utilities; utility math (worked example); minhash; glob; token estimator | CI |
| Contract | I-1..I-10; schema snapshot; help examples parse; envelope | CI |
| Conformance | Storage suite per backend ([storage §10](agent-memory-storage.md#10-backend-conformance-suite)) | CI (Postgres job in P4) |
| Suites | S1-S5 ([evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites)) | CI |
| Adversarial | Redaction vectors, injection transcripts, path validator, socket peer, oversized inputs, ambiguous refs | CI |
| Crash and recovery | Kill-9 loops, lease expiry, migration interruption | CI (SQLite) |
| Performance | Synthetic 10k/100k (1M in P4) | Nightly on the reference runner; phase exits |
| Integration (Agentic Org) | AO-1..AO-8 | Agentic Org CI |

## 7. Risks

| Risk | Likelihood | Mitigation |
| --- | --- | --- |
| sqlite-vec is pre-1.0 (format or API change, missing filter features) | medium | Vector index is derived and rebuildable; per-bank queries avoid relying on `IN` over partition keys; fallback: in-process brute force over `item_vectors` |
| candle and tokenizers exceed the size or dependency budget, or are slow on CPU | medium | `embed-onnx` or `embed-http` alternatives; owner re-budget; lexical-first default keeps the product usable |
| Pinned SQLite lacks FTS5 `contentless_delete` | low | External-content fallback (storage §5.2) |
| Local extraction models produce poor or unstable output | high | Validator, recorded golden tests, trust labels, review queue for proposals, utility feedback, retract; extraction is optional |
| Residual prompt injection (false facts stored with agent or external trust) | medium | Trust-labelled rendering, external fenced, conflict `warn` only, feedback and retraction, per-episode provenance for audits |
| Budgets missed on reference hardware | medium | Measured from P1; documented re-budget by the owner rather than silent drift |
| Agentic Org architecture changes (fifth binary, packaging, store location) not approved | medium | Out-of-process design keeps options open; null adapter lets Agentic Org ship without it |
| Scope creep back toward an agent runtime | medium | Non-goals in [architecture §1.2](agent-memory-architecture.md#12-non-goals); context kit isolated in its own crate |
