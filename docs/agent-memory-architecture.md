# agent-memory: architecture (master specification)

Status: revised design, ready for implementation planning (review of 2026-12-02, see [REVIEW.md](REVIEW.md)).
Requirements: [REQ-01](requirements/req-01-agent-memory-and-epistemic-storage-kernel.md).
Companion specs: [interfaces](agent-memory-interfaces.md), [storage](agent-memory-storage.md),
[recall and ranking](agent-memory-recall.md), [ingestion](agent-memory-ingestion.md),
[evaluation](agent-memory-evaluation.md), [implementation plan](agent-memory-implementation-plan.md).

This document is the entry point. Where a companion spec and this document disagree, the companion
spec owns its topic (the interface contract, the storage schema, the ranking formula, the
extraction schema) and this document must be corrected.

## 1. What agent-memory is

agent-memory is a local-first, long-term memory service for AI agents. It stores what agents and
people learn (facts, preferences, procedures, rules, events), retrieves the relevant part for a
task within a token budget, checks proposed actions against declared rules, and keeps that memory
correct over time (supersession, expiry, utility, model upgrades).

It runs as one executable (`agent-memory`) and a set of Rust libraries. It works fully standalone.
Agentic Org consumes it through a consumer-owned port and an out-of-process adapter
([interfaces §9](agent-memory-interfaces.md#9-agentic-org-integration)); agent-memory depends on
no Agentic Org crate.

### 1.1 Goals (owner priorities, in order)

| Goal | What it means here | Where it is specified |
| --- | --- | --- |
| Stable | Atomic writes, crash-safe queue, forward-only migrations, fail-closed version checks, derived indexes rebuildable from canonical tables | §7, [storage §8](agent-memory-storage.md#8-migrations-and-versioning) |
| Scalable | Measured budgets at 10k / 100k / 1M items; Postgres for shared and multi-host deployments | §8, [storage §4](agent-memory-storage.md#4-capability-matrix) |
| Local | Default: one SQLite file, no network, no external service, no model download | §11 |
| Efficient | Indexed read paths, no LLM or network on any read path, token-budgeted responses | §8, [recall](agent-memory-recall.md) |
| Lightweight | No async runtime in the core, optional heavy features, binary and dependency budgets | §11 |
| Easy for agents | ~10 verbs, `--help`/`schema` introspection, stable JSON envelope, short refs, compact text rendering | [interfaces §6-8](agent-memory-interfaces.md#6-rendering-and-token-budgets) |

### 1.2 Non-goals

- **Not an agent runtime.** It does not run the LLM conversation, spawn sub-agents, manage KV
  caches, or prune tool outputs inside a harness. The earlier "Primary Orchestrator / Context
  Firewall" and "Stateless Delegate Pool" subsystems are host responsibilities (REVIEW F-01). The
  engine helps hosts keep prompt prefixes stable (`context` returns a pinned block with an `etag`),
  and an optional context kit for custom harnesses is deferred (§13).
- **Not a guarantee that a model obeys a rule.** It guarantees that applicable rules are delivered
  (never dropped by a budget) and offers a deterministic `check` a host can enforce as a gate
  (REVIEW F-24).
- Not a hosted multi-tenant SaaS, not a general vector database, not a document store for large
  files.

## 2. Concepts

| Term | Definition |
| --- | --- |
| **Store** | One physical database: a SQLite file, a Postgres schema, or an in-memory instance. The tenancy boundary (§10). |
| **Bank** | A named partition inside a store: `org`, `team/<id>`, `project/<id>`, `role/<id>`, `agent/<id>`, `session/<id>`, `user/<name>`. Every row belongs to exactly one bank. |
| **View** | The ordered list of banks a request may read, most specific first (e.g. `session/S > agent/A > project/P > org`). Replaces the fixed four-level "scope chain". |
| **Caller** | Who is acting: principal id, kind (`person`, `agent`, `service`) and **trust**. Set by the transport, never by request text (§9). |
| **Trust** | Provenance class of a writer or evidence: `principal` (authenticated person) > `system` (deterministic oracle: tests, compilers, indexers) > `agent` > `external` (web pages, third-party docs, unknown tool output). Was "trust ring 0-3". |
| **Item** | The unit of semantic memory: one self-contained claim (`text`: ≤ 500 bytes when extracted, ≤ 2,000 bytes when written directly) with an optional triple (`subject`, `predicate`, `object`), an **authority**, a **kind**, validity times, provenance and status. Replaces "memory edge". |
| **Authority** | What kind of statement an item is, by precedence: `rule` > `fact` > `preference` > `heuristic`. Was "Tier 0-3" / `authority_tier` 4-1. Rules come only from principals. |
| **Kind** | Hindsight network: `world`, `experience`, `opinion`, `observation`. Optional; defaults from authority. |
| **Entity** | A named node (`Auth_Service`, `Python_Runtime`) with aliases. Items with a triple connect entities; items with a structural predicate (`IS_A`, `DEPENDS_ON`, `REQUIRES_RUNTIME`, `CONTAINS`, `USES_PROTOCOL`, `MERGED_INTO`, `RENAMED_TO`) form the graph used by `check`. |
| **Rule** | An item with authority `rule`, a polarity (`forbid` or `require`), a target entity and a scope (`always`: pinned in every context; `on_match`: delivered when its entities are in play). Was "Sovereign Invariant". |
| **Episode** | A redacted transcript (list of messages with per-message source trust) submitted with `retain`. Stored durably and lexically searchable at once; distilled into items by extraction when an extractor is configured. |
| **Note** | A working-memory section (`objective`, `context`, ...) with a committed text and a staged delta. Was "Core Working Memory / working_memory_blocks". |
| **Watchpoint** | A deferred obligation that fires when an entity, file glob or tool is touched. Was "ECA prospective watchpoint". |
| **Trajectory** | A unit of work (a task or session attempt). Preferences and heuristics written under a trajectory are `staged` until the trajectory resolves (the "2PC staging"). |
| **Epoch** | A per-bank counter bumped on model or stack upgrades; heuristics from older epochs become `suspect`. Replaces the global `creator_model_gen` integer. |
| **Embedding space** | The identity of a vector model configuration (model, weights hash, dims, pooling, prefixes, truncation). Vectors from different spaces are never compared (REVIEW F-04). |
| **Ref** | A short, token-cheap handle for an item: `m-` plus the last 10 hex digits of its UUIDv7 (`m-3f9a1c2b7d`). Any op accepting an id accepts a ref unique within the caller's view. |

### 2.1 Item status and time

One status field replaces the earlier `lifecycle_state` and `audit_state` pair:

```
                 rule.confirm
   proposed ─────────────────────────────┐            (rules only)
                                          ▼
   staged ──trajectory success──▶ active ◀──2 helpful──┐
     │                             │  │  ▲             │
     │ failure/timeout/abandoned   │  │  └─restore─┐   │
     ▼                             │  ▼            │   │
   retired(aborted)                │ probation ────┘───┘
                                   │  │ low utility (preference/heuristic only)
              epoch.bump           │  ▼
   (heuristics only) ──▶ suspect ◀─┘ retired(evicted)
                           │
                           ├─ audit/revise keep ─▶ active
                           └─ audit deprecate ───▶ retired(deprecated)

   any non-rule item ──revise retract──▶ retired(retracted)
   any item ──forget──▶ hard-deleted (tombstone keeps id, bank, time, reason)
```

Time is bi-temporal and the two axes are no longer conflated (REVIEW F-08):

| Field | Axis | Meaning |
| --- | --- | --- |
| `valid_from`, `valid_to` | world time | When the claim is true in the world. `valid_to` set in advance makes the item **time-bounded** (a plan, a freeze; was "Foresight"). |
| `recorded_at`, `retired_at` | transaction time | When the store started and stopped believing the record. |

- **Supersede** (the world changed: "we migrated to EdDSA"): the old item gets `valid_to = T` and
  stays `active` (it was true until T); the new item has `valid_from = T` and `supersedes = old`.
- **Retract** (the record was wrong): `status = retired`, `retired_reason = retracted`,
  `retired_at = now`. It disappears from every query except audits.
- **Current** at `now`: status in (`active`, `probation`, `suspect`) or (`staged` and the caller's own
  trajectory), `valid_from <= now`, and `valid_to` null or `> now`. Time-bounded items vanish from
  current reads the moment `valid_to` passes, with no write.
- **As of** valid time `T`: the same filter with `T` for `now`. Served by lexical, graph and
  structured queries; vector search covers current items only ([storage §4](agent-memory-storage.md#4-capability-matrix)).

### 2.2 Trust and authority

Authority says what a statement is; trust says how much its source is believed. They are
independent, with three hard rules:

1. Only `principal` callers create, confirm or retract rules. Extraction never creates a rule; it
   may create a `proposed` rule from principal-sourced evidence, which is not enforced until a
   principal confirms it.
2. A writer may supersede or retract an item only if its trust is at least the item's trust
   (`principal` > `system` > `agent` > `external`). `external` writers supersede nothing.
3. Items with trust `external` are rendered only in a fenced "untrusted" section and their
   structural edges can raise a conflict `warn`, never a `block`.

| Writer trust | May write authority | May supersede / retract | Rendering |
| --- | --- | --- | --- |
| `principal` | rule, fact, preference, heuristic | anything | normal; rules in RULES |
| `system` | fact, preference, heuristic | `system`, `agent`, `external` items | normal |
| `agent` | fact, preference, heuristic | `agent`, `external` items | normal |
| `external` | fact, preference, heuristic (as data) | nothing | UNTRUSTED section only |

This replaces the earlier "Ring 2 max Tier 2" cap, which made every fact an agent learned a
"preference" (REVIEW RC-3). Trust feeds ranking (§5 of [recall](agent-memory-recall.md)).

## 3. System context

```
 agents and harnesses          hosts                         Rust programs
 (shell, MCP clients)          (Agentic Org office, ...)     (embedding the library)
       │ CLI one-shot / MCP          │ serve --stdio (JSON lines)      │ function calls
       ▼                             ▼                                 ▼
 ┌───────────────────────── transports: agent-memory-server ─────────────────────────┐
 │ CLI one-shot │ serve --stdio │ serve --socket (unix, peer uid) │ mcp (feature)     │
 └──────────────────────────────────────┬────────────────────────────────────────────┘
                                        ▼  Request { v, id, op, caller?, input }
 ┌───────────────────────── agent-memory-core: the engine ──────────────────────────┐
 │ dispatcher: decode → validate → authorize (view, trust) → redact → route → render │
 │ read:      context · recall · check · get · list                                  │
 │ write:     remember · revise · forget · retain · note · watch · rule · feedback  │
 │ ingestion: extract.* validator · entity resolution · trajectories (staging)      │
 │ upkeep:    maintain (purge, reindex, re-embed, consolidate, retention) · epochs  │
 │ policy:    trust caps · bi-temporal filters · fusion and ranking · budgets       │
 └───────┬────────────────┬────────────────────┬───────────────────┬────────────────┘
         │ Storage port   │ Embedder port      │ Clock, Ids        │ Workspace FS (anchors,
         ▼                ▼                    ▼                   ▼ manifests; one path validator)
   sqlite | postgres    none | candle |      system | virtual
   | memory             onnx | http          (bench, tests)

 extraction worker (agent-memory-extract): a client of extract.claim / extract.submit,
 driving an Extractor adapter: command | http | (host: Agentic Org runs its own worker)
```

Single choke-points (the host repository's rule, adopted here): one dispatcher for every transport,
one redactor for every persisted or logged string, one validator for extraction output, one path
validator for workspace files, one renderer for model-facing text.

## 4. Components

| Crate | Responsibility | Depends on |
| --- | --- | --- |
| `agent-memory-proto` | Wire types, operation catalogue, JSON Schemas, error codes, envelope, version constants. No I/O. | serde, serde_json |
| `agent-memory-core` | Engine: dispatcher, policies, read and write services, ranking, rendering, entity resolution, utility model, redaction, ports (`Backend`, `Embedder`, `Clock`, `IdSource`, `Workspace`). No SQL, no network, no async runtime. | proto, blake3, unicode-normalization, toml |
| `agent-memory-store-sqlite` | `Backend` for SQLite (WAL, FTS5, optional sqlite-vec), migrations. | core, rusqlite, sqlite-vec (feature) |
| `agent-memory-store-postgres` | `Backend` for Postgres (+pgvector), migrations. Feature `postgres`. | core, postgres |
| `agent-memory-store-memory` | `Backend` in memory: reference semantics, tests, ephemeral use. | core |
| `agent-memory-embed` | `Embedder` adapters: candle (default), onnx, http (features). Model install and verification. | core |
| `agent-memory-extract` | Extraction worker loop and `Extractor` adapters (command, http); prompt templates. | core, proto |
| `agent-memory-server` | Transports: CLI grammar derived from the catalogue, stdio and socket JSON lines, MCP. | core, proto, platform |
| `agent-memory-platform` | The only place with OS conditionals: socket peer credentials, `O_NOFOLLOW` opens, file modes. | libc |
| `agent-memory-testkit` | Backend conformance suite, fakes (clock, embedder, extractor), fixtures, canary scenarios. | core, proto |
| `apps/agent-memory` | Thin `main.rs` composing server + chosen backends. | server, stores, embed, extract |
| `apps/agent-memory-bench` | Evaluation harness ([evaluation](agent-memory-evaluation.md)). | testkit, core |

Module layout and trait signatures: [implementation plan §2](agent-memory-implementation-plan.md#2-crate-and-module-layout).

## 5. Key flows

**Session start (host or harness).** `context { view }` → always-rules of the view + committed
notes rendered as one pinned block with an `etag`; staged note deltas and fired reminders
separately. The host places the pinned block in the stable part of the prompt and only rebuilds
that part when the `etag` changes.

**Before a task step.** `recall { query, entities?, touched?, trajectory? }`: entity spotting →
candidate generation (lexical, vector if available, graph, episodes) → weighted reciprocal rank
fusion → multipliers (trust, confidence, utility, status, time-bound) → section-ordered rendering
within `max_tokens`; on-match rules and conflicts for spotted entities are included and never
dropped. Details: [recall](agent-memory-recall.md).

**Before adopting a dependency.** `check { entities, proposed? }` → bounded breadth-first walk over
current structural edges (depth ≤ 3) → matches against forbid rules' targets → verdict
`block | warn | clear | unknown`, path traces, and the list of unresolved names.

**Explicit learning.** `remember { items }` → validate, redact, cap by caller trust, deduplicate,
resolve entities, write in one transaction, embed (if configured, before the transaction).

**Learning from transcripts.** `retain { episode }` → redact → store messages (immediately
searchable) → queue. The extraction worker claims the episode with a lease, calls the extractor
outside any transaction, submits the payload; the validator caps and applies it in one transaction
keyed by the lease, idempotently. Details: [ingestion](agent-memory-ingestion.md).

**Finishing work.** `trajectory.resolve { id, verdict, used? }` → staged items become `active` or
`retired(aborted)`; exposure and feedback update utility for preferences and heuristics.

**Upgrades.** `epoch.bump { bank, label, stack? }` → heuristics from older epochs become `suspect`
(rendered in their own section and down-weighted) until revised or audited.

**Forgetting.** `forget { target }` → hard delete of content and derived index rows, tombstone kept.

## 6. Data model summary

Logical entities (full DDL in [storage §5](agent-memory-storage.md#5-sqlite-backend-default)):
`banks`, `epochs`, `nodes`, `node_aliases`, `node_lsh`, `items`, `items_fts` (derived),
`embedding_spaces`, `item_vectors`, `item_vec_<space>` (derived), `episodes`, `episode_messages`,
`episode_fts` (derived), `notes`, `watchpoints`, `exposures`, `ops_log`, `tombstones`, `store_meta`.

Removed from the earlier schema: `mem_scenes` / `vec_mem_scenes` (online scene clustering, deferred),
`cold_tool_blobs` (context kit, deferred), `prospective_watchpoints` (renamed `watchpoints`),
`working_memory_blocks` (renamed `notes`), the separate `audit_state` and `lifecycle_state` columns
(merged into `status`), the `is_foresight` flag (derived from `valid_to` set at write time).

## 7. Concurrency, durability and recovery

| Concern | Design |
| --- | --- |
| Runtime | No async runtime in the core. Transports use OS threads: one reader thread per connection, a bounded pool of read workers (default 4), one writer thread per process, one optional extraction worker thread. |
| Writes | All writes of one request are one transaction on the writer thread. No LLM call, embedding, network or filesystem walk happens inside a write transaction: compute first, then write, re-validating preconditions inside the transaction. Target write transaction time < 50 ms. |
| Readers | SQLite WAL readers never block on the writer and see a consistent snapshot per request. |
| Multi-process (same host) | Any number of processes may open one SQLite store. SQLite's file lock serializes writers across processes (`BEGIN IMMEDIATE`, `busy_timeout` 5 s); a lock wait beyond the timeout answers `busy` with `retry_after_ms`. |
| Multi-host | Postgres backend only. Rows are locked per write; episode leases use `FOR UPDATE SKIP LOCKED`. |
| Durability | SQLite `journal_mode=WAL`, `synchronous=FULL` by default (memory write volume is low; correctness first); `normal` is configurable and loses at most the last commits on power loss, never on a process crash. |
| Crash recovery | A request is atomic. Leases expire and are reclaimed with a new lease token; a submit carrying a stale token is refused (`conflict`), so a crashed or slow extractor never applies twice. Staged items of trajectories inactive beyond `staging_ttl` (default 24 h) are aborted by maintenance. |
| Derived data | FTS tables, vector indexes, entity summaries are rebuildable from canonical tables (`maintain reindex`). Corruption of a derived index never loses memory. |
| Idempotency | Writes accept an `idempotency_key`; a retry within 24 h returns the original response (stored in `ops_log`). |
| Read-after-write | A committed `retain` is lexically searchable in the next request (episode messages are indexed in the same transaction). No in-memory ring buffer; no raw transcript is injected into prompts (REVIEW F-10, RC-6). |

## 8. Scale envelope and performance budgets

Budgets are targets that phase gates measure on reference hardware (8-core laptop class CPU with
AVX2 or Apple M-series, NVMe SSD, 16 GB RAM), warm process (`serve`), p95, excluding query
embedding unless stated. A missed budget blocks the phase exit or is re-budgeted by the owner in
writing. They replace the earlier "8-15 ms at 100k+ nodes with exact scan" claims (REVIEW F-05).

| Operation | 10k items | 100k items | 1M items |
| --- | --- | --- | --- |
| `context` | ≤ 5 ms | ≤ 10 ms | ≤ 15 ms |
| `check` (depth 3, fan-out cap 64, visit cap 1,000) | ≤ 5 ms | ≤ 10 ms | ≤ 25 ms |
| `recall` lexical + graph + episodes | ≤ 15 ms | ≤ 30 ms | ≤ 80 ms |
| `recall` + exact vector (f32, 384 dims) | ≤ 20 ms | ≤ 60 ms | not supported exact; int8 index or Postgres HNSW: ≤ 100 ms (P4) |
| Query embedding, bge-small, CPU (candle) | 5-30 ms, measured in P2 | | |
| `remember` one item (no embedding), `retain` enqueue | ≤ 10 ms | ≤ 10 ms | ≤ 15 ms |
| CLI one-shot overhead | + ≤ 20 ms (process start, open store) lexical mode; vector mode without a running `serve` adds model load (0.2-1 s): use `serve --socket` for vector-heavy shell use | | |
| Extraction | asynchronous, never on a read path; bounded by the extractor (local 7-8B model: seconds to tens of seconds per episode) | | |

Size limits (configurable, enforced in the dispatcher): request 1 MiB; item text 500 bytes
(extracted) / 2,000 bytes (direct); episode 256 KiB after redaction, 200 messages; 50 items per
`remember`; 16 banks per view; list pages ≤ 200.

Disk, SQLite, approximately: 1.5-2 KB per item with indexes; + 3 KB per item with a 384-dim f32
vector (canonical copy plus index). 100k items with vectors ≈ 0.5 GB. RAM: `serve` idle ≤ 40 MB
without a model; bge-small loaded adds roughly 70-130 MB depending on precision.

Practical SQLite ceiling: ~1M items per store and ~200k vectors per view for exact search. Beyond
that, or for many concurrent writers or several hosts, use Postgres (P4, may be pulled forward).

## 9. Security model

| Threat | Mitigation | Spec |
| --- | --- | --- |
| Caller self-elevation (`--trust-ring 0` in the old CLI) | Trust comes from the transport: host mode trusts the host-asserted caller on a private channel (stdio child, socket peer uid); local mode treats every CLI caller as `agent`; principal-only ops in local mode require an interactive terminal confirmation. Local mode labels are provenance, not a security boundary against a malicious local process; Agentic Org's hosted mode is. | [interfaces §2.3](agent-memory-interfaces.md#23-caller-view-and-trust) |
| Prompt injection stored in memory | Per-message source trust; extraction output is untrusted input to a validator that caps trust by cited evidence; no rule from extraction; untrusted items rendered fenced as data; text sanitized (control, bidirectional and invisible characters, fence tokens). | [ingestion §6](agent-memory-ingestion.md#6-validator-the-write-choke-point) |
| Poisoned structure (an external page claims `X REQUIRES_RUNTIME Python` to block or unblock X) | External-trust edges only produce `warn`; `check` reports provenance per path; `unresolved` names are reported, never silently "clear". | [recall §4](agent-memory-recall.md#4-conflict-check) |
| Secrets in memory | Redaction choke-point before anything is persisted, logged or returned (same rule set as Agentic Org's `org-redact`); irreversible; retention TTL for raw episodes; `forget` hard delete. | [ingestion §2](agent-memory-ingestion.md#2-redaction-choke-point) |
| Cross-tenant or cross-bank leakage | Store per tenant; every storage read takes a non-empty `BankSet`; entity name matching is confined to the view; grants checked in the one dispatcher; optional Postgres row-level security. | §10, [storage §3](agent-memory-storage.md#3-storage-port) |
| Workspace file access (anchors, manifests) | One path validator: beneath the workspace root, no `..`, no symlink escape, regular files only, bounded reads. | [ingestion §10](agent-memory-ingestion.md#10-manifest-indexer-day-0) |
| Local socket hijack | Socket in a `0700` directory, file `0600`, peer uid must equal the server uid; no TCP listener. | [interfaces §7.4](agent-memory-interfaces.md#74-unix-socket) |
| Resource exhaustion | Size limits above, bounded graph walk, paginated lists, bounded extraction concurrency, per-bank quotas. | §8 |
| Supply chain | Exact-pinned dependencies, `cargo deny`, `gitleaks`, no build-time or runtime downloads; models installed explicitly and verified by hash. | §11 |

## 10. Multi-tenancy and isolation

- **Store = tenant.** One SQLite file (or Postgres schema) per organization or per standalone user.
  Nothing in the engine queries across stores.
- **Bank = partition inside a tenant**: per-org, per-team, per-project, per-role, per-agent,
  per-session, or user-defined. A request reads only its view and writes only to banks its grants
  allow (default: the first writable bank of the view).
- **Precedence across banks**: for single-valued predicates (`cardinality: one` in the predicate
  registry) the more specific bank wins; rules from every bank in the view apply (a forbid anywhere
  in the view is a forbid).
- **Promotion** (copy a verified project heuristic up to a role bank) is an explicit, principal or
  host-approved operation (P4), not automatic copy-on-write.
- **Quotas** per bank: items, episode bytes per day, notes tokens, always-rules tokens.

## 11. Lightweight and local

| Build | Features | Budget (stripped, measured in CI) |
| --- | --- | --- |
| lean | `sqlite` | ≤ 8 MB, ≤ 40 normal-dependency crates |
| default | `sqlite`, `vector`, `embed-candle`, `extract-command` | ≤ 25 MB, provisional ≤ 150 crates (candle and tokenizers to be measured in P2; if over, the owner chooses between a larger budget and `embed-http` as default) |
| optional | `postgres`, `embed-onnx`, `embed-http`, `extract-http`, `mcp`, `socket` | per-feature size reported in CI |

Default mode needs no external service and no model: recall runs lexical + graph + episodes, and
`check`, rules, notes, watchpoints work fully. Vector recall turns on when a model is installed
(`agent-memory model install <file|--fetch>`, hash-verified; never at first use). Extraction turns
on when an extractor is configured (a local command such as a llama.cpp or Ollama wrapper, an HTTP
endpoint, or a host-run worker). Without one, `retain` stores searchable episodes.

No `tokio`, no `clap` (the CLI grammar is derived from the operation catalogue, as in Agentic Org's
`org-command`), no `regex` (redaction and globbing are hand-written scanners), one hash (`blake3`)
for anchors, etags, export checksums and MinHash.

## 12. Configuration

```toml
# $XDG_CONFIG_HOME/agent-memory/config.toml (or AGENT_MEMORY_CONFIG); all keys optional
store = "~/.local/share/agent-memory/stores/default"   # directory (SQLite) or postgres://...
durability = "full"                 # full | normal (SQLite)
default_view = "auto"               # auto: session/<AGENT_MEMORY_SESSION> > project/<git root id> > user/default

[embedding]
provider = "none"                   # none | candle | onnx | http
model = "bge-small-en-v1.5"         # must be installed: agent-memory model install

[extraction]
provider = "none"                   # none | command | http
command = ["my-extractor", "--json"]  # stdin: prompt envelope JSON, stdout: extraction JSON
timeout_s = 120

[limits]
recall_max_tokens = 1000
rules_always_max_tokens_per_bank = 600
notes_max_tokens_per_bank = 1200
episode_retention_days = 90
staging_ttl_hours = 24
```

Environment: `AGENT_MEMORY_CONFIG`, `AGENT_MEMORY_STORE`, `AGENT_MEMORY_VIEW`, `AGENT_MEMORY_SESSION`,
`AGENT_MEMORY_TRAJECTORY`, `AGENT_MEMORY_SOCKET`, `AGENT_MEMORY_FORMAT`. Store directory `0700`,
files `0600`.

## 13. Deferred and out of scope

| Item | Status | Why |
| --- | --- | --- |
| Context kit: backward tool-output pruner, cold blob store, `inspect-blob`, KV prefix builder | Deferred (P4), separate optional crate `agent-memory-context` for custom harnesses | Hosts like Claude Code and Codex own their context; not memory |
| Stateless delegate pool (`tokio::spawn` sub-agents) | Removed | Agent-runtime concern |
| MemScene online clustering and scene-level UCB | Deferred (P4), only if evaluation shows a gain | Complexity without measured benefit |
| Blind counterfactual upgrade auditor (LLM) | P4; deterministic quarantine ships in P3 | Needs an LLM and evaluation |
| Natural-language intent routing for counts and timelines | Replaced by structured `list` (count, timeline, as-of) | Brittle and English-only; agents call tools well |
| Automatic copy-on-write promotion to role banks | P4, explicit and approved | Cross-project leakage risk |
| AST-symbol hashing | Out of scope; `anchor_symbol` is a label only | Needs per-language parsers |
| HTTP/TCP server | Out of scope for v1 | Postgres covers shared deployments |
