# REQ-01: agent-memory - standalone epistemic memory kernel

> **Review status (2026-12-02).** Amended by the architecture review. Every changed requirement is
> marked `[RC-n]`; the reason and the original wording are in [REVIEW.md §4](../REVIEW.md#4-requirement-change-proposals)
> (original text in git history, commit `794c28c12`). The owner may reject any amendment. This
> document states *what* is required; *how* is in the [architecture](../agent-memory-architecture.md)
> and its companion specs.

## Overview

agent-memory is a standalone, local-first long-term memory service for autonomous agents: one
executable and a set of Rust libraries that any agent runtime, CLI harness or multi-agent
organization can use, including agents running on Agentic Org, which consumes it through a port
and adapter without agent-memory depending on Agentic Org. It is not a flat vector store: it keeps a
bi-temporal, provenance-tracked graph of claims with authority levels, delivers declared rules
reliably, checks proposed actions against them transitively, defends against poisoning by untrusted
content, verifies procedural learning through staging and outcome-based utility, and quarantines
stale procedures across model and framework upgrades.

The default deployment is one embedded SQLite file with lexical and graph retrieval and no external
service. Vector retrieval, LLM-based extraction and a Postgres backend are optional. `[RC-8]` `[RC-9]`

## Core requirements

### 1. Scope and subsystems

- **In scope: the memory service.** `[RC-1]`
  - Storage kernel with a swappable storage port: embedded SQLite (default), in-memory (tests and
    ephemeral use), Postgres with pgvector (shared and multi-host deployments). `[RC-9]`
  - Read services: session context (rules and working memory) with a stable content hash, hybrid
    recall within a token budget, transitive rule-conflict checks, structured listing.
  - Write services: direct structured writes, transcript retention, corrections, deletion, rules,
    working memory, watchpoints, outcome feedback.
  - Ingestion: redaction, a durable episode queue with crash-safe leases, an extraction protocol for
    external workers, a validator that is the only path from model output to stored memory, entity
    resolution, staging until verification.
  - Maintenance: expiry, retention, index rebuilds, re-embedding on model change, entity
    consolidation, epochs.
- **Out of scope for the service** `[RC-1]`: running the agent's LLM conversation, assembling its
  prompt, managing KV caches, pruning a harness's tool outputs, and spawning sub-agents (the earlier
  "Primary Orchestrator / Context Firewall" and "Stateless Execution Delegate Pool" subsystems).
  Hosts own these. The service must make prefix-stable prompting easy: the session context block is
  deterministic and carries an `etag`. An optional context kit (tool-output pruner, cold blob store,
  bounded blob inspection, prefix builder) may be delivered later as a separate crate.
- **Concurrency** `[RC-6]`: all writes of a request are atomic; one writer per process; SQLite file
  locks serialize writers across processes; readers never block; no LLM, embedding or network call
  inside a write transaction. A retained transcript is searchable by the next request in any
  process (durable episodes, no in-memory ring buffer, no injection of raw unindexed transcripts
  into prompts).
- **Embeddings** `[RC-8]`: optional. When enabled, run locally (default adapter in pure Rust) or
  through a configured endpoint. Every vector belongs to an identified embedding space (model,
  weights hash, dimensions, pooling, prefixes, truncation); vectors of different spaces are never
  compared; a model change triggers a resumable re-embedding with an atomic switch. Models are
  installed explicitly and verified by hash; nothing is downloaded at build time or first use.
- **Entity resolution** across the caller's view of banks: exact name or alias, then bounded fuzzy
  matching (MinHash LSH, Jaccard ≥ 0.82 by default), then the extractor's choice among offered
  candidates.
- **Day-0 manifest indexer**: on request, seed a project bank from workspace manifests (Cargo,
  npm, Python) and ADR titles with structural facts and file content hashes, using real parsers,
  bounded and path-safe, with zero LLM tokens.

### 2. Memory layers

- **Working memory (notes)**: named sections per bank with a committed text and a staged delta.
  Mid-session edits change only the delta; the committed text (and the context `etag`) changes
  only on an explicit commit, typically at a session boundary. Set, append, clear and commit are
  defined; sizes are budgeted. `[RC-1]`
- **Episodic memory**: append-only, redacted transcripts with per-message source trust, searchable
  on commit, linked as provenance to every item extracted from them, with a retention period.
- **Semantic memory**: a bi-temporal graph of claims (facts, preferences, plans) with world-time
  validity (`valid_from`, `valid_to`) and transaction time (`recorded_at`, `retired_at`), kept as two
  separate axes (see primitive 1).
- **Procedural memory**: heuristics tagged with the stack they depend on and the bank epoch in which
  they were recorded, with outcome-based utility.

### 3. Primitives

1. **Bi-temporal claims and time-bounded expiry.** Superseding a claim (the world changed) ends its
   validity and keeps it as history; retracting a claim (it was wrong) withdraws it from all
   non-audit reads. Time-bounded claims (plans, freezes; earlier "Foresight") carry an explicit end
   and leave current reads the moment it passes, with no write. Current reads never return
   superseded or retracted claims; history (`as_of`) reads return what was valid at that time.
2. **Four-network classification** (`world`, `experience`, `opinion`, `observation`) kept as an
   optional `kind`; opinions carry a confidence in [0, 1] updated by evidence. Online scene
   (MemScene) clustering is deferred until evaluation shows a benefit. `[RC-16]`
3. **Hybrid recall.** Lexical, vector (when available) and graph candidates fused by weighted
   reciprocal rank fusion, adjusted by trust, confidence, utility, status and time-boundedness, with
   graph expansion seeded from entities in the query and from the top lexical and vector hits.
   Performance per [architecture §8](../agent-memory-architecture.md#8-scale-envelope-and-performance-budgets). `[RC-5]`
4. **Authority levels** `[RC-3]`, by precedence: `rule` (earlier Tier 0, "sovereign invariant"),
   `fact` (Tier 1), `preference` (Tier 2), `heuristic` (Tier 3). Named on the wire; no inverted
   numbering. Rules are never dropped by a budget, never down-weighted, never quarantined, never
   evicted.
5. **Rule delivery and pre-action checks** `[RC-4]`. Every applicable rule is delivered: `always`
   rules in the session context, `on_match` rules whenever their entities are in play. A
   deterministic `check` reports conflicts before an action. The service guarantees delivery and
   checking; it cannot guarantee that a model obeys, so hosts that need enforcement gate on `check`.
6. **Transitive conflict detection.** A bounded walk (depth ≤ 3) over current structural edges
   (`IS_A`, `CONTAINS`, `DEPENDS_ON`, `REQUIRES_RUNTIME`, `USES_PROTOCOL`, `MERGED_INTO`,
   `RENAMED_TO`) from candidate entities, across the caller's view, matching forbid rules by their
   target (not their subject), returning the path trace. Unknown entities are reported as
   unresolved, never as safe. Callers may supply proposed edges for entities the memory has not
   seen.
7. **Epochs and upgrade quarantine** `[RC-11]`. Each bank has an epoch, bumped on a model or stack
   upgrade (optionally scoped to a stack such as `svelte@`). Heuristics from older epochs become
   `suspect`: shown separately and down-weighted until restored, retracted, or judged by an optional
   counterfactual auditor (blind baseline first, then comparison).
8. **Trust and provenance** `[RC-2]` `[RC-3]`. Trust classes `principal` (authenticated person) >
   `system` (deterministic oracle) > `agent` > `external` (untrusted content). Trust comes from the
   transport and from per-message sources, never from a caller-supplied flag. Only principals write,
   confirm or retract rules. A writer may supersede or retract only items of equal or lower trust.
   External content is stored and shown only as fenced, untrusted data, and its structural edges can
   produce conflict warnings, never blocks. Agents may write facts; their trust label travels with
   them.
9. **Staging and utility.** Preferences and heuristics written under a trajectory stay `staged`
   until the trajectory resolves (success → active; failure, timeout, abandonment → aborted;
   inactivity TTL default 24 h `[RC-13]`). Utility for preferences and heuristics follows a discounted
   Beta-Bernoulli model (prior α = 2, β = 1; decay γ = 0.97; loss weight κ = 1.5) fed by explicit
   feedback and trajectory outcomes on items the caller used; low utility moves an item to
   probation and then to a reversible eviction (defaults: probation at ≥ 2 observations and mean
   < 0.45; eviction at ≥ 3 observations and mean + 0.8416·σ < 0.40). Thresholds are calibrated by
   evaluation.
10. **Content-hash anchors.** Claims about code may carry a workspace-relative file path, a blake3
    hash and a symbol label; recall can verify the anchors of the items it returns and mark stale
    ones.
11. **Prospective memory (watchpoints).** Deferred obligations fire when an entity, a file glob or a
    tool is touched, and are completed explicitly.
12. **Banks, views and lineage** `[RC-12]`. Memory is partitioned into banks (organization, team,
    project, role, agent, session, user); a request reads an ordered view of banks and writes to
    banks it is granted. More specific banks win for single-valued predicates; rules apply from any
    bank in the view. Promotion of verified project heuristics to a role bank is explicit and
    approved. Lineage edges (`SPLIT_INTO`, `MERGED_INTO`, `RENAMED_TO`) keep history across
    refactors.

### 4. Query capabilities `[RC-7]`

- **Structured listing, counts and timelines** with filters on authority, subject, predicate, tags,
  text and validity windows, including a window around a referenced item (replaces natural-language
  intent routing and the two-pass temporal anchor).
- **Vector-seeded graph expansion** for symptom-style questions without explicit entity names.
- **Background entity consolidation** merging duplicate entities through a lineage pointer and a
  `MERGED_INTO` claim, without rewriting history.

### 5. Interfaces `[RC-10]`

- One canonical operation contract with JSON schemas, a closed error model and a versioning policy,
  exposed through: a Rust library, a one-shot CLI with a JSON envelope (`{ok, data, meta, error}`,
  exit codes 0/1/2), a stdio JSON-lines server for hosts, an optional Unix-socket server and an
  optional MCP server. Details: [interfaces](../agent-memory-interfaces.md).
- The CLI is self-describing: `--help`, `help <op>`, `schema <op>`, `guide`; outputs are stable and
  small (short refs, compact text rendering, token budgets).
- Core operations: `context`, `recall`, `check`, `remember`, `retain`, `revise`, `forget`,
  `feedback`, `trajectory.resolve`, `list`, `get`, `rule.*`, `note.*`, `watch.*`, `bank.*`,
  `extract.*`, `epoch.bump`, `maintain`, `export`, `import`, `model.*`, `ingest.manifests`,
  `status`, `hello`, `schema`.
- Earlier commands map as follows: `recall` and `check-conflicts` → `recall`, `check`; `retain
  --trust-ring` → `retain` (no trust flag); `commit-2pc` → `trajectory.resolve`; `watchpoint` →
  `watch.*`; `audit-upgrade` → `epoch.bump` (+ auditor in P4); `bootstrap-manifest` →
  `ingest.manifests`; `working-memory` → `note.*`; `daemon` and `worker --drain` → `serve` and
  `worker`; `inspect-blob` → context kit (deferred); `bench` → separate `agent-memory-bench` binary.
- Data portability: a versioned, streamed export format that moves memory between backends.

### 6. Verification

- **Deterministic CI suites with no live LLM** `[RC-15]`: temporal (supersession, retraction,
  expiry, history), rules and conflicts (transitive paths, subject non-conflicts, external
  downgrade, unresolved entities), retrieval (graded relevance, regression thresholds), governance
  (trust caps, injection attempts, utility, epochs, isolation), structured queries; plus interface
  contract, queue recovery, notes, migration, export/import and crash tests. Gates include rule
  recall = 1.0, contradiction leakage = 0 for current reads, conflict precision and recall = 1.0.
  Details: [evaluation](../agent-memory-evaluation.md).
- **Performance** `[RC-5]`: budgets per operation at 10k, 100k and 1M items, measured on reference
  hardware at phase exits.
- **External datasets** (LongMemEval, BEAM, others once confirmed): tracked with retrieval and QA
  metrics reported separately against baselines; targets set by the owner after a first baseline.

## Experience requirements

- **Single binary, zero required services**: the default build runs from one executable and one
  SQLite file with no container, graph server, Python sidecar, network access or model download.
  Heavy capabilities (local embeddings, HTTP extractors, Postgres, MCP) are features and opt-in
  configuration.
- **Non-blocking learning**: retaining a transcript returns immediately; extraction runs
  asynchronously in a worker and never on a read path.
- **Predictable rules**: a rule stated once by a person is never dropped from delivery, never
  silently weakened by utility or upgrades, and is checked transitively before actions; rules
  inferred from conversation are proposals until a person confirms them. `[RC-14]`
- **Explainable answers**: conflicts cite the rule and the path (`Docling -REQUIRES_RUNTIME->
  Python_Runtime`); every item carries its trust, bank, validity and provenance; suspect and
  untrusted content is labelled as such.
- **Easy for agents**: about ten verbs, self-describing help and schemas, short refs, a compact
  text form, strict input validation with actionable errors.
- **Private by default**: secrets are redacted before storage; transcripts expire; anything can be
  forgotten for good.
