# agent-memory: architecture review (2026-12-02)

Reviewer role: principal architect. Inputs: REQ-01 (commit `794c28c12`), the master specification
and parts 00-06 as imported from Google Docs in commit `5eafcbd54` (`docs: add agent-memory tech
specs`), and the host
repository's conventions (`AGENTS.md`, `.agents/rules/architecture-and-layout.md`,
`.agents/rules/rust-security-and-modularity.md`, `docs/architecture/feature-ports.md`, `org-command`,
`org-redact`, `org-session-instructions`, `org-store`, `org-host-sqlite`).

Output: this ledger, an amended [REQ-01](requirements/req-01-agent-memory-and-epistemic-storage-kernel.md),
and a smaller revised doc set ([README](README.md)). The earlier documents are removed from the tree;
they remain in git history at `5eafcbd54`.

## 1. Verdict

The earlier design has strong ideas worth keeping: bi-temporal validity, authority tiers with
provenance, transitive rule checks with path traces, staging until verified, discounted utility,
upgrade quarantine, a single-file local default and deterministic tests. It was not implementable as
written: it mixed an agent runtime into the memory service, let callers assert their own trust,
claimed performance and benchmark numbers that cannot hold, had no integration contract or storage
abstraction, and presented code as complete that contradicts the schema and itself. The revision
keeps the ideas, defines the contracts, removes or defers what does not serve the owner's priorities
(stable, scalable, local, efficient, lightweight, easy for agents), and turns claims into measured
gates.

## 2. Severity scale

- **Critical**: would make the system unsafe or unbuildable as specified.
- **High**: would cause wrong results, data exposure or a failed integration.
- **Medium**: would cause poor performance, poor usability or significant rework.
- **Low**: clarity and hygiene.

## 3. Findings

Locations refer to the earlier files: REQ = requirements (commit `794c28c12`), M = master and
P00-P06 = parts 00-06 (commit `5eafcbd54`).

| Id | Sev | Location | Issue | Resolution |
| --- | --- | --- | --- | --- |
| F-01 | Critical | REQ §1 Subsystems 1-2, §User Experience; M §1.2; P01 §2; P03 §2 | Scope: the "memory kernel" includes an agent runtime (orchestrator, Zone 1/2 prompt assembly, KV-cache management, tool-output pruning, `tokio::spawn` delegate pool). A plugin cannot control the prompts or caches of Claude Code or Codex, which are Agentic Org's managed runtimes, and Agentic Org already assembles prompts in static-to-volatile order (`org-session-instructions`). | Memory service only. `context` returns a pinned block with an `etag` for hosts' stable prefixes; delegate pool removed; pruner and blob store deferred to an optional context kit. [Architecture §1.2](agent-memory-architecture.md#12-non-goals), RC-1 |
| F-02 | Critical | REQ §5 `retain --trust-ring <0..3>`; P04 `cli.rs` `Retain.trust_ring`; P05 `enqueue_episode_persistent` | Trust is self-asserted: any caller can claim "authenticated human principal" and create or revoke Tier 0 invariants. | Trust from the transport: host mode trusts the host-asserted caller on a private channel; local mode treats CLI callers as `agent`, principal-only ops need terminal confirmation; per-message source trust in episodes. [Interfaces §2.3](agent-memory-interfaces.md#23-caller-view-and-trust), RC-2 |
| F-03 | Critical | P04 `apply_retain_payload_safely` step 3 | Ontology links are inserted at `authority_tier = 3` regardless of the input ring, so untrusted external content writes fact-level structural edges that can drive hard blocks (or hide conflicts). | Structural edges carry evidence trust; paths through external edges yield `warn`, never `block`. [Recall §4](agent-memory-recall.md#4-conflict-check) |
| F-04 | High | REQ §1 S4; M §1.2; P01 §3; P05 §4, RT-02 | Embedding spaces conflated: BGE-small (384) and Nomic v1.5 truncated to 384 are treated as interchangeable because the dimensions match; no model identity, no task prefixes (Nomic requires them), no re-embedding plan; the "norm ≈ 0.7071" claim assumes uniform energy, which Matryoshka models do not have. | `embedding_spaces` with model, weights hash, dims, pooling, prefixes, truncation; vectors never compared across spaces; atomic re-embed migration. [Storage §5.2](agent-memory-storage.md#52-ddl-schema-version-1), [ingestion §12](agent-memory-ingestion.md#12-maintenance) |
| F-05 | High | REQ §6 KPIs; M §1.1; P00 §1 table; P01 §1; P06 §2 | Unrealistic claims: "8-15 ms p95 at 100k+ nodes, exact SIMD scan, Recall = 1.0" (500k × 384 f32 vectors is 768 MB scanned per query; query embedding alone costs 5-30 ms; a CLI cold start loads the model); "sub-2 ms gate"; "70-90 % token reduction", "85-95 % KV hit rate" (properties of a harness, not of memory); "95 %+ on LongMemEval-M and BEAM" (above published results; those datasets have no edge-level ground truth). | Per-op budgets by scale and mode, measured at phase exits; external datasets tracked, not gated. [Architecture §8](agent-memory-architecture.md#8-scale-envelope-and-performance-budgets), [evaluation §1](agent-memory-evaluation.md#1-policy), RC-5 |
| F-06 | High | P03 (title "complete unabridged"), P04, P05 code | The code is neither complete nor consistent: types defined twice across files (`AuthorityTier`, `MemoryLifecycleState`), `assimilate_into_centroid` imported from a module that does not define it, the P03 bootstrap schema omits the vector, episode, working-memory and blob tables that M and the other parts use, `compute_sha256_hex` keeps 8 bytes (64 bits) while columns and the CLI say SHA-256, provenance stamped with `WHERE created_at_ms = now_ms` (tags unrelated rows), `working-memory append` not implemented (fold replaces), `String` errors, `expect` on open, PID leases. | Replaced by trait and module specifications and a test plan; no pretend-complete code. [Implementation plan](agent-memory-implementation-plan.md) |
| F-07 | High | M §3; P00 §2; P03 bootstrap | FTS sync triggers delete with `WHERE edge_id = old.id` on an `UNINDEXED` column: a full FTS scan on every update, O(n) writes at scale. | Contentless FTS5 keyed by the item rowid with `contentless_delete` (fallback: external content). [Storage §5.2](agent-memory-storage.md#52-ddl-schema-version-1) |
| F-08 | High | P00 §3C; P02 closer 2; P03 canary 3; P04 invalidation | Temporal model contradicts itself: supersession sets both `invalid_at_ms` (world time) and `expired_at_ms` (transaction time); expired rows are purged from FTS and vector indexes, yet closer 2 and "point-in-time recovery" rely on lexical search of exactly those rows. | Supersede vs retract defined separately; FTS covers history, vectors current only; as-of supported by lexical, graph and structured queries. [Architecture §2.1](agent-memory-architecture.md#21-item-status-and-time) |
| F-09 | High | P00 §3B; P03 `check_transitive_sovereign_conflicts`; P04 `resolve_or_upsert_node` | Isolation and scale: the conflict CTE joins nodes by `lower(name)` with no bank filter (every bank in the file, no usable index), P03 hard-codes `'global_org'`, alias lookups reach `global_org` from any bank; all tenants share one file separated by a column. | Store per tenant; every read takes a `BankSet`; indexed `name_key` per bank; view-scoped resolution; grants in one dispatcher. [Storage §3](agent-memory-storage.md#3-storage-port), [architecture §10](agent-memory-architecture.md#10-multi-tenancy-and-isolation) |
| F-10 | High | P05 §2-5; REQ §3 Subsystem 3 | Secrets and privacy: raw transcripts and tool outputs stored verbatim; no redaction, retention or hard delete; queued and dead-lettered transcripts re-injected unbounded into every prompt (`format_persistent_in_flight_xml` selects status 4). | Redaction choke-point before persistence; episode retention; `forget`; no transcript injection; dead letters never surfaced. [Ingestion §2-4](agent-memory-ingestion.md#2-redaction-choke-point), RC-6 |
| F-11 | High | P04 §4; P05 §6 | No integration contract: CLI enums without envelope, errors, versioning or schema; the daemon socket has no authentication; the CLI "spawns a detached background process". | AMP contract, error model, versioning, transports, socket peer-uid check, no background spawning; Agentic Org port and adapter. [Interfaces](agent-memory-interfaces.md) |
| F-12 | High | all SQL | Storage hard-wired to SQLite (recursive CTE, `vec0`, FTS5 and four-way RRF in one statement): Postgres or a test backend means a rewrite. | Storage port with primitives; fusion, graph walk and policy in the core; three backends; capability matrix. [Storage](agent-memory-storage.md), RC-9 |
| F-13 | Medium | P05 §5 | Leases keyed by PID (not unique across hosts or containers, reused), fixed 60 s lease shorter than local-model extraction of long episodes, no heartbeat, non-idempotent apply; the RT-04 ledger claims an atomic `UPDATE ... RETURNING` the code does not use. | Random lease tokens, renew, idempotent lease-guarded apply, backoff, dead letter. [Ingestion §4](agent-memory-ingestion.md#4-queue-and-leases) |
| F-14 | Medium | REQ §3.9; P00 §4; P03 `bandit_2pc.rs` | Utility: no definition of who supplies the attribution `a_m`; `n_eff = (α + β) − 3` is not an observation count once discounting applies; "Tier 2/3" vs `authority_tier <= 2` naming invites errors; hard eviction on three noisy losses. | Exposure logging and explicit feedback define credit; `u_obs` counter; preferences and heuristics only; soft, reversible eviction; calibration in P3. [Recall §7](agent-memory-recall.md#7-utility-model) |
| F-15 | Medium | REQ §3.4, §3.8; everywhere | Inverted double numbering (Tier 0 = `authority_tier` 4, Tier 3 = 1) plus ring numbers: error-prone for implementers and opaque to agents. | Named enums on the wire (`rule | fact | preference | heuristic`, `principal | system | agent | external`); integers only inside storage. RC-3 |
| F-16 | Medium | P00 §3B; P03 canary 1 | The conflict check returns "no conflicts" for unknown entities (false assurance); traversal fan-out unbounded; name joins explode. | `unresolved` list and `unknown` verdict; caps on depth, fan-out and visits; proposed edges for unseen libraries. [Recall §4](agent-memory-recall.md#4-conflict-check) |
| F-17 | Medium | REQ §4; P02 §3 closers 1-2 | Count, list and timeline handling depends on English keyword intent routing (`how many`, `list all`), brittle and language-specific. | Structured `list` with `count`, `timeline`, `around`, `as_of`; agents call it directly. [Recall §9](agent-memory-recall.md#9-time-and-structured-queries), RC-7 |
| F-18 | Medium | P04 resolve; P02 closer 3 | Entity resolution scans every node of a kind per new entity computing 64 blake3 hashes per trigram; merges rewrite edges in place, destroying history and audit. | MinHash LSH buckets (indexed, bounded); merges via `merged_into` and a `MERGED_INTO` item. [Ingestion §7](agent-memory-ingestion.md#7-entity-resolution) |
| F-19 | Medium | P04 §3 | Day-0 manifest scanner is a line parser: misses `[dependencies.x]` tables, inline tables, target-specific and workspace dependencies; adds `REQUIRES_RUNTIME Rust_Runtime` to every crate; reads workspace files without path safety. | Real TOML/JSON parsers, bounded walks, path validator, idempotent supersession. [Ingestion §10](agent-memory-ingestion.md#10-manifest-indexer-day-0) |
| F-20 | Medium | P01 §3; P03 `Cargo.toml` | `fastembed` downloads models on first use and `ort` downloads binaries at build time: violates "zero external services" and the host's pinned-tools, no-downloads policy. Dependency versions unpinned (`"0.1"`, `"4.2"`), `tokio` `full`, edition 2024 vs the host's 2021. | Explicit hash-verified `model install`; candle default adapter, onnx optional; exact pins; no async runtime in the core. [Architecture §11](agent-memory-architecture.md#11-lightweight-and-local) |
| F-21 | Medium | REQ §2; P05 §3 | Working memory: `append` missing; fold replaces content; budget arithmetic mixes staged and committed per section; semantics assume the engine owns the prompt. | `note.*` with defined set, append, commit, clear and budgets; `context` `etag` and deltas. [Interfaces §5.1](agent-memory-interfaces.md#notes) |
| F-22 | Medium | P02 closer 4 | Watchpoints use SQL `GLOB` (not `**` globs), look only at project and global banks, and leave fulfilment semantics unclear. | Core glob matcher, view banks, explicit `watch.done`. [Recall §10](agent-memory-recall.md#10-watchpoints-and-anchors) |
| F-23 | Medium | P01 §3; P03 | Host architecture fit: placing this code in the Agentic Org workspace as specified would add a fifth binary and SQL outside the sanctioned crates, and pull rusqlite, sqlite-vec and model runtimes into the host's dependency graph; a library link would also tie both projects to one `libsqlite3-sys` (`links = "sqlite3"`). | Separate repository (or excluded nested workspace); out-of-process integration; adapter depends on `agent-memory-proto` only. [Implementation plan §1](agent-memory-implementation-plan.md#1-where-the-code-lives), ADR-03, ADR-11 |
| F-24 | Medium | REQ §3.4-5, §User Experience | "Unconditionally overrides LLM parametric knowledge" and "never silently overridden" are promises a memory store cannot keep. | Guarantee delivery (rules never dropped) and deterministic checks a host can gate on; SIR = 1.0 as a test. [Recall §5](agent-memory-recall.md#5-rules-delivery), RC-4 |
| F-25 | Medium | P03 framer `try_pack_line` for Tier 0 | Tier 0 invariants are packed under the same token budget and dropped when it runs out, contradicting "never forgotten"; all invariants pinned at token 0 with no cap. | Rules never dropped; write-time always-rule budget; `always` vs `on_match` scope. [Recall §5](agent-memory-recall.md#5-rules-delivery) |
| F-26 | Medium | P00 §3A; P05 vec cleanup | Vector KNN applies `k = 40` before the validity filter; cleanup triggers fire only on row updates, so items that expire by the clock stay in the index; `bank_id IN (...)` on a sqlite-vec partition key is not established. | Current-only vector index, removal on supersede and retire, hourly purge, post-KNN filtering with oversampling, one KNN per bank. [Storage §5.2](agent-memory-storage.md#52-ddl-schema-version-1) |
| F-27 | Medium | P05 §1, P06 §1 | Self-certifying "red-team ledgers" mark findings resolved that remain open (RT-04). | This review is the single findings ledger; acceptance tests close findings, not prose. |
| F-28 | Low | P00 §3C(3) | Rollback query aborts every staged edge in the bank older than 30 minutes, across trajectories; 30 minutes is shorter than many agent tasks. | Per-trajectory inactivity TTL, default 24 h. [Ingestion §8](agent-memory-ingestion.md#8-trajectories-staging) |
| F-29 | Low | P03 `FastCodeTokenEstimator` | Unvalidated token estimator used for hard budgets. | Conservative estimator with a measured error band; real tokenizer in the bench only. [Recall §6](agent-memory-recall.md#6-rendering-and-budget) |
| F-30 | Low | P01 §3; P00 title | Unverified dependencies (`grit-core`, `nacre-core`), product name drift ("Agentic Memory OS", `agentic-memory-os`), "Merkle" for per-file hashes. | One name (`agent-memory`); no unverified crates; "content-hash anchor". |
| F-31 | Low | all files | Google Docs export artefacts (`1\.`, `\+`, broken LaTeX escapes, merged formula lines such as `a_m * ybeta_m(t)`), DDL duplicated in three files with drift. | One DDL in the storage spec; clean Markdown. |
| F-32 | Low | REQ §1 S5, §5 `inspect-blob` | `cold_tool_blobs` keyed by a truncated hash and capped at 120 lines per call belongs to a harness context manager. | Deferred to the context kit (P4). |

## 4. Requirement change proposals

Applied to [REQ-01](requirements/req-01-agent-memory-and-epistemic-storage-kernel.md) with `[RC-n]`
markers; the owner may reject any of them.

| Id | Requirement as written | Proposed | Reason |
| --- | --- | --- | --- |
| RC-1 | Five subsystems incl. orchestrator, context firewall, delegate pool | Memory service only; context kit optional and deferred; delegate pool removed | F-01 |
| RC-2 | `--trust-ring` chosen by the caller | Trust derived from the transport and per-message sources | F-02 |
| RC-3 | Ring 2 (agents) capped at Tier 2/3; inverted tier numbers | Authority and trust independent; agents may write facts with `agent` trust; trust gates supersession and ranking; only principals write rules; named enums | Agent-learned facts are the bulk of useful memory; F-15 |
| RC-4 | Tier 0 "unconditionally overrides" model knowledge | Delivery guarantee + deterministic `check` + host gate | F-24 |
| RC-5 | KPIs: sub-15 ms at 100k+, 70-90 % token cut, 85-95 % KV hits, 95 %+ benchmarks | Measured budgets per op and scale; benchmarks tracked | F-05 |
| RC-6 | In-flight ring buffer injected as `<in_flight_unindexed_turns>` | Durable episodes searchable immediately; no transcript injection | F-10 |
| RC-7 | Query-side closers via intent classification and two-pass anchors | Structured `list` (count, timeline, around, as-of); vector-seeded graph expansion and entity consolidation kept | F-17 |
| RC-8 | Bundled local ONNX embeddings required; 384-dim models interchangeable | Embeddings optional; lexical + graph default; embedding-space identity; explicit model install | F-04, F-20 |
| RC-9 | Single-file SQLite only | Storage port; SQLite default, memory for tests, Postgres + pgvector optional | Owner request; F-12 |
| RC-10 | CLI surface (`daemon`, `bench`, `inspect-blob`, `bootstrap-manifest`, `working-memory`) | AMP catalogue (`serve`, `note`, `ingest.manifests`); bench is a separate binary; `inspect-blob` deferred | F-11 |
| RC-11 | Global integer `creator_model_gen` | Per-bank epochs with labels and stack-scoped bumps | Vendor-neutral |
| RC-12 | Fixed four-level scope chain with automatic CoW promotion | Banks and views; explicit, approved promotion (P4) | Isolation; Agentic Org has teams and roles |
| RC-13 | 30-minute 2PC timeout | Per-trajectory inactivity TTL, default 24 h | F-28 |
| RC-14 | Extracted Tier 0 rules from conversation | Extraction proposes rules from principal messages; a principal confirms | False rules block work; injection |
| RC-15 | Eight canaries as specified | Canaries re-specified as suites S1-S5 plus interface, queue and notes tests | [Evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites) |
| RC-16 | Facts grouped into online MemScene centroid clusters with scene-level UCB | Deferred until evaluation shows a gain; utility exploration uses bank-level counts | Complexity without measured benefit |

## 5. Decisions (ADR style)

**AM-ADR-01 Scope: memory service, not agent runtime.** *Context*: F-01. *Decision*: agent-memory
stores, retrieves, checks and maintains memory; hosts own prompts and caches. *Alternatives*: keep
the orchestrator (cannot work with external runtimes). *Consequences*: smaller system; a context kit
can be built later on top of the contract.

**AM-ADR-02 Canonical contract = AMP operations with JSON Schemas; transports wrap it.** *Context*:
the owner asked whether the surface is the CLI, JSON-in/JSON-out, a daemon, a library or MCP.
*Decision*: one catalogue in `agent-memory-proto` generates schemas, CLI grammar, help and MCP
tools; transports: library, CLI one-shot, stdio JSON lines, Unix socket, MCP. Envelope and exit codes
identical to `agent-os`. *Alternatives*: CLI as contract (poor for nested input and compatibility),
library only (couples SQLite versions and crash domains), daemon only (setup burden), MCP only (token
cost, no host-asserted caller). *Consequences*: one dispatcher choke-point; contract tests generated
from one source.

**AM-ADR-03 Agentic Org integrates out of process over `serve --stdio` through a consumer-owned
port.** *Context*: standalone requirement, host rules (consumer-owned adapters, SQL boundaries, thin
binaries), `links = "sqlite3"`. *Decision*: `MemoryPort` in `org-office`, adapter crate depending only
on `agent-memory-proto`, child supervised by `org-supervise`, null adapter fails closed.
*Alternatives*: link the engine (version lock, crash domain, dependency weight), HTTP service (no
need locally). *Consequences*: ~0.1-0.5 ms per call; independent releases; one more process per
office.

**AM-ADR-04 Storage port with primitives; fusion and graph walks in the core.** *Context*: owner
wants swappable backends. *Decision*: `Backend`/`ReadTxn`/`WriteTxn` object-safe traits with
`BankSet`-scoped reads and candidate generators; SQLite default, memory reference, Postgres optional.
*Alternatives*: push whole queries into each backend (divergent semantics), ORM (weight). *Consequences*:
consistent answers across backends; a few more round trips (all indexed).

**AM-ADR-05 Trust from the caller; authority and trust independent; named enums.** *Context*:
F-02, F-03, F-15. *Decision*: as in [architecture §2.2](agent-memory-architecture.md#22-trust-and-authority).
*Consequences*: local mode is honest about being advisory; hosted mode gives real isolation.

**AM-ADR-06 Bi-temporal semantics: supersede vs retract.** *Context*: F-08. *Decision*: world time
(`valid_from`, `valid_to`) and transaction time (`recorded_at`, `retired_at`) kept separate;
supersession keeps history. *Consequences*: history queries work; vector index covers current only.

**AM-ADR-07 Embeddings optional, identified by space, installed explicitly.** *Context*: F-04,
F-20, "zero external services". *Decision*: default mode lexical + graph; candle adapter in the
default build; `model install` with hash verification; atomic re-embed. *Consequences*: works with
no model; vector quality when a model is installed; binary budget to confirm in P2.

**AM-ADR-08 Extraction outside the engine, through claim and submit.** *Context*: LLM calls must not
sit in write transactions; hosts want their own providers and budgets. *Decision*: workers are
clients (`extract.claim`, `extract.submit`); the validator is the only path to rows; rules are only
proposed. *Consequences*: no HTTP client or keys required in the engine; Agentic Org reuses its
runtimes; extraction is testable with recorded outputs.

**AM-ADR-09 No async runtime in the core; one writer thread per process; database locks across
processes.** *Context*: lightweight; SQLite single-writer. *Decision*: threads; short write
transactions; `busy` with retry hints; Postgres for multi-host. *Consequences*: small binary,
simple reasoning; async hosts call the library from a blocking pool.

**AM-ADR-10 Episodes are durable and searchable on commit (no ring buffer).** *Context*: F-10,
RC-6. *Decision*: episode messages indexed in the `retain` transaction. *Consequences*: read-after-write
across processes for free; no unbounded transcript injection.

**AM-ADR-11 Separate repository (recommended).** *Context*: F-23. *Decision*: own repo and
workspace; interim option is an excluded nested workspace. *Consequences*: Agentic Org rules apply
to the adapter side only; agent-memory adopts equivalent rules by copy.

**AM-ADR-12 Structured queries over intent routing.** *Context*: F-17. *Decision*: `list` with
`count`, `timeline`, `around`, `as_of`. *Consequences*: deterministic, language-neutral; agents
need one more call for relative-time questions (documented recipe).

## 6. Open questions for the owner

| # | Question | Recommendation |
| --- | --- | --- |
| Q1 | Repository placement and licence (separate repo vs nested workspace; FSL-1.1-ALv2 like Agentic Org, or a permissive licence for standalone adoption) | Separate repo; licence is a business call |
| Q2 | Ship `agent-memory` in Agentic Org release packages (a fifth executable next to the four in the architecture rules)? | Yes, as an optional plugin binary located by config; requires recording the decision under doc-7 |
| Q3 | Accept RC-3 (agents write facts with `agent` trust) | Accept |
| Q4 | Accept RC-14 (extracted rules need a person's confirmation) and `rules.auto_confirm_from_principal = false` | Accept |
| Q5 | Default build includes candle (bigger binary) or lexical-only default with `embed-http` | Candle in default, re-decide with P2 measurements |
| Q6 | Store location, backup and multi-office replication in Agentic Org (office durable dir; covered by `org-backup`? replicated in milestone three?) | Office durable dir; include in backups; no replication in v1 (export/import between offices) |
| Q7 | `memory.required` default for managed sessions | `false` while dogfooding, `true` once stable |
| Q8 | Which provider, model and budget category the office uses for extraction | A small, cheap model; its own budget line |
| Q9 | Relationship between Agentic Org processes and standards (standing instructions) and memory rules | Keep separate in v1: processes are curated documents, rules are atomic constraints; revisit after dogfooding |
| Q10 | Retention defaults and privacy (people's messages in memory; erasure requests) | 90-day episode retention; `forget` by person; legal review before external customers |
| Q11 | Postgres priority (P3 vs P4) | P4 unless a shared deployment is scheduled |
| Q12 | External benchmark use (licences, publishing results) | Run internally first; publish after baselines |

## 7. Disposition of the earlier documents

| Earlier document | Kept | Moved to | Dropped or deferred |
| --- | --- | --- | --- |
| Master specification | Concepts, primitives, taxonomy | [architecture](agent-memory-architecture.md) | Orchestrator, delegate pool, KPI claims |
| 00 SQL schema, RRF and prompts | Bi-temporal fields, RRF idea, bandit math, prompts | [storage](agent-memory-storage.md), [recall](agent-memory-recall.md), [ingestion](agent-memory-ingestion.md) | Single-statement four-way RRF, scene tables, architecture comparison table |
| 01 System architecture and topology | Scopes (as banks and views), trust table, Day-0 idea | [architecture](agent-memory-architecture.md), [ingestion §10](agent-memory-ingestion.md#10-manifest-indexer-day-0) | Ring buffer, crate matrix with unverified crates |
| 02 JSON schemas and query closers | Extraction and audit schemas (revised), closers 3-4 (revised) | [ingestion §5](agent-memory-ingestion.md#5-extraction), [recall §3, §9](agent-memory-recall.md) | Keyword intent routing, two-pass anchor SQL |
| 03 "Complete" Rust implementation | Type names, framer ordering, bandit transitions as test cases | [implementation plan](agent-memory-implementation-plan.md), [evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites) | All code listings |
| 04 CLI, validator, day-0 indexer | Validator intent, MinHash idea, CLI verbs | [interfaces](agent-memory-interfaces.md), [ingestion §6-7](agent-memory-ingestion.md#6-validator-the-write-choke-point) | Code listings, line-based manifest parser |
| 05 Storage extensions and daemon IPC | Episode queue, notes delta protocol, lease recovery | [ingestion §3-4](agent-memory-ingestion.md#3-episodes), [interfaces §5.1, §7](agent-memory-interfaces.md) | Cold blobs (deferred), detached auto-spawn, PID leases |
| 06 Benchmark harness | Metric definitions, virtual clock, trace idea | [evaluation](agent-memory-evaluation.md) | Absolute benchmark gates, edge-id ground truth |
