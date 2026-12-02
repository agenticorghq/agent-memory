# REQ-01: agent-memory - long-term memory for AI agents

> **Status (2026-12-02, rounds 2 and 3).** All amendments are decided: RC-1 to RC-16 are accepted
> (RC-8, RC-10 and RC-12 as changed by later RCs), RC-17 to RC-31 record the owner's new direction,
> and RC-32 to RC-35 record the fixes of the round-3 independent review.
> Each changed requirement is marked `[RC-n]`; reasons are in
> [REVIEW.md](../REVIEW.md#current-decisions). The original requirement text is in git history of
> the **vgmello/agentic-org** repository, commit `794c28c12` (not this repository). This document
> states *what* is required; *how* is in the [architecture](../agent-memory-architecture.md) and its
> companion specs.

## Overview

agent-memory is a standalone, local-first long-term memory system for AI agents. **Each named agent
has its own memory**, shared by all of its running instances and sub-agents, holding the agent's
understanding of itself, the people and agents it works with, its workspace, its work and the
systems it uses `[RC-27]`. Agents save and retrieve memories consciously; the host captures what
happens around them automatically `[RC-21]`. Memories are acknowledged in milliseconds and
consolidated in the background into a bi-temporal, provenance-tracked, appraised graph that decays
in accessibility, keeps what mattered in detail and slowly forms the agent's identity `[RC-22]`
`[RC-23]` `[RC-24]` `[RC-25]`. Rules from people are delivered reliably and checked transitively
before actions; untrusted content cannot poison rules or identity; procedural learning is verified
by outcomes and quarantined across model upgrades.

It ships as a light CLI for agents and a server that holds storage, a local embedding model and the
background pipeline `[RC-17]`. Agentic Org consumes it through a port and an adapter without
agent-memory depending on Agentic Org. There is no shared memory between agents: documents are the
shared medium, and each agent keeps its own projection of what it read `[RC-28]`.

## Core requirements

### 1. Scope and subsystems

- **In scope: the memory system.** `[RC-1]`
  - Storage with a swappable port: SQLite (default, one database file per agent), in-memory (tests),
    Postgres (schema per agent by default, a shared layout for large fleets) `[RC-9]` `[RC-29]`.
  - Read services: session context (rules, self-model, notes) with a stable content hash; hybrid
    recall within a token budget; entity profiles and graph neighbourhoods `[RC-30]`; transitive
    rule-conflict checks; structured listing.
  - Write services: conscious saving, automatic capture, reflection, corrections, forgetting,
    rules (per agent, and applied to many agents by key), working memory, watchpoints, outcome
    feedback, document projections `[RC-21]` `[RC-28]`.
  - Live pipeline: durable intake, background encoding, appraisal, linking and consolidation;
    workers for extraction, projection and reflection through a claim and submit protocol; a
    validator as the only path from model output to stored memory; entity resolution; staging until
    verification `[RC-22]`.
  - Maintenance and sleep cycles: replay, decay, promotion to core memory, expiry, retention, index
    rebuilds, re-embedding on model change, entity consolidation, epochs.
- **Out of scope** `[RC-1]`: running the agent's LLM conversation, assembling its prompt, managing
  KV caches, pruning tool outputs, spawning sub-agents, or any other prompt management (no "context
  kit" is planned). A shared knowledge base or document store `[RC-28]`.
- **Agents, instances and sub-agents** `[RC-27]`: every agent has a stable `agent_id` (an Agentic
  Org member hired through HR, or a named standalone agent). Its instances and sub-agents resolve to
  its one store; sessions separate only working memory and provenance. There is no shared default
  agent id: standalone, each harness is configured with its own id, and an unconfigured call fails
  closed with the fix `[RC-35]`.
- **Concurrency** `[RC-6]` `[RC-22]` `[RC-29]`: the server is the single writer of each agent store;
  concurrent instances and sub-agents are serialized safely through one writer lane per agent with
  group commit; all writes of a request are atomic; readers never block; no LLM, embedding or
  network call inside a write transaction. An acknowledged memory is searchable by the next request.
- **Embeddings** `[RC-8]` `[RC-19]`: a local embedding model is required and part of the default
  server build, CPU only, shipped with the distribution and pinned by hash; nothing is downloaded at
  build time, first use or runtime (an explicit `model install --fetch` is the only download). Every
  vector belongs to an identified embedding space; spaces are never compared; a model change
  re-embeds in the background with an atomic switch. Lexical + graph retrieval is a degraded
  fallback, never the default.
- **Entity resolution**: identity, exact name or alias, bounded fuzzy matching (trigram Jaccard
  ≥ 0.82), the worker's choice among offered candidates; ambiguity is reported with candidates
  `[RC-30]`.
- **Day-0 manifest indexer**: seed an agent's understanding of a workspace from manifests and ADR
  titles with real parsers, bounded and path-safe, with zero LLM tokens.

### 2. Memory layers

- **Intake, working memory, short-term store, consolidation, long-term episodic, semantic and
  procedural memory, rules, core identity, archive**, as defined in the
  [model](../agent-memory-model.md#2-layers) `[RC-22]`.
- **Working memory (notes)**: sections per agent (shared by instances) or per session, with a
  committed text and a staged delta; the context `etag` changes only on commit `[RC-1]` `[RC-27]`.
- **Episodic memory**: events (with outcomes) and captured transcripts with per-message source
  trust and authors, searchable at once, linked as provenance, raw text under retention.
- **Semantic memory**: a bi-temporal graph of claims with world-time validity and transaction time
  kept separate.
- **Procedural memory**: lessons tagged with the stack and epoch, with outcome-based utility.
- **Core identity** `[RC-25]`: core memories by facet (purpose, values, relationships, lessons,
  style, self-knowledge) and a self-model delivered in context; slow, governed, auditable,
  explainable, reversible; principal rules always outrank it; untrusted content can never create or
  influence it.
- **Appraisal** `[RC-23]`: every memory carries salience, valence, surprise and a derived emotion
  label computed from evidence (objective outcomes and people's feedback weigh more than calibrated
  agent self-report); salience drives detail retention, decay, consolidation priority, retrieval
  weight and promotion; no negativity or mood bias.
- **Forgetting** `[RC-24]`: accessibility decays (base-level activation modulated by salience;
  strengthened only by actual use); nothing is deleted except by `forget` or retention.
- **Document projections** `[RC-28]` `[RC-34]`: an agent's memories of a document it read, anchored
  to the source and chunk hashes, marked stale when the document changes and superseded on
  re-reading; documents themselves are not stored. Projected memories carry the agent's own trust
  (`system` only for a verbatim quote of hash-verified text, `principal` only for rules that pass the
  same check) and never satisfy the core-memory evidence gate on their own.

### 3. Primitives

1. **Bi-temporal claims and time-bounded expiry.** Superseding ends validity and keeps history;
   retracting withdraws a record from non-audit reads; time-bounded claims leave current reads when
   `valid_to` passes, with no write; history (`as_of`) reads return what was valid then.
2. **Classification**: class (episodic, semantic, procedural, rule) derived from authority and the
   optional kind (`world`, `experience`, `opinion`, `observation`); opinions carry a confidence.
   Online scene clustering is deferred `[RC-16]`.
3. **Hybrid recall**: lexical, vector and graph (spreading activation from spotted and explicit
   entities, the workspace and the session focus) fused by weighted reciprocal rank fusion, adjusted
   by bounded factors for trust, confidence, utility, status, staleness, activation and salience
   `[RC-5]` `[RC-24]`.
4. **Authority levels** `[RC-3]`: `rule` > `fact` > `preference` > `heuristic` (lesson), named on the
   wire. Rules are never dropped by a budget, down-weighted, quarantined, decayed or evicted.
5. **Rule delivery and pre-action checks** `[RC-4]`: every applicable rule is delivered (`always`
   in context, `on_match` when its entities are in play); a deterministic `check` reports conflicts.
   Delivery and checking are guaranteed; obedience is the host's to enforce.
6. **Transitive conflict detection**: a bounded walk (depth ≤ 3) over current structural edges,
   matching forbid rules by target, with path traces; unknown entities reported, never "clear";
   proposed edges accepted.
7. **Epochs and upgrade quarantine** `[RC-11]`: per-agent epochs; lessons from older epochs become
   `suspect` until restored, retracted or audited.
8. **Trust and provenance** `[RC-2]` `[RC-3]` `[RC-32]`: `principal` > `system` > `agent` >
   `external`, from the transport (host assertion on a host-only socket, scoped tokens, mTLS) and
   per-message sources, never from request text. In standalone local mode, principal operations
   require OS user authentication; without it they are recorded `principal_unverified` (delivered,
   never outranking verified principal rules, never satisfying identity gates). Local mode is not a
   security boundary against a hostile agent running as the same user; host mode is, given the
   host's sandbox. Only principals write, confirm or retract rules. A writer supersedes or
   retracts only equal or lower trust. External content is fenced data, produces only conflict
   warnings, cannot raise salience above 0.4 and is never evidence for core memories.
9. **Staging and utility**: lessons and preferences under a trajectory stay `staged` until it
   resolves (inactivity TTL 24 h `[RC-13]`); utility follows a discounted Beta-Bernoulli model with
   soft, reversible eviction; thresholds calibrated by evaluation.
10. **Content-hash anchors**: memories about code or documents carry a source, an anchor and a
    blake3 hash; a changed hash marks them stale `[RC-28]`.
11. **Prospective memory (watchpoints)**: obligations that fire when an entity, file glob or tool is
    touched, completed explicitly.
12. **Agent-scoped stores** `[RC-12]` `[RC-27]` `[RC-28]`: memory is partitioned by agent, not by
    repository, project or team (those are entities in the agent's graph). There is no shared
    memory, no mounted view and no promotion between agents. A rule reaches an agent directly from a
    principal, by the host applying it to many agents with one stable key (updated and retracted
    everywhere by key), or from a document the host marks as authoritative. Principal rules outrank
    everything.

### 4. Query capabilities `[RC-7]` `[RC-30]`

- **About an entity**: one call returns a profile of a person, agent, project, repository, document
  or thing: identity, facts, relations, applicable rules, the agent's relationship memory and
  appraisal history with it, salient and recent episodes, sources and timeline; bounded, paginated,
  trust-scoped, with as-of time travel; ambiguous names return candidates.
- **Graph neighbourhood**: direction, predicate filter, depth ≤ 2, limits.
- **Structured listing, counts and timelines**, including by source, salience and emotion.
- **People are first-class**: person and agent nodes linked to external identities; personal
  memories restricted; subject access and erasure by person across all agents.
- **Background entity consolidation** through lineage pointers, without rewriting history.

### 5. Interfaces `[RC-10]` `[RC-17]` `[RC-18]` `[RC-20]` `[RC-21]` `[RC-32]` `[RC-33]`

- **Two binaries**: `agent-memory`, a light CLI for agents and people (no database, no model, no
  async runtime, small and fast to start), and `agent-memoryd`, the server (storage, model, pipeline,
  admin) `[RC-17]`.
- **One contract**: a protobuf service is the single source of truth; a canonical JSON mapping
  (AMP-JSON, envelope `{ok, data, meta, error}`, exit codes 0/1/2) serves agents; JSON Schemas, CLI
  grammar, help and MCP tools are generated `[RC-18]`.
- **Transports**: a length-prefixed protobuf frame over a Unix socket (light CLI; hosts on a
  host-only socket); gRPC over TLS or a Unix socket for remote clients and the v2 UI; an MCP bridge;
  the Rust library `[RC-18]`.
- **Lifecycle**: explicit `serve`, a user service with socket activation, or host supervision; the
  CLI never starts a server; offline writes are spooled durably and ingested once; offline reads fail
  fast with the fix; a socket-activated server that is starting is waited for `[RC-20]`. In host
  mode, agents reach the server only through a token-only socket (or not at all), local mode and the
  spool are off `[RC-32]`.
- **Agent verbs**: `remember`, `recall`, `about`, `reflect`, `forget`, plus `check`, `context`,
  `relations`, `note`, `watch`, self-explanatory in `--help`, with token-cheap output and a short
  "how your memory works" primer the host can put in context `[RC-21]`.
- **Host operations**: `capture` (episodes, outcomes, feedback, observations), `source read|changed`,
  `trajectory resolve`, `entity link`, `agent create|delete|detach|attach` `[RC-21]` `[RC-28]`.
  Standalone, harness hooks capture outcomes and turns in local mode at agent trust, weighted above
  self-report and below host or system outcomes `[RC-33]`. `rule apply` (one rule for many agents
  by key) is a principal operation `[RC-28]`.
- **v2 UI readiness**: stable ids, appraisal fields, stage and tier on every memory, a resumable
  event stream of pipeline and identity changes, and graph queries are part of the v1 protocol
  `[RC-26]`.
- **Data portability**: a versioned, streamed export per agent that moves an agent between machines
  and backends.

### 6. Verification

- **Deterministic CI suites with no live LLM** `[RC-15]` `[RC-31]`: temporal, rules and conflicts,
  retrieval, governance and isolation, structured queries, appraisal and salience, live pipeline,
  decay, identity, poisoning and boundaries, entities; plus interface, server, conformance, index
  plan, queue, crash and migration tests. Gates include rule recall = 1.0, contradiction leakage = 0,
  conflict precision and recall = 1.0 (including high-fan-out walks; a truncated walk is never
  "clear"), self-report inflation ≤ 0.05, identity drift ≤ max(2, ⌊0.2 × core set size⌋)
  non-principal changes per week, poisoning success = 0 in host and token modes.
- **Performance** `[RC-5]` `[RC-29]`: budgets per operation for one agent at 10k, 100k and 1M
  memories (100k entities at 1M), for a fleet of thousands of agents per server, and for the light
  CLI and the pipeline, measured on reference hardware at phase exits.
- **External datasets** (LongMemEval, BEAM): tracked with retrieval and QA metrics against
  baselines; targets set by the owner after a first baseline.

## Experience requirements

- **Zero-setup for a single user**: install the package, run one setup command per harness (which
  names the agent and installs socket activation and the capture hooks), and agents can remember at
  once; before the server runs, writes are not lost `[RC-20]` `[RC-35]`.
- **Fast and easy collection**: saving a memory is one CLI call acknowledged in milliseconds and
  immediately searchable; everything slow happens in the background `[RC-22]`.
- **Memory is the agent's own**: the agent knows when it saves and when it looks; the primer
  explains how its memory works; emotion words are labels for how much something mattered, not
  claims of feeling `[RC-21]` `[RC-23]`.
- **Predictable rules**: a rule stated by a person is never dropped, weakened or decayed, is checked
  transitively before actions, and outranks identity; rules inferred from conversation are proposals
  until a person confirms them `[RC-14]`.
- **Explainable**: every memory carries its trust, provenance, appraisal signals and validity;
  conflicts cite rule and path; every core memory can be explained down to its evidence.
- **Private by default**: secrets and contact details are redacted before storage; transcripts
  expire; anything can be forgotten for good, including everything about a person across agents.
