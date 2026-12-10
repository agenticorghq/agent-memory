# agent-memory: memory model

Status: design (revision of 2026-12-08, rounds 2 to 21, see [REVIEW.md](REVIEW.md#current-decisions); round 21: appraisal, activation and identity admin as P1b built them, AM-ADR-83 to 86 and 89).
This spec owns the cognitive model: layers, memory records, appraisal and salience, consolidation,
forgetting, identity and the human-to-agent translation. Mechanics live in the companion specs:
the live write pipeline in [ingestion §3](agent-memory-ingestion.md#3-live-write-path), ranking in
[recall §3](agent-memory-recall.md#3-recall-pipeline), tables in [storage](agent-memory-storage.md).

## 1. Stance

- **Memory belongs to one named agent.** Each agent (an Agentic Org employee hired through HR, or
  a named standalone agent) has its own memory: one store, one memory model, one self-model. All
  running instances and sub-agents of that agent share it and act as one individual; sessions and
  trajectories only separate their working memory and the provenance of what they saw
  ([architecture §10](agent-memory-architecture.md#10-tenancy-one-store-per-agent)).
- **One agent, many threads, one memory** (T1, round 27). A persistent agent is talked to for years
  in a main conversation and in threads forked from it. Threads are sessions of the same agent:
  there is no per-thread memory. What a thread learns is the agent's at once, and every memory
  records the thread it was learned in, its title and the host's link to reopen it, so the agent
  can go back for the conversation behind it (`get --trace`). A fork's copied context is not
  captured twice, and text the host injected (a carry-over document, a compaction summary) is never
  extracted ([interfaces §8.12](agent-memory-interfaces.md#812-capture)).
- The agent decides what to keep (`remember`), when to look (`recall`, `about`), what it learned
  (`reflect`) and what was wrong (`forget`). The host records what happens around the agent
  automatically (`capture`: turns, tests, CI, reviews, merges, reverts, costs, people's feedback).
  Both feed the same memory.
- The human model is a design source, not a claim about machine experience. Words such as
  "emotion", "sleep" and "core memory" name engineering functions defined below. Agents do not feel;
  the system records **appraisals**: how much an event mattered and why, from evidence.
- Where people's memory fails (false memories, drift on recall, mood bias, inflation by self-report),
  the system takes the function and drops the flaw. Where agents can do better (exact outcomes,
  verbatim archives, perfect provenance), the system does better.
- Every number in this spec is a default to calibrate with the evaluation suites
  ([evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites)), not a finding.

### 1.1 What an agent's memory is about

Everything in an agent's store is **that agent's understanding**, organized as one graph around a
`self` node. Repositories, projects, teams, people and other agents are entities in that graph,
not storage scopes: the same project can be known differently by two agents, as it would be by two
colleagues.

```
                         people (person)            other agents (agent)
                  "Ana leads backend; prefers      "Rex reviews my API changes;
                   small PRs" (relationship)         his reviews catch races"
                                  ╲                  ╱
   systems (service, tool,  ──────  SELF (agent) ──────  work (project, task outcomes,
   database, CI)                    purpose, values,      decisions, lessons)
   "CI is flaky on macOS"           style, lessons        "Atlas ships in Q1; I own retries"
                                  ╱                  ╲
                  workspace (repo, file, library)     organization (team, organization)
                  "billing/ uses banker's rounding"  "on-call rotation is weekly"
```

| Domain | Entities (node kinds) | Typical memories |
| --- | --- | --- |
| Self | `agent` (the `self` node) | Core memories, self-knowledge, own outcomes |
| People | `person` | Relationship memories, preferences, feedback received, what they said |
| Other agents | `agent` | What they are good at, what they told me, how our handoffs went |
| Workspace | `repo`, `file`, `library`, `runtime`, `service`, `database`, `protocol` | Structure, dependencies, conventions, pitfalls, content-hash anchors |
| Work | `project`, `document`, `concept` | Goals, decisions, task outcomes, lessons |
| Organization | `team`, `organization` | Who does what, processes as experienced |
| Systems | `tool`, `service` | How CI, deploy and review tools behave |

The session's workspace (the git root the agent runs in, or the host-declared repository) is a weak
seed for retrieval, so memories about the current repository rank higher without any hard scoping
([recall §2](agent-memory-recall.md#2-entity-resolution)).

### 1.2 No shared memory: documents, conversations and rules

agent-memory has **no shared knowledge mechanism**: no shared stores, no mounted views, no
propagation of memories between agents. Each agent's store holds only that agent's own memories.
Knowledge reaches an agent the way it reaches a person:

| Knowledge | How it reaches the agent | What the agent's store holds |
| --- | --- | --- |
| Knowledge that is not about the agent: handbooks, specs, standards, repository docs | **Documents**, outside agent-memory. The agent (or the host's worker on its behalf) reads them | The agent's own **projection**: what it took from the document, how it understood it, what it found salient, how it links to its work, plus the source reference and content hashes (§3.3). Two agents reading the same document hold different, independent memories of it |
| What a person or another agent said to this agent | A conversation, captured by the host or remembered by the agent | The agent's episodic memory of that interaction, with the speaker as an entity (`author`), the speaker's trust and provenance. Not a sharing channel: the speaker's own memory is untouched |
| A rule for this agent | The admin's `rule add` for that agent (a host records which person asked, as data) | A rule (`admin` trust) in the agent's store |
| A rule or standard for many agents | The admin applies it (often through a host) **to each agent** with one stable rule key and source reference, so it can be updated and retracted everywhere ([interfaces §8.9](agent-memory-interfaces.md#89-rules)); or it is stated in a document the host marks as authoritative, and the rule enters each reading agent's store only if it passes the verbatim-quote check (§3.3) | A rule in each agent's store, with its key and source |

Admin rules outrank everything in every agent's store, wherever they came from.

## 2. Layers

```
  agent: remember / reflect / read    host: capture (turns, outcomes, feedback)
              │                                   │
              ▼                                   ▼
 ┌──────────────────────────── INTAKE (inbox) ────────────────────────────┐
 │ durable ack in ms · redacted · lexically searchable at once             │
 └───────────────┬─────────────────────────────────────────────────────────┘
                 ▼
 ┌─ WORKING MEMORY (per session) ─┐   ┌──── SHORT-TERM STORE (hot) ─────────┐
 │ notes, session focus (recent   │◀─▶│ recent and unconsolidated memories,  │
 │ cues), staged items            │   │ full hybrid retrieval, recency boost │
 └────────────────────────────────┘   └───────────────┬──────────────────────┘
                                                      ▼  background
 ┌──────────────── CONSOLIDATION ("sleep") ───────────────────────────────┐
 │ encode · appraise · link (entities, graph, related memories) ·         │
 │ extract (transcripts) · project (documents) · dedupe/support ·         │
 │ supersede · gist vs detail · replay salient memories ·                 │
 │ reflect (lessons) · decay sweep · identity (form, evolve)              │
 └──────┬────────────────┬────────────────┬──────────────────┬───────────┘
        ▼                ▼                ▼                  ▼
   EPISODIC         SEMANTIC          PROCEDURAL          CORE IDENTITY
   events,          facts, prefs,     lessons, utility,   facets + self-model
   episodes         entity graph      epochs              (governed, slow)
        └────────── ARCHIVE: cold memories, archived detail, history ──────────┘
   RULES (people's constraints): outside the pipeline, always delivered, never decay
```

| Layer | Human analogue | Holds | Lifetime | Retrievable through |
| --- | --- | --- | --- | --- |
| Intake | Sensory register | Every accepted memory and capture event, as submitted (redacted) | Until encoded (ms to s) | Lexical recall, `get` (immediately after ack) |
| Working memory | Prefrontal working memory | Notes (objective, plan), session focus (entities and refs touched in the last turns), the trajectory's staged items | The session | `context`; focus primes recall |
| Short-term store | Hippocampal recent traces | The `hot` tier: memories not yet consolidated, or created or used within the last 72 h (the one definition, §6.2) | About 3 days after the last use | Full hybrid recall with recency weight |
| Consolidation | Sleep, replay | Background jobs, prioritized by salience | Continuous; sleep cycles when idle | n/a (state visible in `status` and events) |
| Episodic | Episodic memory | Events (what happened, outcomes) and episodes (transcripts) | Activation-governed; kept until forgotten | Recall EVENTS, `about`, timelines |
| Semantic | Semantic memory | Facts, preferences, the entity graph | Bi-temporal; accessibility decays | Recall FACTS, `about`, `relations`, `check` |
| Procedural | Procedural memory, habits | Lessons (heuristics), utility, epochs | Utility and epochs | Recall LESSONS |
| Core identity | Self-concept, autobiographical memory | Core memories by facet, emerging from the agent's memories; the self-model | Slow change, gated, with lineage | `context` SELF block |
| Rules | (none: social norms set by others) | The admin's constraints in the agent's store (given directly, applied to many agents by key, or adopted from an authoritative document) | Until the admin retracts | Always delivered; `check` |
| Archive | (none: perfect storage) | Cold memories, archived detail, superseded history | Until `forget` | `get`, `recall --deep`, `as_of` |

How they play together:

1. **Intake is never the bottleneck.** A write is acknowledged once it is durable and lexically
   indexed; everything else happens later ([ingestion §3](agent-memory-ingestion.md#3-live-write-path)).
2. **Working memory primes retrieval.** Entities the session touched recently seed spreading
   activation with a low weight, so recall follows the thread of the work without the agent
   restating it.
3. **The short-term store is the same storage as long-term memory** (one table, `tier = hot`), so
   nothing is copied and nothing is lost between layers. "Moving" a memory means changing its stage
   and tier.
4. **Consolidation turns traces into organized memory**: entities resolved, claims linked into the
   graph, duplicates merged into support counts, contradictions turned into supersessions or
   proposals, salient memories replayed and generalized into lessons.
5. **Core identity emerges only from consolidated, evidenced, trusted memories**, through automatic
   gates and with a recorded lineage (§8), and it feeds back into every session through the
   `context` block.

## 3. Memory records

### 3.1 Classes

| Class | What it is | Wire `kind` (agent-facing) | Authority | Example |
| --- | --- | --- | --- | --- |
| Episodic | Something that happened, with time and outcome | `event` | `fact` (kind `experience`) | "2026-11-03: Ana stopped my migration; I had no backup." |
| Semantic | A claim about the world, project or a person | `fact`, `preference` | `fact` (kind `world`), `preference` (kind `opinion`) | "Billing_Service owns invoice numbering." |
| Procedural | How to do something; what works | `lesson` | `heuristic` (kind `procedure`) | "Back up the database before running a migration." |
| Rule | A constraint set by the admin | (admin only, `rule add`) | `rule` | "Never deploy on Fridays." |
| Core | A memory that became part of the self-model | (identity formation, §8) | any of the above | "I value correctness over speed where production data is involved." |

Episodes (transcripts captured by the host) are evidence records, not memories: they are searchable,
cited as provenance, and distilled into memories by extraction
([ingestion §7](agent-memory-ingestion.md#7-extraction)).

### 3.2 Gist and detail

Every memory has a **gist** (`text`, ≤ 2,000 bytes, recommended ≤ 300) used for retrieval and
rendering, and an optional **detail** (≤ 64 KiB: a log excerpt, a diff summary, the full rationale)
kept verbatim after redaction: only the gist and the tags are sanitized at intake; a detail is
sanitized by the renderer when shown.

- The threshold is explicit: a `text` of at most 2,000 bytes is the gist. A longer `text` given
  without a separate detail becomes the detail, and the gist is its first sentences up to 300
  bytes, cut at a sentence boundary (`.`, `!` or `?` followed by whitespace or the end). When even
  the first sentence is longer than 300 bytes, the gist is cut at the last word boundary within 297
  bytes and ends with `...`. This is deterministic and happens at intake, so the memory is
  retrievable at once. A `text` over 2,000 bytes together with a separate detail is refused.
- **Only the gist is embedded.** A detail is found lexically while it is in the hot set (and with
  `deep` once archived), never by vector. Long content that must be found by meaning (a long chat
  turn, a long note) is written as several memories of at most 2,000 bytes, one per idea or
  paragraph, with a shared tag; that is the supported way today, and embedding chunked details is a
  later option ([architecture §13](agent-memory-architecture.md#13-deferred-and-out-of-scope)).
- **Content is immutable.** Consolidation never rewrites a gist or a detail (no reconsolidation
  drift). Better summaries, extracted claims and lessons are new memories linked `DERIVED_FROM` the
  original. Corrections are supersessions or retractions.
- Salience decides how long the detail stays in the searchable hot set (§4.6); storage is cheap, so
  "less detail" means archived (excluded from default search), not deleted. Raw transcripts are
  kept until forgotten, like every memory; only an admin-configured retention
  (`episode_retention_days`, off by default) purges them, and then salient memories first keep a
  bounded verbatim excerpt (≤ 4 KiB) of their evidence in their own detail.

### 3.3 Document projections

Reading a document is encoding: the agent keeps its own projection, shaped by its goals, not a
copy. agent-memory never stores or indexes documents as a corpus; retrieval over raw documents is
the host's job, or the agent re-reads.

| Element | What is kept |
| --- | --- |
| Source | A `document` (or `file`) entity plus a source record: id, URI or location, version label, content hash, the authority an admin client asserted (`none`, `system`, `admin`), and per-chunk anchors with their hashes. No document text |
| Whole-document memory | One semantic memory per read: what the document is, what it is for, and the agent's main takeaway for its own work |
| Chunk-level memories | Facts, procedures, decisions and constraints the agent found salient in specific sections, each anchored to `source + chunk anchor + chunk hash`. Salience decides gist only vs gist plus a verbatim excerpt (≤ 4 KiB) as detail (§4.6); goal relevance makes the projection agent-specific |
| Trust | A projection is the agent's understanding, so its memories carry `agent` trust, also for authoritative sources. Only a memory that is a verbatim quote of hash-verified text from a source asserted `system` or `admin` carries `system` trust, and only a rule that passes the same quote check in an `admin` source carries `admin` trust ([ingestion §9.4](agent-memory-ingestion.md#94-trust-rules-and-the-verbatim-quote-check)). Projected memories never satisfy the core-memory evidence gate on their own (§8.4) |

Re-reading is incremental: a new version's chunk hashes are compared with the anchors; memories
anchored to changed or removed chunks are marked **stale** (down-weighted, rendered `(source
changed)`), and re-reading those chunks supersedes them with new memories (history kept). "What do
I know from document X" and "which of my memories came from document X" are first-class queries
(`about <document>`, `list --source <document>`).

## 4. Appraisal and salience

### 4.1 Model

Each memory carries an **appraisal**: a small vector computed from evidence, plus its sources.

| Field | Range | Meaning |
| --- | --- | --- |
| `salience` S | 0..1 | How much this memory matters: drives detail, decay, priority, retrieval weight, identity formation |
| `valence` v | -1..1 | Good or bad for the agent's goals (success, praise vs failure, loss, rebuke) |
| `surprise` s | 0..1 | Prediction error: how far the outcome departed from what memory or the agent expected |
| `emotion`, `emotion2` | label | Derived name for the appraisal (§4.5); never an input of record |
| `signals` | list | Every contribution: channel, value, valence, source kind, source trust, evidence ref, time |

### 4.2 Channels and sources

Signals arrive from the host (`capture` outcome and feedback events), from the agent (`remember
--felt/--intensity/--outcome`, `reflect`), from extraction (a person's feedback found in a
transcript, cited by message) and from the engine itself (computed channels). Everything the
agent says about its own work (`--felt`, `--intensity`, and `--outcome` on `remember` or
`reflect`) enters the calibrated `self_report` channel, with its outcome tags kept for labels.
The `outcome` channel is fed by the host and deterministic checks. A harness hook's outcome (a test
command's exit status) is recorded as an `event` memory but feeds no channel (F1, round 26): how
much it mattered is the agent's call, through `reflect {outcome, from}` or `remember`'s
self-report.

| Channel | Weight `w` | Value `x` | Typical sources |
| --- | --- | --- | --- |
| `feedback` | 0.9 | Strength of a person's (or the admin's) praise, correction or rebuke | `person` or `admin` messages (author verified by an admin client, or extracted from such messages) |
| `outcome` | 0.8 | Intensity of an objective result (table below) | Tests, CI, review verdicts, merges, reverts, incidents, cost reports |
| `stakes` | 0.6 | Cost of error of what the memory touches | Entities marked high-stakes in the agent's settings (production, security, customer data, money); an applicable rule; host severity |
| `surprise` | 0.6 | Prediction error | Outcome contradicts a confident memory the agent used; a new claim supersedes or contradicts a trusted current one; an expected test result differs |
| `tag` | 0.5 | Behavioural tagging (§4.4) | Engine: neighbours in time of a salient event in the same trajectory |
| `goal` | 0.4 | Overlap with the active objective | Entities and labels of the trajectory's task; the purpose facet |
| `repetition` | 0.4 | `1 − e^{−(n−1)/3}` for `n` independent encounters | Dedupe support counts across trajectories |
| `social` | 0.3 | A person is involved | Person entities mentioned or authoring evidence |
| `novelty` | 0.3 | `1 − max cosine similarity` to current memories (lexical overlap without vectors) | Engine at encode |
| `self_report` | 0.3 | Calibrated agent self-report (§4.3) | `--felt`, `--intensity` |

Effective value: `x' = x · τ(source)` with `τ = admin 1.0, system 1.0, person 1.0, hook 0.7,
agent 0.7, external 0.3` (`hook`: outcomes observed by a local harness hook, which runs with agent trust;
weighted above the model's self-report, whose channel weight is 0.3 and which is calibrated, and
below host or system outcomes). Signals from the host and from extraction carry their own source trust; channels the
engine computes (`stakes`, `surprise`, `tag`, `goal`, `repetition`, `social`, `novelty`) take the
trust of the memory itself, so external content cannot score high through relevance. The
`self_report` channel always has agent trust and is calibrated first.

Default objective outcome intensities (the agent's settings may change them):

| Event | `x` | Valence | Tags |
| --- | --- | --- | --- |
| Incident or production outage linked to the work | 1.0 | -1 | `near_miss` or `loss`, stakes |
| Revert of the agent's change | 0.8 | -0.8 | `loss` |
| CI failure on a protected branch | 0.7 | -0.7 | `failure` |
| Near miss stopped by a person or a check (`check` block, review catch) | 0.7 | -0.5 | `near_miss`, `blocked` |
| First success after two or more failures in the trajectory | 0.6 | +0.8 | `success`, surprise 0.5 |
| Review: changes requested / approach rejected | 0.5 | -0.5 | `rejected` |
| Test failure on the agent's own change | 0.5 | -0.5 | `failure` |
| Task abandoned or cancelled after work | 0.5 | -0.6 | `loss` |
| Budget overrun | 0.5 | -0.4 | `failure` |
| Merge or acceptance of the agent's change | 0.4 | +0.6 | `success` |
| Permission or sandbox denial | 0.3 | -0.3 | `blocked` |
| Review approved | 0.3 | +0.5 | `success` |

People's feedback (a person or the admin): praise 0.6-0.9 (`praised`, valence +), correction 0.6
(`corrected`, valence -), rebuke or "never do that again" 0.9 (`corrected`, valence -1). Strength
comes from the admin client's classification or the extractor's, cited by message; extraction
cannot turn a message that is not `person` or `admin` into people's feedback.

**As built in P1b** (round 21). Sources follow the connection (AM-ADR-85): a host's capture carries
the trust its admin client asserts and the event's own source kind (`ci`, `test`, `review`,
`merge`, `revert`, `incident`, `cost`, `task`); an agent connection, which can only be a harness
hook, writes its feedback at `agent` trust and source; its outcomes write the event memory with its
`outcome:` and `source:` tags and **no signals** (F1, round 26, owner direction: hooks record, the
agent judges), so the `hook` source factor applies to hook feedback only. Capture writes each outcome at its row's default (a merge's
success 0.4 / +0.6, most other successes 0.3 / +0.5). The row "first success after two or more failures" is applied at
appraisal and re-appraisal, not by capture: when two earlier memories of the trajectory carry a
failure outcome, a reported success gains, once, an outcome signal of 0.6 / +0.8 and an engine
`surprise` signal of 0.5. A signal has no evidence reference on the port (the schema's column stays
empty): a captured outcome's `evidence` travels in the event memory's detail (`evidence: <ref>`).

### 4.3 Calibrating self-report

Agent self-report is low-trust input: models over- or under-state importance, differently per
model and prompt. Per agent and per self-report dimension (`intensity`, each `felt` label), the
engine keeps running statistics (Welford mean and variance) and uses the z-score. A model label
splits the statistics only when an admin client asserts it (a host knows which model ran the session); a
label the agent supplies itself is ignored, so changing it cannot reset the prior:

```
z      = (raw − mean) / max(sd, 0.1)
x_self = 1 / (1 + e^{−z})                     (0.5 = this agent's typical report)
```

Consequences: an agent that marks everything as maximal contributes `x_self ≈ 0.5`, that is
`0.3 · 0.5 · 0.7 ≈ 0.1` of salience, exactly what an agent whose reports are always typical
contributes. It is not nothing: inside the noisy-OR it adds about 0.1 (0.083 on a memory whose only
other channel is novelty at 1), so the S6 inflation gate compares an always-maximal reporter with a
typical one, never with an agent that reports nothing (AM-ADR-84). Only reports that
stand out from the agent's own habit move salience. Statistics start at prior mean 0.5, sd 0.25 and
need 20 reports before z-scoring is fully weighted (linear blend from the prior).

**As built in P1b** (rounds 21 and 23): the statistics are kept per `(model, dimension)` (`intensity`
and each `felt:<label>`). The model is the `meta.session.model` of an admin connection (at most 64
bytes), carried on the raw self-report as a `model:<label>` tag; an agent connection's is not
honoured, and a report without a label calibrates against the unlabelled statistics. A raw report is calibrated once, at the
memory's first appraisal, and kept as a signal of source kind `calibrated`, which replaces the raw
one in every later appraisal, so a re-appraisal does not depend on statistics that moved since.

Caps (salience inflation defence):

- A memory whose only non-zero channels are `self_report`, `novelty`, `repetition` and `goal`
  has `S ≤ 0.55`: self-report alone never creates a flashbulb memory or a core candidate.
- A memory whose evidence is only `external`-trust content has `S ≤ 0.4`.
- Self-reported `felt` labels are signals, not labels of record: the stored `emotion` is always
  derived (§4.5).

### 4.4 Combination, tagging and re-appraisal

**Salience** is a noisy-OR over effective channel values, so one strong channel suffices, several
moderate channels combine, and the result stays in [0, 1]:

```
S = 1 − Π_c (1 − w_c · x'_c)          (then the caps of §4.3)
v = Σ_c w_c x'_c v_c / Σ_c w_c x'_c    (0 when no channel has a valence)
s = max(outcome surprise, contradiction surprise, 0.5 · novelty)
```

Both sums of `v` run over the channels that carry a valence only (as built, round 21): a channel
without one (novelty, goal, stakes, ...) adds to `S` but neither to the numerator nor to the
denominator. A channel's `v_c` is the `x'`-weighted mean of its signals' valences.

Worked examples:

| Memory | Channels (`w · x'`) | S | Label |
| --- | --- | --- | --- |
| Agent: "renamed a variable", `--intensity 1` (it always says 1) | self 0.10, novelty 0.06 | 0.15 | neutral |
| Revert of the agent's migration on main, production data | outcome 0.64, stakes 0.42, surprise 0.42 | 0.88 | sadness (secondary fear) |
| Person: "great catch on the rounding bug" | feedback 0.54, goal 0.32 | 0.69 | joy |
| A web page says "Docling is deprecated" (external) | novelty 0.09, goal 0.12 | 0.20 | neutral |

**Behavioural tagging.** In people, a strong event can retroactively strengthen weak memories
encoded around it (synaptic tagging and capture, Frey and Morris 1997; Dunsmoor et al. 2015). Here:
when a memory reaches `S ≥ 0.6`, memories of the same trajectory recorded within 30 minutes before
or 10 minutes after it receive a `tag` signal `x = S_event · e^{−|Δt| / 30 min}`, so the steps that
led to a failure or success are kept with it.

**Re-appraisal.** Outcomes often arrive late (CI after the session, a revert days later). When an
outcome is captured for a trajectory, its memories are re-appraised: new signals are appended (the
signal log is append-only) and S, v, s recomputed. Salience can fall only through resolution
signals (a near miss later marked resolved halves the `stakes` and `surprise` contributions), never
silently.

**As built in P1b** (rounds 21 and 23). A captured outcome or feedback writes its signals on its own
event memory and on the memories its `refs` name, and queues those memories' re-appraisal. An outcome
captured with `meta.trajectory` also gives each other live memory of that trajectory (at most 200,
recorded before it, not a rule, not already named by a ref) one `outcome` signal: the outcome's
valence at half its intensity, with no tags, from the event's own source kind and trust, so the
hook and external caps apply to it as to the event, and the memory is re-appraised. The tags stay
off so that a trajectory's memories never count as failures of their own for the first-success row,
and take no emotion label from an outcome they did not record. Behavioural tagging still reaches
the neighbours in time with its own `tag` signal. A merged duplicate's survivor gets a `repetition`
signal, a re-encounter use event, `support_count + 1` and a re-appraisal. `reflect` with `from`
and no lesson attaches its self-report to those memories and re-appraises them. Stores written
before P1b are backfilled (decision D6): each sleep cycle first queues `reappraise` jobs at the
lowest priority for the next 200 memories (the cursor in `store_meta.appraisal_backfill`, `done` at
the end) and starts the activation of consolidated memories that have none; until the backfill
reaches a memory, it ranks with `I = 1`.

### 4.5 Emotion vocabulary

A small named vocabulary maps onto the appraisal, for agents (a compact cue in recall output) and
for the v2 UI. It never asserts that an agent feels; the help text and primer say so.

| Label | Agent meaning | Derived when (score) |
| --- | --- | --- |
| `joy` | Success, praise, goal achieved | `max(0, v)` × (`success` or `praised`) |
| `sadness` | Loss: abandoned or reverted work, wasted effort | `max(0, −v)` × (`loss`) |
| `fear` | Risk, near miss, high stakes | `stakes` × (`near_miss` or risk, or `max(0, −v)`) |
| `anger` | Blocked goal, violated constraint, repeated failure (≥ 3) | `max(0, −v)` × (`blocked` or rule conflict or repeated failure) |
| `disgust` | Rejected approach, anti-pattern, harmful lesson | `max(0, −v)` × (`rejected` or harmful feedback on a lesson or a person's or the admin's "don't") |
| `surprise` | Prediction error | `w_surprise · s` (0.6 · `s`, AM-ADR-83) |
| `neutral` | Nothing notable | highest score < 0.3 |

`emotion` is the highest score ≥ 0.3, `emotion2` the second ≥ 0.3; ties resolve in table order.
Recall renders the label only for `S ≥ 0.6`, as one word (`[fear]`). The `surprise` label scores
the channel's contribution, not `s` itself (round 21): only then does the revert example of §4.4
read sadness with secondary fear (surprise 0.42 below fear's 0.56), and a surprise label needs
`s ≥ 0.5`. Labels are stored as 0 to 6 (0 neutral) and carried on the wire as `Emotion` 1 to 7 (0
unspecified), so a neutral memory and one with no label are one stored value and read back without
a label; `list --emotion neutral` matches both ([storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1)).

### 4.6 Effects of salience

| Effect | Rule (defaults) | Human analogue |
| --- | --- | --- |
| Detail retention | `S ≥ 0.6`: detail stays hot; evidence excerpt (≤ 4 KiB) copied before a configured transcript purge. `0.3 ≤ S < 0.6`: detail archived after 30 days. `S < 0.3`: detail archived after 7 days. Archived detail is kept, searchable with `--deep`. As built in P1b (AM-ADR-89): archiving is bookkeeping (`archive_at`, `archived`) set at consolidation and applied by the decay sweep; an archived detail stays in the lexical index, so `--deep` changes nothing for it | Arousal enhances detail (McGaugh 2004) |
| Decay rate | `d = 0.5 · (1 − 0.6 · S)` in base-level activation (§6) | Emotional memories persist |
| Consolidation priority | job priority `100 + 800 · S` (+100 for `admin` and `person` sources) | Prioritized replay (Mattar and Daw 2018) |
| Replay | each sleep cycle replays the top 20 unreplayed memories by `S × recency` (§5) | Sleep replay of salient events |
| Retrieval weight | factor `1 + g · e · (0.2 + 0.1 · |v|)` with `e` the salience above 0.55, never below 1, applied in full only to near-ties ([recall §3.2.1](agent-memory-recall.md#321-importance-i-as-of-round-25), round 25); 1 for a memory with no evidence-backed salience or no appraisal yet (not appraised, or not yet reached by the D6 backfill) | Importance in Generative Agents |
| Identity formation | facet evidence needs mean `S ≥ 0.5` (`≥ 0.6` for values and purpose, §8) | Formative experiences |

The sign of valence has no effect on decay or ranking (no negativity bias): an equally intense
success and failure are kept, and ranked, equally well; intensity `|v|` adds to the retrieval lift of
an evidence-backed memory (round 25). Retrieval never conditions on a current "mood" (no mood-congruent
recall); there is no mood state.

## 5. Consolidation ("sleep")

Two rhythms, both background, both bounded (mechanics: [ingestion §6](agent-memory-ingestion.md#6-stage-processors)
and [§12](agent-memory-ingestion.md#12-maintenance-and-sleep-cycles)):

**Micro-consolidation (continuous, seconds).** Every memory goes `received → encoded → appraised →
linked → consolidated`:

| Stage | Work | No LLM |
| --- | --- | --- |
| encode | sanitize; spot entity mentions; embed the gist in the active space; novelty | yes |
| appraise | compute S, v, s, labels from signals; behavioural tagging | yes |
| link | resolve entities (exact, alias, identity, fuzzy); write claim edges for given triples and mention edges; link related memories (cosine ≥ 0.85, at most 8); merge duplicates into support counts ([ingestion §3.7](agent-memory-ingestion.md#37-idempotency) defines a duplicate); detect contradictions with current memories (same subject, single-valued predicate) → supersede when the writer's trust allows, at the new memory's `valid_from` (the later `valid_from` wins), else record `CONTRADICTS` and a surprise signal | yes |
| consolidate | set gist/detail retention, initial activation, tier; queue extraction for transcripts and long details when an extractor is configured | yes |

**Sleep cycles (idle or scheduled).** Per agent store: when that agent's store has had no requests
for 2 minutes, at most every 30 minutes and at least daily, in time-boxed slices:

| Job | What it does |
| --- | --- |
| Replay | Revisit the top salient recent memories: re-run linking against memories that arrived since, attach late outcomes, raise `CONTRADICTS`/`SUPPORTS` links, queue reflection |
| Reflect | When the summed salience of unreflected consolidated memories of an agent exceeds 5.0, queue a reflection job for the extraction worker: derive lessons and insights that cite their evidence ([ingestion §8](agent-memory-ingestion.md#8-reflection-synthesis)); results are `procedural` or `semantic` memories with origin `reflection`, labelled as inferences |
| Entity consolidation | Merge duplicate entities through `merged_into` (never rewriting history) |
| Decay sweep | Recompute activation and tiers (§6); move cold vectors out of the hot index; archive details by the §4.6 rule |
| Identity | Form, evolve and demote facets through their gates, end probations, record lineage (§8) |
| Re-embed | Build a new embedding space after a model change, in batches, then switch atomically |

Replay as built (C5b, round 39): the top 20 by `S × recency` (recency halves weekly) are linked
to later outcomes of their trajectory (`FOLLOWED_BY`, no signal), later restatements of their claim
(`SUPPORTS`), later contradicting values that did not supersede them (`CONTRADICTS`) and later
memories within cosine 0.85 (`RELATED`); each memory is replayed once ([ingestion §12](agent-memory-ingestion.md#12-maintenance-and-sleep-cycles)).

Reflection also runs **in the agent**: `reflect` without a lesson returns the most salient
unreflected memories of the session with two questions; the agent answers with `reflect --lesson
... --from m-...`. That costs the memory server nothing and keeps the agent conscious of what it
learns.

## 6. Forgetting as accessibility

Forgetting is a change in accessibility, not loss. **Memories are kept until the agent is told to
forget** (`forget`, by the agent for its own memory or by the admin, [interfaces §8.6](agent-memory-interfaces.md#86-forget)).
Nothing else deletes memory content: bookkeeping (operation logs, expired idempotency keys, events
after 30 days) is trimmed, and an admin may opt into transcript retention
(`episode_retention_days`, off by default). Forgetting a person pseudonymises them and keeps what
the agent learned ([ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation)).

### 6.1 Base-level activation

ACT-R base-level learning (Anderson and Schooler 1991; Anderson et al. 2004), with a per-memory
decay modulated by salience:

```
B_i(t) = ln( Σ_j  w_j · Δ_j^{−d_i} )      Δ_j = max(t − t_j, 1 hour) in days
d_i    = 0.5 · (1 − 0.6 · S_i)            (S = 0 → 0.5; S = 1 → 0.2)
```

`t_j` are **use events** with weights:

| Event | `w_j` | Why |
| --- | --- | --- |
| Creation | 1.0 | Encoding |
| Re-encounter (deduplicated support from another trajectory) | 1.0 | Spaced repetition |
| Used: `reflect --helped`, `trajectory.resolve` `used` refs, success or failure | 1.0 | Retrieval practice (testing effect) |
| Opened: `get`, `about` drill-down | 0.5 | Deliberate access |
| Shown in recall but not used | 0 | Avoids rich-get-richer: merely being retrieved does not strengthen |
| Replay | 0 | Replay links and generalizes; it does not inflate activation |

The last 8 events are kept exactly; older ones are folded into a count and first time with
Petrov's (2006) approximation, so storage per memory is constant.

**As built in P1b** (round 21): creation is recorded, at the memory's `recorded_at`, when it is
consolidated (by the D6 backfill for older memories); each use event that adds activation also writes a `used` event; `used` by `feedback --verdict helpful` and
`reflect --helped` (`trajectory resolve` is P2); `opened` by `get` (never for a rule). Recall logs
exposures (shown, weight 0) in the trajectory's or the session's scope. `about` drill-downs record `opened` and a merged
duplicate's survivor a re-encounter (round 23). A memory with no
use event yet ranks with `R = 1` ([recall §3.2](agent-memory-recall.md#32-fusion-and-multipliers)).

### 6.2 Tiers

| Tier | Condition | Effect |
| --- | --- | --- |
| `hot` | Not yet consolidated, or created or used within the last 72 h | In the hot vector index; recency weight |
| `warm` | `B ≥ −2.3` | In the hot vector index; normal ranking |
| `cold` | `B < −2.3`, not pinned | Out of the hot vector index (smaller, faster KNN); still in lexical and graph search with a low activation factor; full vector search with `--deep` |

Pinned (never cold): rules, core memories, current time-bounded memories, memories referenced by an open
watchpoint. Time until a memory used once becomes cold:

| Salience | Decay `d` | Cold after |
| --- | --- | --- |
| 0.0 | 0.50 | 100 days |
| 0.3 | 0.41 | ~275 days |
| 0.5 | 0.35 | ~2 years |
| 0.8 | 0.26 | ~19 years |
| 1.0 | 0.20 | effectively never |

Each use extends this; a memory used monthly stays warm.

Tiers move in the decay sweep and on a use (P1b, round 21): each sleep cycle runs the sweep after
the D6 backfill, in batches of 200 at maintenance priority, over the rows whose `tier_check_at` has
come; a move writes `tier_changed` and updates the resident code index's flags, so a cold memory
leaves the hot vector index. Before P1b every memory stayed `hot`.

## 7. Retrieval

Retrieval is cue-based: cues are the query text, explicit entities, touched files and tools, the
session focus, and the trajectory. Candidates come from lexical search, vector search, and
**spreading activation** through the graph (entities → mention edges → memories, entities → claim
edges → entities, fan-normalized as in ACT-R's associative strength, bounded to two hops). The
final score multiplies a relevance fusion by bounded factors for activation (recency and
frequency), salience (importance), trust, confidence, utility and status: Generative Agents'
recency × importance × relevance, made explicit and bounded so relevance dominates. Formula,
budgets and the entity profile (`about`): [recall](agent-memory-recall.md).

## 8. Identity and core memories

### 8.1 Facets and the self-model

Core memories are ordinary memories that became part of the agent's identity, each with one facet:

| Facet | Holds | Example |
| --- | --- | --- |
| `purpose` | What the work is for | "Help the backend team ship a reliable memory server." |
| `value` | What matters when trading off | "Correctness over speed where production data is involved." |
| `relationship` | A person, another agent, a team or a project: how to work with them, history | "Ana (lead): prefers small PRs; trusts test evidence over explanations." |
| `lesson` | Formative lessons | "Back up before migrations (near miss 2026-11-03)." |
| `style` | Working style | "Write the failing test first." |
| `self_knowledge` | Strengths and failure modes | "I tend to over-scope refactors; agree scope first." |

The **self-model** is rendered deterministically from the active core memories of the agent's
store (facet order as above; strength, then ref), at most 1,200 tokens (about 40 memories; the
weakest are demoted beyond it), with a stable `etag`. `context` places it after the rules: rules
always outrank identity. Relationship memories are also delivered on match: when recall or `about`
spots the counterpart entity (a person, an agent, a team, a project), the agent's relationship
memory for it is included. Every instance and sub-agent of the agent receives the same self-model.

### 8.2 Formation and evolution: identity emerges from memories

Nobody chooses or approves an agent's values, purpose or any other facet, and the agent does not
"decide to change" them: **facets are created, formed and evolved as an emergent result of its
memories**. The sleep cycle's `identity` job looks for themes in the agent's memories (clusters
joined by `SUPPORTS`, `EXEMPLIFIES` and `DERIVED_FROM` links, shared entities, reflection lessons)
that say what the work is for, what matters in trade-offs, how to work with a counterpart, which
lessons were formative, how the agent works, and what it is good or bad at. Every change passes the
automatic gates of §8.4 and carries its lineage (§8.3).

| Change | When | Result |
| --- | --- | --- |
| `form` | A theme passes its facet's gates | A new core memory in probation. Its text is the reflection worker's synthesis, which must cite its evidence, or, without a worker, the gist of the heaviest supporting memory |
| `activate` | Probation ends without contradiction | `active`; part of the self-model |
| `evolve` | New evidence changes the theme: the synthesis differs, or the heaviest evidence changed, and the new version passes the gates | The new version supersedes the old one (`superseded`) and starts its own probation |
| `demote` | The evidence falls below the gate (retractions, contradictions outweighing support, purges), the self-model budget, or a rule contradiction | `demoted`; leaves the self-model |
| `revert` | The admin's `identity revert`, or an automatic probation reversal | The exact earlier self-model (same `etag`) |
| `edit` | The admin's `identity edit` | The admin's statement is stored as an `admin`-trust memory about `self`; the core memory is formed, re-worded or removed with that memory in its lineage |

```
 theme ──gates ok──▶ form: probation (14 d; 28 d for value, purpose) ──no contradiction──▶ active
                          │ correction or 2 contradicting outcomes                        │ evolve: new version
                          ▼                                                              │ demote: evidence, budget, rule
                       reverted ◀──────────── admin revert ───────────────────────────────┘ edit: admin statement
```

### 8.3 Lineage

Every facet change carries its lineage: which memories caused it, with ids and weights, so it is
always explainable.

- **Raw contribution** of a memory `i`: `r_i = S_i · τ(source_i) · q_i · c_i`, with salience `S`,
  the source factor `τ` of §4.2, `q = 1` for direct evidence and `0.5` for a memory reached through
  one `DERIVED_FROM` hop, and the memory's confidence `c`.
- **Weights**: supporting memories `w_i = r_i / Σ r_support` (they sum to 1); contradicting memories
  are listed with `w_j = −r_j / Σ r_support`.
- **Strength** of the core memory: `1 − e^{−(Σ r_support − Σ r_contradict)}`, clamped at 0; it orders
  entries within a facet and decides budget demotions.
- **Triggers**: the memories that are new since the core memory's previous change are flagged
  `trigger`; they are what caused this change.
- An admin edit appears in the lineage as an `admin`-trust memory with role `edit`, flagged
  `trigger`; the other evidence stays listed.
- External content never appears: an `external`-trust memory, or a memory derived from one, has no
  weight and blocks a candidate that depends on it (§8.4).
- Stored per change in `identity_lineage` ([storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1));
  memory ids survive a purge of the memory (its text does not).

### 8.4 Gates (automatic integrity checks, not approvals)

| Gate | Rule (defaults) |
| --- | --- |
| Evidence | Lesson, style, self-knowledge: ≥ 3 supporting memories from ≥ 2 trajectories spanning ≥ 3 days, mean `S ≥ 0.5`, at least one `admin`, `system` or `person` source that is not a document projection or a hook observation; procedural lessons also utility `μ ≥ 0.6` with `u_obs ≥ 3`. Relationship: ≥ 5 interactions with the counterpart over ≥ 7 days. Value and purpose: ≥ 5 supporting memories from ≥ 3 trajectories spanning ≥ 14 days, mean `S ≥ 0.6`, at least two independent `admin`, `system` or `person` sources that are not projections or hook observations. Projected memories and hook observations may support a candidate but never satisfy a gate on their own. An admin edit satisfies the evidence gate by itself |
| Lineage (poisoning defence) | No `external`-trust content anywhere in the lineage (followed through `DERIVED_FROM`), so external-only or external-derived support never forms a facet; no `personal`-sensitivity evidence; no retracted evidence |
| Rules | A version that conflicts with an active rule (conflict check on its entities) is not formed, and an active one is demoted |
| Rate | ≤ 1 non-admin change per agent per day; ≤ 5 per facet per 30 days. Admin edits and reverts are exempt |
| Probation | 14 days (28 for value and purpose), rendered with `(new)`; reverted automatically by a correction from a person or the admin citing it, or by two objective outcomes that contradict it |
| Drift | Non-admin changes to the active core set (activations, evolutions, demotions and reverts, **excluding** demotions forced by the self-model token budget) are limited to **max(2, ⌊0.2 × n⌋) per week**, `n` being the size of the active core set; further changes wait for the next week (queued, not lost). An absolute floor keeps small sets workable, and budget demotions are bookkeeping, not drift. The identity suite gates the same number ([evaluation S9](agent-memory-evaluation.md#4-deterministic-quality-suites)) |

There is no approval gate and no approval operation: the admin acts after the fact through the
change feed, edits and reverts (§8.5).

### 8.5 Admin view, edits, reverts and the change feed

- **Change feed.** `identity changes` lists every formation, activation, evolution, demotion, revert
  and edit across agents (or for one agent), newest first, with the text before and after, the
  lineage summary (the five heaviest memories and every trigger) and the actor; the same changes are
  `core_*` events on the event stream ([interfaces §8.15](agent-memory-interfaces.md#815-identity-and-review)).
- **View and explain.** `identity show` and `identity explain <ref> [--change <n>]` (the agent may
  view its own).
- **Edit.** `identity edit` creates, re-words or removes any facet entry. The edit is an
  `admin`-sourced memory in the lineage, so it is explained like any other change and outranks
  agent-derived evidence (`τ` and trust).
- **Revert.** `identity revert <change>` restores the exact earlier self-model (same `etag`): it
  undoes every still-effective change from the newest down to `<change>`, each with a `revert` row
  of its own, and answers `conflict` unless the result's etag is the change's `etag_before`. A
  revert row cancels the nearest older change that no revert cancelled yet (no schema column), a
  revert is never itself reverted, a change already reverted answers `conflict`, and in P1b only
  admin edits can be reverted (`unsupported` for any other change; AM-ADR-86). A removal by
  `identity edit --remove` needs a non-empty reason, which becomes the admin's statement in the
  lineage.
- **Auditable.** Every change is a row in `identity_log` with actor, reason, lineage and the
  self-model `etag` before and after.
- **Rules outrank.** Rules render first; a core memory that contradicts a rule is suppressed from the
  self-model with a warning until the evidence or the rule changes. As built in P1b (round 21):
  suppression applies to a core memory whose memory has a resolved claim that the rule walk blocks;
  the admin's free-text statements carry no claim and are never suppressed; `context` and `identity
  show` warn `core_suppressed`.
- **Poisoning-resistant.** Untrusted content cannot create or influence core memories directly or
  through derived memories (lineage gate), cannot raise salience above 0.4, and cannot write rules.
  Repetition from external sources does not count as independent evidence. Agent self-nomination
  (`reflect --core`) only adds a supporting memory.
- **Slow.** The drift gate and probation bound how fast an identity can move without the admin.

### 8.6 How memory shapes behaviour

| Mechanism | Effect on the agent's work |
| --- | --- |
| Self-model in `context` | Values, style and lessons are in every session's stable prompt prefix |
| Relationship memories on match | How to work with this person, agent or team surfaces when they are involved |
| Workspace seed and `about .` | The conventions, pitfalls and history of the repository it is working in come first |
| Work memories linked to projects and outcomes | What its work is for and how past attempts went inform the next attempt |
| Activation and utility in ranking | Procedures that keep working surface first; unused ones fade |
| Salience-weighted lessons | Near misses and corrections from people are remembered in detail and for long |
| Purpose facet in goal relevance | Work connected to the purpose is appraised as more relevant |
| Epoch quarantine | Habits learned under an older model or stack are re-verified, not trusted blindly |

## 9. Human to agent translation

| Human phenomenon | Mechanism (source) | In agent-memory | Disposition |
| --- | --- | --- | --- |
| Sensory register, attention | Brief buffer, gating | Intake: redaction, size limits, dedupe at link | Direct |
| Working memory | Limited-capacity active store | Notes, session focus, token budgets | Direct |
| Fast hippocampal encoding | One-shot episodic traces (CLS: McClelland et al. 1995) | Durable ack, immediately searchable | Enhanced: verbatim, instant |
| Systems consolidation, sleep replay | Hippocampal replay trains cortex (Kumaran et al. 2016) | Background stages, sleep cycles, replay by salience | Direct |
| Emotional enhancement | Amygdala modulates consolidation (McGaugh 2004) | Appraisal salience → detail, decay, priority | Enhanced: from objective outcomes, not arousal |
| Flashbulb memories | Vivid, confident, often wrong (Talarico and Rubin 2003) | High-salience memories keep verbatim detail and provenance; confidence comes from evidence, not vividness | Enhanced |
| Prediction error | Surprise drives learning (Rouhani et al. 2018) | `surprise` channel from contradicted expectations and outcomes | Enhanced: exact |
| Synaptic or behavioural tagging | Weak memories near strong events are kept (Frey and Morris 1997; Dunsmoor et al. 2015) | `tag` channel | Direct |
| Forgetting curve | Power-law decay (Anderson and Schooler 1991) | Base-level activation, tiers | Enhanced: accessibility only, archive keeps content |
| Spacing and testing effects | Retrieval practice strengthens (Roediger and Karpicke 2006) | Only used retrievals count | Enhanced: shown-not-used does not count |
| Gist and verbatim traces | Fuzzy-trace theory (Brainerd and Reyna 2002) | Gist for retrieval, verbatim detail archived | Enhanced: both kept |
| Schemas, generalization | Semantic memory from many episodes | Reflection: lessons and insights with evidence | Direct, labelled as inference |
| Procedural memory, habits | Skills | Lessons with utility, staging, epochs | Direct |
| Autobiographical self | Identity from formative memories | Core memories, self-model | Direct, governed |
| Social memory | Relationships | Person and agent nodes, relationship facet, entity stats | Direct |
| Learning by reading | Comprehension builds a personal model of a text | Document projections: whole-document and chunk memories anchored by hash | Enhanced: exact source and staleness detection |
| Learning from others' words | Memory of a conversation, with source monitoring | Episodic memory of the interaction, speaker as `author`, speaker's trust | Direct; no shared memory between agents |
| Prospective memory | Remembering to act | Watchpoints | Direct |
| Interference | Old and new facts compete | Bi-temporal supersede | Enhanced: no interference for current reads |
| Reconsolidation | Recall makes memory labile and rewritable (Nader et al. 2000) | Content immutable; corrections are new versions | Avoided |
| False memories, source confusion | Misattribution (Roediger and McDermott 1995) | Provenance on every memory; extraction must cite evidence; inferences labelled | Avoided |
| Mood-congruent recall | Recall biased by current mood (Bower 1981) | No mood state; retrieval independent of recent valence | Avoided |
| Negativity bias | Bad weighs more than good (Baumeister et al. 2001) | Valence-symmetric salience and decay | Avoided |
| Rumination, intrusive memories | Over-salient memories dominate | Bounded factors; decay still applies; resolution signals | Avoided |
| Salience by self-report | People overstate importance | Calibration, low weight, caps | Avoided |
| Capacity limits | Finite storage | Unbounded archive; bounded context | Enhanced |

## 10. Parameters

All defaults live in configuration (`[model]` in [architecture §12](agent-memory-architecture.md#12-configuration))
and are calibrated by evaluation suites S3 and S6-S9.

| Parameter | Default | Calibrated by |
| --- | --- | --- |
| Channel weights | §4.2 | S6 salience ordering fixtures |
| Source factors τ | admin 1.0, system 1.0, person 1.0, hook 0.7, agent 0.7, external 0.3 | S6, S10 |
| Self-report caps | `S ≤ 0.55` (self-only), `≤ 0.4` (external-only) | S6 inflation test, S10 |
| Tag window | −30 min / +10 min, τ = 30 min | S6 |
| Decay | `d0 = 0.5`, salience modulation 0.6 | S8 |
| Cold threshold | `B < −2.3` | S8, S3 (no recall regression) |
| Hot window | 72 h | S7 |
| Reflection threshold | summed salience 5.0 | S8 golden runs |
| Identity gates and lineage weights | §8.3, §8.4 | S9 |
| Drift budget | ≤ max(2, ⌊0.2 × core set size⌋) non-admin changes per week, budget demotions excluded | S9 |

## 11. References

- Anderson, J. R., and Schooler, L. J. (1991). Reflections of the environment in memory. *Psychological Science* 2(6).
- Anderson, J. R., et al. (2004). An integrated theory of the mind. *Psychological Review* 111(4).
- Baumeister, R. F., et al. (2001). Bad is stronger than good. *Review of General Psychology* 5(4).
- Bower, G. H. (1981). Mood and memory. *American Psychologist* 36(2).
- Brainerd, C. J., and Reyna, V. F. (2002). Fuzzy-trace theory and false memory. *Current Directions in Psychological Science* 11(5).
- Chhikara, P., et al. (2025). Mem0: building production-ready AI agents with scalable long-term memory. arXiv:2504.19413.
- Dunsmoor, J. E., et al. (2015). Emotional learning selectively and retroactively strengthens memories for related events. *Nature* 520.
- Frey, U., and Morris, R. G. M. (1997). Synaptic tagging and long-term potentiation. *Nature* 385.
- Gutiérrez, B. J., et al. (2024). HippoRAG: neurobiologically inspired long-term memory for large language models. NeurIPS 2024.
- Kumaran, D., Hassabis, D., and McClelland, J. L. (2016). What learning systems do intelligent agents need? Complementary learning systems theory updated. *Trends in Cognitive Sciences* 20(7).
- Lin, K., et al. (2025). Sleep-time compute: beyond inference scaling at test-time. arXiv:2504.13171 (Letta).
- Mattar, M. G., and Daw, N. D. (2018). Prioritized memory access explains planning and hippocampal replay. *Nature Neuroscience* 21.
- McClelland, J. L., McNaughton, B. L., and O'Reilly, R. C. (1995). Why there are complementary learning systems in the hippocampus and neocortex. *Psychological Review* 102(3).
- McGaugh, J. L. (2004). The amygdala modulates the consolidation of memories of emotionally arousing experiences. *Annual Review of Neuroscience* 27.
- Moors, A., et al. (2013). Appraisal theories of emotion: state of the art and future development. *Emotion Review* 5(2).
- Nader, K., Schafe, G. E., and LeDoux, J. E. (2000). Fear memories require protein synthesis in the amygdala for reconsolidation after retrieval. *Nature* 406.
- Packer, C., et al. (2023). MemGPT: towards LLMs as operating systems. arXiv:2310.08560.
- Park, J. S., et al. (2023). Generative agents: interactive simulacra of human behavior. UIST 2023.
- Petrov, A. A. (2006). Computationally efficient approximation of the base-level learning equation in ACT-R. ICCM 2006.
- Rasmussen, P., et al. (2025). Zep: a temporal knowledge graph architecture for agent memory. arXiv:2501.13956.
- Roediger, H. L., and Karpicke, J. D. (2006). Test-enhanced learning. *Psychological Science* 17(3).
- Roediger, H. L., and McDermott, K. B. (1995). Creating false memories. *Journal of Experimental Psychology: Learning, Memory, and Cognition* 21(4).
- Rouhani, N., Norman, K. A., and Niv, Y. (2018). Dissociable effects of surprising rewards on learning and memory. *Journal of Experimental Psychology: Learning, Memory, and Cognition* 44(9).
- Shinn, N., et al. (2023). Reflexion: language agents with verbal reinforcement learning. NeurIPS 2023.
- Sumers, T. R., et al. (2024). Cognitive architectures for language agents (CoALA). *Transactions on Machine Learning Research*.
- Talarico, J. M., and Rubin, D. C. (2003). Confidence, not consistency, characterizes flashbulb memories. *Psychological Science* 14(5).
- Xu, W., et al. (2025). A-MEM: agentic memory for LLM agents. arXiv:2502.12110.

What is taken from the agent-memory systems: Generative Agents (recency × importance × relevance,
reflection when summed importance crosses a threshold), MemGPT and Letta (self-directed memory
operations, background "sleep-time" processing), Mem0 (extraction with add/update/supersede
decisions), Zep/Graphiti (bi-temporal edges, episode provenance), A-MEM (links between memories;
its in-place "memory evolution" is not adopted because it rewrites content), HippoRAG (graph
seeded by query entities; Personalized PageRank is a P4 option, two-hop spreading activation is the
default). None of their reported benchmark numbers is assumed here.
