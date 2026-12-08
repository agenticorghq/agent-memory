# REQ-01: agent-memory - long-term memory for AI agents

> **Status (2026-12-02, rounds 2 to 12; round 18, 2026-12-08).** All amendments are decided: RC-1 to RC-16 are accepted
> (RC-8, RC-10 and RC-12 as changed by later RCs), RC-17 to RC-31 record the owner's new direction,
> RC-32 to RC-35 the fixes of the round-3 independent review, and RC-36 to RC-46 the owner's round-4
> decisions, including RC-46 (no signed builds in the current scope). RC-32 and RC-35 are superseded
> by RC-45 and RC-44. RC-47 to RC-50 (round 5) record the results of spikes S-1, S-2 and S-3: the
> light CLI transport, the embedding runtime and its re-budget, SQLite now with Turso later, and
> search at 1M memories. RC-51 and RC-52 (round 6) record the owner's HTTP/JSON API in place of
> gRPC, and the wire-protocol rules folded into the IDL. RC-53 to RC-56 (round 7) record what the
> first evaluation fixtures needed: typed read results, a bench-only settle control, entity kind
> hints from P1a, and deterministic rule delivery. RC-57 to RC-59 (round 8) record the Linux half
> of spike S-5: an honest polkit password check, FIDO2 as the strong admin presence, and the Linux
> keystores and token cache (RC-57, RC-58 and RC-59's Secret Service part are superseded by RC-71
> in round 18). RC-60 to RC-64 (round 9) record spike S-7: durable commits off the CPU threads, power
> loss verified with negative controls, honest fleet budgets, cheap migrations, and the conditions of
> Postgres `schema_per_agent`. RC-65 and RC-66 (round 10) record spikes S-6 and S-8: vector search
> over centred binary codes, and frequent lexical terms kept for scoring with mixed queries at 1M
> re-budgeted; libSQL was measured and not adopted. RC-67 to RC-69 (round 11) record the measured
> 1M vector results and the LongMemEval baseline: binary codes in a table of their own with a
> cold-open budget, a small-store floor for frequent terms with absent words reported, and lexical
> search at 1M re-budgeted to 70 ms. RC-70 (round 12) records the owner's eval-first build order.
> RC-71 and RC-72 (round 18) record two owner decisions: access by credential only (no OS-level
> admin presence, no Secret Service keystore; isolation between agents is the host sandbox's job),
> and recall back to a sandboxed agent within 99 ms end to end.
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
`[RC-23]` `[RC-24]` `[RC-25]` `[RC-37]`. Rules from the admin are delivered reliably and checked
transitively before actions; untrusted content cannot poison rules or identity; procedural learning
is verified by outcomes and quarantined across model upgrades.

It ships as a light CLI for agents and a server that holds storage, a local embedding model and the
background pipeline `[RC-17]`, reachable over TLS as well as a local socket `[RC-42]`. Exactly two
roles exist: an agent sees and writes only its own memory, the admin sees and manages everything
`[RC-38]`. Any host, Agentic Org included, is an admin client of the admin management API;
agent-memory knows nothing about hosts and depends on none `[RC-43]`. There is no shared memory
between agents: documents are the shared medium, and each agent keeps its own projection of what it
read `[RC-28]`.

## Core requirements

### 1. Scope and subsystems

- **In scope: the memory system.** `[RC-1]`
  - Storage with a swappable port: SQLite (default, one file per agent; Turso, the owner's
    preferred engine, later behind the same port once it meets explicit entry criteria), in-memory
    (tests), Postgres (schema per agent by default up to 1,000 agents, a shared layout for large fleets) `[RC-9]` `[RC-64]`
    `[RC-29]` `[RC-41]` `[RC-49]`.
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
  - Maintenance and sleep cycles: replay, decay, identity formation, expiry, index rebuilds,
    re-embedding on model change, entity consolidation, epochs; transcript retention only when the
    admin opts in `[RC-39]`.
- **Out of scope** `[RC-1]`: running the agent's LLM conversation, assembling its prompt, managing
  KV caches, pruning tool outputs, spawning sub-agents, or any other prompt management (no "context
  kit" is planned). A shared knowledge base or document store `[RC-28]`.
- **Agents, instances and sub-agents** `[RC-27]` `[RC-44]`: every agent has a stable, opaque
  `agent_id`. A repository names its agents in committed identity files
  (`.agents/agent-memory/<handle>/agent-memory.json`, no secrets); the same file on another machine
  or instance means the same agent and the same memory. The agent is resolved from an explicit
  choice, the user telling the agent who it is, or the only identity file in the repository;
  otherwise the call fails with `ambiguous_agent` and the agent asks the user. Instances and
  sub-agents resolve to the agent's one store; sessions separate only working memory and
  provenance.
- **Concurrency** `[RC-6]` `[RC-22]` `[RC-29]` `[RC-60]`: the server is the single writer of each agent store;
  concurrent instances and sub-agents are serialized safely through one writer lane per agent with
  group commit; all writes of a request are atomic; readers never block; no LLM, embedding or
  network call inside a write transaction. An acknowledged memory is searchable by the next request
  and survives power loss; many agents writing at once must not be limited by one fsync per writer
  thread.
- **Embeddings** `[RC-8]` `[RC-19]` `[RC-36]`: a local embedding model is required, CPU only,
  downloaded on demand (not bundled), pinned by hash in the server binary, cached in the server's
  data directory, from a configurable mirror; `model install --from <file>` installs it offline.
  Until it is ready the server serves lexical + graph retrieval (degraded) and reports progress.
  It runs exactly (cosine ≥ 0.999 against the reference) on CPU with a safe loader, within the
  re-budgeted latency (query p95 ≤ 45 ms at ≤ 16 tokens, ≤ 80 ms at ≤ 64 tokens) and throughput
  (≥ 1,000 tokens/s per background thread); saving a memory never waits for it `[RC-48]`.
  Every vector belongs to an identified embedding space; spaces are never compared; a model change
  re-embeds in the background with an atomic switch.
- **Entity resolution**: identity, exact name or alias, bounded fuzzy matching (trigram Jaccard
  ≥ 0.82), the worker's choice among offered candidates; ambiguity is reported with candidates
  `[RC-30]`. Writes can hint an entity's kind (person, service, library, ...) from the first phase
  `[RC-55]`.
- **Day-0 manifest indexer**: seed an agent's understanding of a workspace from manifests and ADR
  titles with real parsers, bounded and path-safe, with zero LLM tokens.

### 2. Memory layers

- **Intake, working memory, short-term store, consolidation, long-term episodic, semantic and
  procedural memory, rules, core identity, archive**, as defined in the
  [model](../agent-memory-model.md#2-layers) `[RC-22]`.
- **Working memory (notes)**: sections per agent (shared by instances) or per session, with a
  committed text and a staged delta; the context `etag` changes only on commit `[RC-1]` `[RC-27]`.
- **Episodic memory**: events (with outcomes) and captured transcripts with per-message source
  trust and authors, searchable at once, linked as provenance, kept until forgotten `[RC-39]`.
- **Semantic memory**: a bi-temporal graph of claims with world-time validity and transaction time
  kept separate.
- **Procedural memory**: lessons tagged with the stack and epoch, with outcome-based utility.
- **Core identity** `[RC-25]` `[RC-37]`: core memories by facet (purpose, values, relationships,
  lessons, style, self-knowledge) and a self-model delivered in context. Facets are created, formed
  and evolved as an emergent result of the agent's memories, with no human approval; every change
  carries its lineage (which memories caused it, with ids and weights) and is explainable. Automatic
  integrity gates (evidence thresholds, no external-only lineage, rate and probation, a drift
  budget) keep it slow; the admin can view, edit and revert any facet (an edit is an admin-sourced
  memory in the lineage) and follows a change feed. Admin rules always outrank it; untrusted
  content can never create or influence it.
- **Appraisal** `[RC-23]`: every memory carries salience, valence, surprise and a derived emotion
  label computed from evidence (objective outcomes and people's feedback weigh more than calibrated
  agent self-report); salience drives detail retention, decay, consolidation priority, retrieval
  weight and identity formation; no negativity or mood bias.
- **Forgetting** `[RC-24]` `[RC-39]`: accessibility decays (base-level activation modulated by
  salience; strengthened only by actual use); memories are kept until the agent is told to forget.
  Forgetting is per agent (the admin can fan out); forgetting a person pseudonymises them: a stable
  placeholder replaces the person, names, aliases, identity links and identifying attributes are
  removed, name mentions in memory and episode text are redacted through mention spans, affected
  rows are re-embedded and re-indexed, and every memory, lesson and relationship is kept, with an
  audit trail that never holds the erased name.
- **Document projections** `[RC-28]` `[RC-34]`: an agent's memories of a document it read, anchored
  to the source and chunk hashes, marked stale when the document changes and superseded on
  re-reading; documents themselves are not stored. Projected memories carry the agent's own trust
  (`system` only for a verbatim quote of hash-verified text, `admin` only for rules that pass the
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
5. **Rule delivery and pre-action checks** `[RC-4]` `[RC-56]`: every applicable rule is delivered
   (`always` in context, and any rule when its entities are in play: named, spotted in the query,
   touched, or reached by the conflict walk; never because of session history or the embedding
   model); delivered rules are typed in every read result as well as rendered `[RC-53]`; a
   deterministic `check` reports conflicts. Delivery and checking are guaranteed; obedience is the
   host's to enforce.
6. **Transitive conflict detection**: a bounded walk (depth ≤ 3) over current structural edges,
   matching forbid rules by target, with path traces; unknown entities reported, never "clear";
   proposed edges accepted.
7. **Epochs and upgrade quarantine** `[RC-11]`: per-agent epochs; lessons from older epochs become
   `suspect` until restored, retracted or audited.
8. **Roles, trust and provenance** `[RC-2]` `[RC-3]` `[RC-38]` `[RC-45]`: two roles, `agent` (its
   own memory only) and `admin` (everything), from credentials, never from request text. Content
   trust: `admin` > `system` > `person` > `agent` > `external`; agents write at `agent` trust; only
   admin connections relay other trust, per message. Credentials are usable but not exportable,
   scoped, short-lived, revocable and audited. **The memory server enforces what a credential may
   do to memory, nothing else** `[RC-71]`: an agent credential reaches its own agent's memory only,
   an admin credential everything; admin is whoever holds an admin credential (the owner's key file
   or a host's service key), and every admin action is audited with the credential. The server has
   no concept of OS users. A same-OS-user agent that can run the CLI can use whatever the CLI uses
   and read whatever the CLI can read; real isolation between agents comes from a host sandbox with
   a broker or injected short-lived per-agent tokens. Only
   the admin writes, confirms or retracts rules. A writer supersedes or retracts only equal or lower
   trust. External content is fenced data, produces only conflict warnings, cannot raise salience
   above 0.4 and is never evidence for core memories.
9. **Staging and utility**: lessons and preferences under a trajectory stay `staged` until it
   resolves (inactivity TTL 24 h `[RC-13]`); utility follows a discounted Beta-Bernoulli model with
   soft, reversible eviction; thresholds calibrated by evaluation.
10. **Content-hash anchors**: memories about code or documents carry a source, an anchor and a
    blake3 hash; a changed hash marks them stale `[RC-28]`.
11. **Prospective memory (watchpoints)**: obligations that fire when an entity, file glob or tool is
    touched, completed explicitly.
12. **Agent-scoped stores** `[RC-12]` `[RC-27]` `[RC-28]`: memory is partitioned by agent, not by
    repository, project or team (those are entities in the agent's graph). There is no shared
    memory, no mounted view and no promotion between agents. A rule reaches an agent directly from the
    admin, by the admin applying it to many agents with one stable key (updated and retracted
    everywhere by key), or from a document an admin client marks as authoritative. Admin rules
    outrank everything.

### 4. Query capabilities `[RC-7]` `[RC-30]`

- **About an entity**: one call returns a profile of a person, agent, project, repository, document
  or thing: identity, facts, relations, applicable rules, the agent's relationship memory and
  appraisal history with it, salient and recent episodes, sources and timeline; bounded, paginated,
  trust-scoped, with as-of time travel; ambiguous names return candidates.
- **Graph neighbourhood**: direction, predicate filter, depth ≤ 2, limits.
- **Structured listing, counts and timelines**, including by source, salience and emotion.
- **Typed results** `[RC-53]`: every read returns what its text renders as typed data (ranked
  memories with scores, delivered rules, conflicts, evidence), within the same budget, so a host
  that does not render text loses nothing.
- **Search stays within budget at 1M memories per agent** `[RC-50, RC-65, RC-66, RC-67, RC-68, RC-69]`:
  every query term counts in lexical ranking; in large stores, terms too frequent to search are
  scored on the candidates that the rarer terms find, and queries made only of such terms rank a
  bounded window of recent matches, with a quality gate against unrestricted ranking on memory-like
  text and on a public benchmark (BEIR NQ); small stores rank with every term; query words that
  appear in no memory never empty the results and are reported as absent. At 1M memories a question
  with mid-frequency terms may take up to 70 ms p95 (owner re-budget, rounds 10 and 11). Vector
  search runs over compact binary codes, centred on a fixed per-model mean and held in memory, with
  an exact rerank and a recall gate on real embeddings at 100k and 1M memories (measured at 1M:
  0.977, and 0.969 for questions); after a cold open the codes are loaded within 1 s at 1M.
- **Recall returns to a sandboxed agent within double-digit milliseconds** `[RC-72]`: `recall` p95
  ≤ 99 ms end to end, from the light CLI in a sandbox over TLS to a server on the same host, at 10k
  and 100k memories and any query length; recall plans to a deadline, leaves out a vector branch
  that is late and says so; at 1M memories it waits only for its lexical and graph generators.
- **People are first-class** `[RC-39]`: person and agent nodes linked to external identities;
  personal memories never used as identity evidence; the admin reads about a person across agents
  and can forget (pseudonymise) a person in every agent store that knows them.
- **Background entity consolidation** through lineage pointers, without rewriting history.

### 5. Interfaces `[RC-10]` `[RC-17]` `[RC-18]` `[RC-20]` `[RC-21]` `[RC-33]` `[RC-40]` `[RC-42]` `[RC-43]` `[RC-44]` `[RC-45]`

- **Two binaries**: `agent-memory`, a light CLI for agents and people (no database, no model, no
  async runtime, small and fast to start), and `agent-memoryd`, the server (storage, model, pipeline,
  admin) `[RC-17]`.
- **One contract**: a protobuf service is the single source of truth; a canonical JSON mapping
  (AMP-JSON, envelope `{ok, data, meta, error}`, exit codes 0/1/2) serves agents; JSON Schemas, CLI
  grammar, help and MCP tools are generated `[RC-18]`.
- **Transports** `[RC-18]` `[RC-42]`: network first. The server listens on TCP with TLS (loopback
  or remote) from the first usable phase, and the light CLI speaks it, because sandboxed agents
  cannot reach the server's private directory or socket; a Unix socket stays for trusted local use.
  The light CLI uses the length-prefixed protobuf frame over both, with TLS 1.3 and the server key
  pinned, a token on every connection, no session resumption for now, and stays within ≤ 3 MB, ≤ 25
  linked crates and p95 ≤ 6 ms per call `[RC-47]`. An HTTP/JSON API on the same TLS port serves the
  browser UI, scripts, clients in languages other than Rust and any host that prefers HTTP: the same operations and messages in JSON, streams
  as Server-Sent Events, bearer tokens, and a same-origin cookie session for the browser UI; gRPC is
  not used `[RC-51]`. Every call gets exactly one outcome, cancellation and deadlines included
  `[RC-52]`. An MCP bridge; the Rust library.
- **Lifecycle** `[RC-20]` `[RC-40]`: `agent-memoryd serve` in the foreground, or supervision by a
  host or an operator; no socket activation, no shipped launchd or systemd units; the CLI never
  starts a server; offline writes are spooled durably and replayed once by the client with its own
  credential; offline reads fail fast with the fix.
- **Access** `[RC-38]` `[RC-44]` `[RC-45]` `[RC-46]` `[RC-57]` `[RC-58]` `[RC-59]` `[RC-71]`: agent identity files and resolution (`init`,
  `whoami`, `login`, `logout`); per-machine device keys in the OS keystore, challenge-response,
  short-lived tokens, device-code enrollment approved by an admin credential (automatically by the
  CLI with the owner admin key on the owner's machine), admin by credential only, without OS-level
  presence checks `[RC-71]`; Linux keys in a `0600` key file, a TPM in P2; a threat
  model per deployment that says what a sandbox, not the server, must isolate. Nothing requires a
  signed or notarized binary, entitlements or an Apple Developer ID.
- **Agent verbs**: `remember`, `recall`, `about`, `reflect`, `forget`, plus `check`, `context`,
  `relations`, `note`, `watch`, self-explanatory in `--help`, with token-cheap output and a short
  "how your memory works" primer the host can put in context `[RC-21]`.
- **Host and admin operations** `[RC-21]` `[RC-28]` `[RC-43]`: `capture` (episodes, outcomes,
  feedback, observations), `source read|changed`, `trajectory resolve`, `entity link`; the admin
  management API any host uses: register or create agents, list, delete, issue and revoke
  credentials, export, import and move agents, status. Standalone, harness hooks capture outcomes
  and turns with the agent's credential at agent trust, weighted above self-report and below host or
  system outcomes `[RC-33]`. `rule apply` (one rule for many agents by key) is an admin operation.
- **v2 UI readiness**: stable ids, appraisal fields, stage and tier on every memory, a resumable
  event stream of pipeline and identity changes, and graph queries are part of the v1 protocol
  `[RC-26]`.
- **Data portability**: a versioned, streamed export per agent that moves an agent between machines
  and backends.

### 6. Verification

- **Deterministic CI suites with no live LLM** `[RC-15]` `[RC-31]` `[RC-54]`: temporal, rules and conflicts,
  retrieval, governance and isolation, structured queries, appraisal and salience, live pipeline,
  decay, identity, poisoning and boundaries, entities; plus interface, server, conformance, index
  plan, queue, crash and migration tests. Gates include rule recall = 1.0, contradiction leakage = 0,
  conflict precision and recall = 1.0 (including high-fan-out walks; a truncated walk is never
  "clear"), self-report inflation ≤ 0.05, identity drift ≤ max(2, ⌊0.2 × core set size⌋)
  non-admin changes per week, lineage completeness = 1.0, poisoning success = 0, no admin effect from
  an agent credential, forgetting residue = 0 (no erased name left anywhere in a store). The suites
  control read-after-write through the engine (drain the pipeline, or pause it at intake), never
  through a protocol field; contradiction leakage is measured on settled stores.
- **Evaluation first** `[RC-70]`: the engine and its evaluation harness are built and measured
  before the server, the light CLI and the access layers: the quality suites run in process on the
  engine from the first phase, and a public benchmark (LongMemEval) runs through the engine before
  agents use it. The content of the MVP does not change.
- **Performance** `[RC-5]` `[RC-29]` `[RC-62]`: budgets per operation for one agent at 10k, 100k and 1M
  memories (100k entities at 1M), for a fleet of thousands of agents per server (warm and cold opens
  of closed stores budgeted separately), and for the light CLI and the pipeline, measured on
  reference hardware at phase exits.
- **Durability verified** `[RC-61]`: a power-loss suite with negative controls in CI and a
  block-level metadata test before release; no acknowledged write may be lost.
- **Upgrades** `[RC-63]`: a schema upgrade never makes thousands of stores unavailable for long:
  migrations are cheap per store and run in the background, the store serving its old schema where
  that is safe.
- **External datasets** (LongMemEval, BEAM): tracked with retrieval and QA metrics against
  baselines; targets set by the owner after a first baseline.

## Experience requirements

- **Zero-setup for a single user** `[RC-20]` `[RC-40]` `[RC-44]`: install the package, run
  `agent-memoryd init` and `agent-memoryd serve`, run `agent-memory init <handle>` once per agent in
  its repository (enrollment is automatic for the same OS user), and agents can remember at once;
  the model downloads in the background while memory works in degraded mode; before the server runs,
  writes are not lost. Another machine joins with the committed identity file and `agent-memory
  login`.
- **Fast and easy collection**: saving a memory is one CLI call acknowledged in milliseconds and
  immediately searchable; everything slow happens in the background `[RC-22]`.
- **Memory is the agent's own**: the agent knows when it saves and when it looks; the primer
  explains how its memory works; emotion words are labels for how much something mattered, not
  claims of feeling `[RC-21]` `[RC-23]`.
- **Predictable rules**: a rule set by the admin is never dropped, weakened or decayed, is checked
  transitively before actions, and outranks identity; rules inferred from conversation are
  suggestions until the admin confirms them `[RC-14]`.
- **Explainable**: every memory carries its trust, provenance, appraisal signals and validity;
  conflicts cite rule and path; every core memory and every identity change can be explained down
  to its evidence, with weights.
- **Private by default**: secrets and contact details are redacted before storage; memories are
  kept until forgotten; anything can be forgotten for good, and forgetting a person pseudonymises
  them in each agent's memory while keeping what the agent learned `[RC-39]`.
