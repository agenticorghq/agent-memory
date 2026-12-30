# agent-memory: recall, entities, rules and ranking

Status: design (revision of 2026-12-08, rounds 2 to 21; round 18: deadline-driven recall, §3.5; round 19: the deadline and query cut as built, the improvement cycles' levers, §3.6; round 21: weak seeds, `R` and `I`, RELATIONSHIP and EVIDENCE, the self-model and read side effects as P1b built them, see [REVIEW.md](REVIEW.md#current-decisions)).
This spec owns every read path: entity resolution, the recall pipeline and ranking, `about`,
`relations`, conflict checks, rule and identity delivery, rendering, the utility model, epochs and
structured queries. Operation shapes are in [interfaces §8](agent-memory-interfaces.md#8-operations);
storage primitives and indexes in [storage §5 and §10](agent-memory-storage.md#10-hot-queries-and-indexes);
the cognitive model in [model §6-§7](agent-memory-model.md#7-retrieval).

## 1. Read paths

Every read is bound to one agent store and runs on a consistent snapshot of it. No read path calls
an LLM or the network; the only model call is the query embedding (when a space is active).

Reads never write synchronously. Their bookkeeping (exposures, use events of `get` and `about`
drill-downs, the `recalled` event, anchors found stale) is handed to the agent's writer lane as
**side effects**: fire-and-forget, coalesced per memory, at the lowest priority, outside the read's
latency, dropped and counted under back-pressure, and never recorded in `ops_log` or idempotency
([ingestion §3.8](agent-memory-ingestion.md#38-side-effects-of-reads)). A read returns as soon as its
snapshot answer is rendered. As built in P1b (round 21): `recall` leaves exposures and its
`recalled` event and `get` an `opened` use event; `about` and `list` leave none yet (`about`'s are a
follow-up).

| Op | Purpose | Storage calls (typical) |
| --- | --- | --- |
| `context` | Rules, self-model, notes, primer, reminders | Cached; rules, core memories, notes, watchpoints on a miss |
| `recall` | Relevant memories for a question or task step | Resolution, lexical, vector, spreading activation (≤ 2 hops), episodes, rules, watchpoints |
| `about` | Profile of one entity | ~10 indexed round trips or a cache hit ([storage §10.2](agent-memory-storage.md#102-about-query-plan)) |
| `relations` | Graph neighbourhood | Resolution + one or two hops |
| `check` | Rule conflicts for candidates | Resolution, rules, ≤ 3 hops |
| `list`, `get` | Structured listing, counts, timelines, by source; by ref | One query |

## 2. Entity resolution

### 2.1 Spotting entities in a query

Turns query text into seeds without an LLM:

1. Candidate keys: every word n-gram of length 1-4 of the query (split on whitespace and
   punctuation; identifiers kept whole and also split on `_`, `-`, `.`, `/` and camelCase), each
   normalized to a name key (NFKC, lower case, every run of whitespace, `-` and `_` folded to one
   `_`, trimmed at both ends, so "billing service", "BILLING-SERVICE" and "Billing_Service" share
   `billing_service`; `.` and `/` are kept); plus the explicit
   `about` and `touched.entities`. At most 256 keys.
2. Lookup in the store's entity dictionary cache (names and aliases → node rids;
   [storage §11](agent-memory-storage.md#11-server-side-caches)); on a cold cache, one indexed `IN`
   query (H1, H2). `merged_into` is followed to the surviving node. **As built in P1b** (round 21,
   AM-ADR-89): there is no dictionary cache; every spotting, in a query and at encode, is that one
   indexed `IN` query.
3. Longest match wins where n-grams overlap; at most 16 seeds. Explicit entities always win.
4. A key that matches several nodes (two "Alice"s) seeds all of them, splitting its weight.

### 2.2 Resolving a named entity (`about`, `relations`, `check`)

| Step | Match | Result |
| --- | --- | --- |
| 1 | `n-` ref | That node |
| 2 | External identity `<namespace>:<id>` (H3) | That node |
| 3 | Exact name or alias key (H1, H2) | One node → resolved; several → `ambiguous` with candidates |
| 4 | Fuzzy (P2): trigram candidates (H4), Jaccard of 3-character shingles ≥ 0.82, kinds compatible | One candidate ≥ 0.9 of a non-person, non-agent kind → resolved with `meta.warnings: ["fuzzy_match"]`; a person or agent is never resolved by a fuzzy match alone (always `ambiguous` with candidates); otherwise `ambiguous` with up to 10 candidates |
| 5 | Nothing | `not_found` (for `check`: listed as `unresolved`, never "clear") |

Candidates carry ref, name, kind and a one-line summary (top fact or relationship line) so an agent
can choose without another call. Special names: `self` (or `me`) is the agent's self node; `.` is
the session's workspace repository, which exists once the server knows the workspace; until
then `.` resolves to nothing (`not_found`). **Built in P1b** (B2, round 21; round 19 found it
missing in P1a): the workspace is the call's `meta.workspace` (the light CLI sends the repository
root, where `.git` is, or `--workspace`), and its node is the `repo` node whose name key is that of
the whole path or of its last component.

### 2.3 Weak seeds: workspace and session focus

- The session's workspace (git root or host-declared repository) is a `repo` node; it seeds
  spreading activation with weight 0.2, so memories about the current repository rank higher
  without hard scoping.
- Session focus: entities touched by the session's recent `recall`, `about` and `remember` calls,
  with decaying weights (≤ 0.3, at most 20 entities), so recall follows the thread of the work.
- Weak seeds (workspace, session focus) only rank memories:
  they never deliver rules (§8), so what a recall delivers does not depend on session history or on
  the embedding model.
- **As built in P1b** (B2, round 21; round 19 found them missing in P1a): the workspace node (§2.2)
  seeds at 0.2. The session focus is an in-memory cache per (agent, session), at most 4,096
  sessions (cleared when full; losing it costs ranking nudges only): each `recall` with a session
  enters its explicit, spotted and touched seeds at 0.3, and every older entry keeps 0.8 of its
  weight per later call, dropped below 0.03, at most 20; `about` and `remember` do not feed it yet. A
  node seeded more than once keeps its largest weight among explicit, spotted, touched, workspace
  and focus, never the sum. An explicit name that resolves to nothing seeds
  nothing; an ambiguous one seeds every match with its weight split, as spotting does.

## 3. Recall pipeline

```
query ─┬─ resolution & spotting ─────────── seeds (+ workspace, session focus) ──┐
       ├─ lexical (memory FTS)                         ─ ranked list L ──────────┤
       ├─ vector (all current memories)                 ─ ranked list V ──────────┤─▶ weighted RRF ─▶ multipliers ─▶ collapse ─▶ pack ─▶ render
       ├─ spreading activation from seeds               ─ ranked list G ──────────┘
       ├─ episodes (messages FTS, seed authors boosted) ─ evidence list E ── (own budget share)
       ├─ rules: matched by explicit, spotted and touched seeds + conflict walk ── never dropped
       ├─ relationship memories for spotted people, agents, teams ── after rules
       └─ watchpoints for seeds and touched ── reminders
```

### 3.1 Candidate generators

| Generator | Input | Filter | Size | Rank by |
| --- | --- | --- | --- | --- |
| Lexical (L) | Query terms: the query's `unicode61` tokens (so `half-even` is two terms and FTS syntax never survives), unique by stem. Drop absent terms first and return them as `unmatched_terms`. Select up to 24 matched terms by rarity, quoted and OR-ed. frequent terms (in more than max(2 % of the agent's memories, 500)) left out of the `MATCH` when a rarer term remains but scored in the core on its candidates, and frequent-only queries taking the newest 2,000 matches without FTS5's `bm25()`; stores below the floor run plain BM25 ([storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3)) | The store takes the top `4 × 50` by BM25, then `MemoryFilter` (current or `as_of`, statuses, own staged, tiers, personal) is applied; up to two retries at 16× and 64× when fewer than 50 survive (H16); details are searched while they are in the hot set, archived details only with `deep` ([model §3.2](agent-memory-model.md#32-gist-and-detail)); as built in P1b, archived details stay searchable and `deep` changes nothing for them (AM-ADR-89) | 50; **never fewer** (AM-ADR-82: the frequent-term shape is within 1 point of the unwindowed one at 50 candidates, -0.38 on NQ, and fails at 10, -1.60) | BM25 (`text` 1.0, `search_extra` 0.6) over all query terms: FTS5's for the rarer terms plus the frequent terms' contributions computed in the core with FTS5's formula and tokenizer. A memory found through its gist and its detail scores the better of the two BM25 values |
| Vector (V) | Query embedding in the active space of the query's first 32 tokens (computed while L, G and E run; a repeated query hits the per-store cache; cut at the deadline, §3.5) | Current entries of the core-resident index of centred binary codes (H32), k' = 32 × 50 = 1,600 by Hamming distance, also when V returns more than 50. Cold entries are searched, too (AM-ADR-173, below) | 50; a recall that asks for more (`k` > 50) gets min(`k`, 200), fused as a tail and a second vector share (§3.2; round 47, AM-ADR-131) | Exact cosine after the primary-key rerank |
| Spreading activation (G) | Seeds with weights: explicit 1.0, spotted 0.7 (split when ambiguous), touched 0.5, session focus ≤ 0.3, workspace 0.2. The hits of L and V seed nothing (AM-ADR-138) | Current; per node ≤ 32 most recent + ≤ 32 most salient mentions (H8, H9); one claim-edge hop to neighbouring entities, then their mentions | 50 | Activation (below); its share in the fusion is as strong as the seed that led to it (§3.2) |
| Episodes (E) | Same terms as L | Messages not purged; messages authored by an explicit, spotted or touched person or agent (never a weak seed) are boosted; capture records a message's author when it resolves to a node (round 22) | 10 | BM25, author boost ×1.5 |

**Spreading activation.** A seed node `n` with weight `W_n` passes activation to each memory `m`
that mentions it: `a(m) += W_n · r(role) / ln(e + fan(n))`, with role weights subject 1.0, author
0.8, object 0.8, mention 0.6, source 0.5, and `fan(n)` the node's current mention count (ACT-R's fan
effect: hub entities spread thinner). One claim-edge hop passes `0.5 · W_n` to each neighbouring
node (≤ 32 per node), which spreads in turn. Memories that mention several seeds accumulate. Bounded
to 2,000 visited mentions. Personalized PageRank over the same subgraph is a P4 option evaluated
against this in S3.

**Aside keys (round 31).** A long message usually opens with its topic, and what it says in passing
("by the way, an ENT specialist diagnosed my sinusitis") is lost in its one embedding. A gist of two
sentences or more is therefore embedded twice: as it is, and as the text after its first sentence
(the aside key), written to the aside space `<space>#aside` (same model and centre, its own codes).
V searches both spaces and scores a memory by the higher of its two cosines. Switch:
`EngineConfig.aside_keys` (on). On LongMemEval-S, without rerank, turn NDCG@10 rose from 0.736 to
0.753 and every evidence turn reached an 11.8k-token context in 89.5 % of questions instead of
87.6 %; it costs about 0.7 extra vectors per memory there (AM-ADR-107).

What the assistant said gets another aside key: the request it replied to, the sentence before it and the
text, at most 200 characters of each, read from the conversation that the memory was learned from. "I raised it to 512 MB" is
found by the problem that it solved (AM-ADR-161).

With `as_of`, V and L search the memories that held then, and recent use doesn't rank (AM-ADR-160).

**V searches the cold tier, too (AM-ADR-173).** A fact that was told once and not used is cold after some months, and an
agent that lives for years still has to know it. Before, only the words found it, so a question in other words missed it. How
cold a memory is still counts in the ranking (`R`, §3.2). Memories that have ended keep their codes. If they fill the
shortlist, so that fewer memories pass the filter than V returns, those without an end get a shortlist of their own.

Disabled generators (no vector capability, no active space, `known_at_revision` set, the store's code index still
loading) are skipped and listed in `meta.degraded`; so is a vector branch that misses the recall's
cut-off (`vector_late`, §3.5).

### 3.2 Fusion and multipliers

Weighted reciprocal rank fusion over L, V and G (ranks from 1, `k = 20`):

```
rrf(d)   = Σ_g  w_g / (k + rank_g(d))           defaults: w_L = 1.0, w_V = 0.75, w_G = 0.75, k = 20
final(d) = rrf(d) · T · C · U · S · B · X · R · I · D
```

**G counts as much as the entity behind it (AM-ADR-138).** `w_G` is multiplied by the weight (at most 1) of the
strongest seed that reached the memory: a memory about what the question names counts in full, one that only
the session's focus or the workspace leads to at 0.3 or 0.2 of it. Ranks alone would treat both alike.

**Deep calls (round 47, AM-ADR-131).** A call that asks for more than 50 memories gets a vector list
of min(`k`, 200) (§3.1), fused in two ways. Its first 50 ranks count at `w_V` exactly as above, and a
hit past rank 50 that L and G did not find joins with the same share, `w_V / (k + rank)`; then the
whole list is fused a second time at 0.67 of `w_V` (`RecallTuning.vector_extra`), so a memory the
embedding ranks well anywhere in the 200 gains on one that only a word or an entity found. A call of
50 memories or fewer fuses exactly as above. On LongMemEval-S (round 47) the tail alone fills a 12k
context with every evidence turn for 99.5 % of the questions (98.1 % from the 50-deep lists), and the
second share lifts a 6k context from 95.5 % to 96.4 % while all evidence in the top 10 stays at
87.4 %. Putting the 200-deep list straight into the fusion instead reordered that top and cost the
6k context a point (94.5 %).

| Factor | Values | Meaning |
| --- | --- | --- |
| `T` trust | admin 1.0, system 1.0, person 1.0, agent 0.9, external 0.6 | Source credibility |
| `C` confidence | `0.5 + 0.5 · confidence` | |
| `U` utility | preferences and lessons with `u_obs ≥ 1`: `clamp((μ + 0.8·σ·c) / (μ₀ + 0.8·σ₀·c), 0.10, 1.35)` with `c = sqrt(ln(1 + N))` and the prior `μ₀ = 2/3, σ₀ = 0.2357` (§11); otherwise 1.0. Continuous: an unrated memory scores 1.0 and a helpful rating raises it | What keeps working |
| `S` status | active 1.0, own staged 0.85, suspect 0.7, probation 0.5 | |
| `B` time-bounded | 1.15 for a current time-bounded memory (plans, freezes): read as current with a `valid_to` (a superseded memory is never current) | |
| `X` stale | 0.7 when the memory's source anchor is stale | Re-read before relying |
| `R` activation | `0.75 + g · 0.5 · σ(B_i(now) + 1.0)`, range 0.75-1.25, `g` the near-tie gate of `I` (AM-ADR-138) ([model §6](agent-memory-model.md#6-forgetting-as-accessibility)) | Recency and frequency of use |
| `I` importance | `1 + g · e · (0.2 + 0.1 · |v|)`, range 1.0-1.3: `e = max(0, S − 0.55) / 0.45` is the salience above what engine-computed channels reach alone (§3.2.1), `|v|` the emotional intensity, `g` the near-tie gate. Never below 1. On by default (round 25, AM-ADR-91; it was `0.9 + 0.3 · S` and off, AM-ADR-90) | Importance ([model §4](agent-memory-model.md#4-appraisal-and-salience)) |
| `D` feedback | the smallest `d = 1 − 0.5 · 2^(−age / 30 days)` of the memory's open feedback marks that apply to the question; 1.0 without one (F1, round 26) | Marked harmful or not relevant before |

Factors by phase: P1a uses `T`, `C`, `S` and `B`; P1b adds `R` and `I` (appraisal and activation);
P2 adds `U` (utility) and `X` (sources); until then the missing factors are 1.0.

`R` is gated since round 55. Before, a memory saved today could count up to 1.6 times one from last spring, more
than the whole distance between the first and the ninth place of a list, so in a small memory the newest ones
came first for every question.

**As built in P1b** (round 21). `R` and `I` rank flat (1.0) where there is no evidence: `I` for a
memory with no appraisal yet (not appraised, or a store written before P1b that the D6 backfill has
not reached), `R` for a memory with no recorded use event. `R` uses the decay of the memory's
current salience. The recalibration with both factors on (B10) kept the defaults below: on
LongMemEval-S the grid's best is again `w_L = 1.0, w_V = 0.75, w_G = 0.75, k = 20` (fit 0.751,
confirm 0.752), and the factors cost 0.5 points of turn NDCG@10 there, where `R` has no use events
to read ([evaluation §6.2](agent-memory-evaluation.md#62-longmemeval-s-through-the-engine-e2)).

#### 3.2.1 Importance (`I`), as of round 25

Round 24 switched `I` off (AM-ADR-90): its affine form `0.9 + 0.3 · S` cost S3 1.7 NDCG points. Two
causes, both fixed in round 25 (AM-ADR-91):

- **It lowered memories.** A memory with no evidence scored 0.9, so `I` reordered a corpus with no
  outcomes or feedback by its novelty-only salience (novelty is `1 −` the nearest cosine, so a
  memory that restates or updates an earlier topic, the answer to a knowledge-update question, was
  the one pushed down). Now `I` reads only salience above `0.55`, the cap appraisal puts on
  `novelty`, `repetition`, `goal` and `self_report` (model §4.3); `social` with `novelty` stays
  under it. Above it there is evidence: a person's feedback, an outcome, stakes, surprise or a tag.
  `I` is `1 + e · (0.2 + 0.1 · |v|)`: never below 1, and emotional intensity (a strong success or a
  strong failure alike: the sign of `v` never matters) adds to the lift. Residual: `social` with a
  `goal` signal (0.58) passes the floor by 0.03 without evidence, a lift of at most ×1.01.
- **RRF keeps ranks, not margins.** At `k = 20` the first and third places of one list differ by
  about 9 %, however far apart their BM25 scores are, so any multiplier above that can lift a
  memory past a clearly better match. `I` is therefore gated: `g = clamp((q − 0.6) / 0.3, 0, 1)` with
  `q` the memory's closeness to the best of its list, the larger of its BM25 score over the list's
  best and its cosine's place between the vector list's lowest and highest. A near-tie (`q ≥ 0.9`)
  gets the whole lift; a memory well behind (`q ≤ 0.6`), or found only by the graph or as a
  neighbour, gets none.

Measured (no vector model in that run; `s03_importance_p1b`, 24 components with one
evidence-backed event and two plain notes each, all at system trust): near-tie queries, where the
event is the answer, NDCG@10 0.641 without `I`, 1.000 with it; guard queries, where a detail only a
note has makes the note the answer, 1.000 without `I`, 0.587 with the round-24 form, **1.000 with
the gated form**; `s03_retrieval_p1a` (no evidence anywhere) 0.668 with and without, against 0.660
with the round-24 form. Memory and SQLite give the same numbers.

**Feedback marks** (F1, round 26, [plan](plans/f1-feedback.md)). A harmful or irrelevant verdict
(`feedback`, or `reflect`'s `misled` and `irrelevant`) leaves a mark on the memory, for questions
like one query or for any question (interfaces §8.14). A `query` mark applies when the Jaccard
similarity of the two questions' content-term sets (the lexical engine's stemmed terms without
stop words, kept as 8-byte hashes) is at least 0.5; an `any` mark always applies; a mark given
after an `as_of` recall's time does not. `D` is the smallest `d` of the marks that apply (marks do
not compound): a fresh mark halves the score, after 30 days it costs a quarter, after 90 days about
6 %. The memory is never filtered out. While `d < 0.95` the memory carries `Memory.feedback`
(`verdict`, `scope`, `at`) and its line in the text ends with `[marked not relevant on 2026-12-12
for a similar question]` (or `misleading`, or `for any question`), so the agent can judge whether
the old verdict still holds. A helpful verdict deletes the memory's marks. `D` applies in `recall`
only; `context` and `about` are unchanged.

**Source thread** (T1-A6, round 29, [plan](plans/t1-threads.md)). After ranking, a returned memory
written in another session than the caller's names that session when it is a thread: it has a
`title`, a `kind` other than `main`, or a `fork_of`. The line gets `(from thread 'Billing retry')`
after the gist (the title cut at 48 bytes; `(from a subagent)` without one), before any feedback
note, and is costed against the budget like the rest of the line. One lookup of the distinct
sessions of the top `k` (at most 32). Ranking is unchanged, and sessions without thread fields add
nothing, so a store without threads renders as before. `get --trace m-…` opens the thread and the
messages. `recall.source_tag = false` turns it off.

**Speaker** (round 60, AM-ADR-145). A memory with an `author` mention, such as a quote from a
conversation, ends with `(said by Marta)`, before the thread and any feedback note. `about`, `get`,
`list` and `--oneline` say it too. The embedder and the verifier read the name with the words. A
memory without an author renders as before.

`R` and `I` are deliberately bounded (together at most ×1.625, at least ×0.75) so relevance decides
and recency and importance break near-ties: Generative Agents' recency × importance × relevance with
relevance dominant. The sign of valence does not enter the score; its intensity lifts an evidence-backed memory (§3.2.1). All weights are configuration, calibrated by
the procedure of [evaluation §4.2](agent-memory-evaluation.md#42-calibrating-fusion-weights) (S3,
LongMemEval and S8). The defaults above come from the first calibration (E2, round 16): E1's
weights (`w_L = 1.0, w_V = 1.0, w_G = 0.8, k = 60`) let the weaker generator's head interleave with
the stronger one's top (a flat curve at `k = 60`), and a steeper `k` with less vector improved the
confirming half; `w_G` keeps E1's ratio to `w_L`, because LongMemEval cannot measure it. Rules are
not ranked (§8).

### 3.3 Collapse

After scoring: memories with the same `(subject, predicate)` whose predicate has cardinality `one`
collapse to one (higher trust wins, then the latest `valid_from`); identical normalized gists
collapse to the highest score; a memory and its `SAME_EVENT` twin collapse to the one with higher
trust. The survivor takes the best score of its group, so a collapse never pushes the answer down
the list.

### 3.4 What is retrievable at each stage

| Stage | Found by |
| --- | --- |
| `received` (just acknowledged) | L (gist and detail lexical), `get`, `list` without graph filters |
| `encoded` | + V |
| `appraised` | + salience factor `I` |
| `linked` | + G, `about`, `relations`, `check` walks through its edges, `list` graph filters (`subject`, `predicate`, `object`, `about`), collapse with duplicates, link-stage supersession |
| `consolidated` | Everything; activation tiers apply |

`meta.pending` reports how many of the agent's memories are not yet consolidated
([ingestion §3](agent-memory-ingestion.md#3-live-write-path)).

**Knowledge history (M2)** — `recall.known_at_revision` reads the store's assertion state at that
knowledge revision, while `as_of` independently selects the effective-time view. The default is the
current knowledge revision. A requested revision newer than current or older than the store's
history cutover is `invalid_input`. Historical recall uses a bounded lexical scan of at most 4,096
rows and reports `knowledge_window` when older rows remain outside that scan. It disables vector
and graph candidate generation, activation, neighbour expansion and session exposure updates. It adds
`historical_assertions` to `meta.degraded`. Rules and privacy checks use current policy. Knowledge
history covers assertion fields and captured episode evidence. Even the latest revision uses
this path when explicitly requested. Alias resolution and access policy are current. Recalled events
remain auditable. Purged, retracted or privacy-rewritten content is unavailable in history.

Before its link stage a memory's entities are not in the graph: a name known only from unlinked
memories answers `not_found` in `relations` and is `unresolved` in `check`, and `about` finds only the memories
that have the name in their text (§5.1). Rules
differ: `rule add` resolves or creates its target and `applies_to` nodes in its own transaction, so
a rule is delivered and checked as soon as it is acknowledged. Tests that need a settled store use
the bench's drain barrier ([evaluation §2](agent-memory-evaluation.md#2-harness)).

### 3.5 Deadline-driven recall

Owner requirement (round 18, RC-72): an agent in a sandbox gets its memories back within double-digit
milliseconds, **`recall` p95 ≤ 99 ms end to end** from the light CLI over `tls://` on the same host,
at 10k and 100k memories, for any query up to 512 tokens. Recall therefore plans to a deadline
instead of waiting for its slowest branch, which is the query embedding.

- **Everything starts at once.** On receipt, spotting, the lexical (L) and episode (E) generators,
  the graph generator (explicit, spotted, touched, session-focus and workspace seeds)
  and the rules start on the store's readers, and the query embedding is queued on the query pool
  ([server and CLI §9.2](agent-memory-server-and-cli.md#92-runtime-decided-by-spike-s-2)),
  which no background batch blocks. The vector generator (V) follows the embedding. The graph doesn't
  use what L or V found (since round 55; before, a second wave did, and answers depended on timing), so
  only a V that misses the cut-off changes an answer. The deterministic test harnesses (the trace runner,
  the LongMemEval harness) set `recall.deadline_ms = 10000`, so their rankings never depend on
  the machine's load (round 19). When every generator is done, recall fuses at once; the deadline
  only bounds the slow case.
- **The deadline.** `D` is `RequestMeta.deadline_ms` when the call carries one, otherwise
  `recall.deadline_ms` (default **250 ms**, 20 to 10,000), counted from when the server read the call.
  It was 80 ms until round 61. Nothing waits for the deadline: a recall answers as soon as its generators and the
  answer check are done, which at 10k and 100k stays within the 99 ms below while a core is free. A longer deadline only changes a
  busy server's answers, which now come later but complete (AM-ADR-146).
  As built (round 19): the deadline and the cut-off count on the monotonic clock from the moment the
  engine's dispatcher receives the call (`Ctx.started`), never on the engine's virtual clock, which
  only dates what is written; time a call spends queued for a worker before dispatch is not counted
  (A13's bench measures it).
- **The cut-off** is `D − R`, where `R` is `recall.fusion_reserve_ms` (default 4 ms, so the cut-off is 246 ms
  at the default deadline: fusion, multipliers, collapse, packing and rendering; A13 measured fuse + pack
  at p50 0.61, p95 0.83, p99 1.11 and **p99.9 2.2 ms** (max 3.4 ms, 300 cold calls per class at 10k and
  100k), and re-set it from 15 ms). At the cut-off
  recall fuses the generators that are done. If the vector branch (the query embedding or V) is still
  running, V is left out and the answer carries **`meta.degraded: ["vector_late"]`**; fusion (§3.2)
  works unchanged with one list fewer, as when the model is still loading.
- **Never cut: rules, L and G.** Rules are never dropped (§8). L and G are bounded by their own
  limits (§3.1, [storage §10.1](agent-memory-storage.md#101-complexity-and-budgets-per-agent)) and
  take ≤ 15 / 25 ms p95 at 10k / 100k, well inside the cut-off. When they are not done at the
  cut-off (at 1M, below), recall waits for them, then fuses, leaving out V if it is still running.
  With an explicit `deadline_ms`, a call whose L or G is not done by `D` answers
  `deadline_exceeded`, like every call.
- **A late embedding is not wasted.** The query embedding is not cancelled at the cut-off: it
  finishes and fills the per-store query-embedding cache ([storage §11](agent-memory-storage.md#11-server-side-caches)),
  so the same query again (a retry, a follow-up, another agent on the same store) gets V. A queued
  embedding is dropped instead when more than 4 embeddings wait on the query pool. V itself stops at
  the cut-off.
- **The query cap.** The query is embedded from its **first 32 tokens** (`recall.query_embed_max_tokens`,
  1 to 512; inputs are cut at 512 anyway); spotting, L and E use the whole query, and the cache key
  is the truncated token sequence. As built (P1a A14, round 19) the embedder port gains
  `Embedder::query_cut(text, cap) -> QueryCut {text, key}`: the default cuts at `cap`
  whitespace-separated words (a token is at most a word); the Granite embedder cuts at tokenizer
  tokens, embeds the decoded tokens and keys the cache by the blake3 of the cut token ids. The
  per-agent cache keeps 1,000 vectors and evicts the least recently used one ([storage §11](agent-memory-storage.md#11-server-side-caches)). Chosen from spike S-2 (candle, 2 threads, p50 / p95): 26.2 / 34.0 ms
  at ≤ 16 tokens and 56.9 / 67.3 ms at 64; about 36 / 45 ms at 32 tokens by interpolation (an
  estimate; A1a-9 measures it; budget p95 ≤ 55 ms). The vector branch is then about 50 ms p95 at
  100k (V ≤ 5 ms), inside the 80 ms that the server has; a 64-token cap (about 72 ms) leaves little margin for long
  queries. With `ort`, about 2× faster ([server and CLI §9.2](agent-memory-server-and-cli.md#92-runtime-decided-by-spike-s-2)),
  the owner can raise the cap to 64. The retrieval suites (E2 and S3, local models only) run with the
  cap, and any loss against the uncut query is reported to the owner, who may raise it.

| p95, reference hardware, same host | 10k | 100k | Basis |
| --- | --- | --- | --- |
| Light CLI: fresh process, identity, `tls://` handshake, `Hello` with the token, the call, printing | ≤ 6 ms | ≤ 6 ms | S-1: 2.83 ms ([server and CLI §11](agent-memory-server-and-cli.md#11-budgets)) |
| Sandbox network hop (namespace or container; 3 round trips) | ≤ 3 ms | ≤ 3 ms | A1a-9 measures it |
| Server: the call read to its `Result` written | ≤ 80 ms | ≤ 80 ms | The goal without load. `D` only bounds the slow case |
| Scheduling margin | 10 ms | 10 ms | |
| **End to end** | **≤ 99 ms** | **≤ 99 ms** | A1a-9 |

`vector_late` must stay rare: at 10k and 100k, at most 5 % of recalls per query-length class
(A1a-9), so the budget is not met by dropping V. Typical recalls finish well before the cut-off:
a short query's embedding takes about 26 ms, L and G about 10 to 20 ms, so the end-to-end time is
about 40 to 50 ms.

- **1M memories: the deadline rule** (until round 61; since then L + G are done well before the longer
  cut-off, and V with them). L + G take up to 80 ms p95 at 1M (H16), past the cut-off, so
  recall waits for them and leaves out a late V: the server's p95 is ≤ 100 ms (from 110 / 130 ms,
  [architecture §8](agent-memory-architecture.md#8-performance-budgets)), about 110 ms end to end.
  The 99 ms target holds at 1M only once L + G fit the cut-off (≤ 76 ms p95): an open item for the
  owner, not a P1a gate.
- **Remote links** add 3 round trips for a fresh CLI process (TCP, TLS 1.3, then `Hello` and the
  call pipelined): 3 ms on a 1 ms LAN, 30 ms over 10 ms. Sandboxed agents should use a server on the
  same host. Later options: a persistent connection per sandbox (one TLS connection kept by a small
  process in the sandbox, so a call pays one round trip) and 0-RTT for reads
  ([server and CLI §4.4](agent-memory-server-and-cli.md#44-light-cli-transport-decided-by-spike-s-1)).

### 3.6 Optional levers from the improvement cycles

The improvement cycles I1 and I3 ([I1](plans/i1-answer-quality.md), [I3](plans/i3-fixes.md)) added
levers to the engine's configuration (`EngineConfig.tuning`, `RecallTuning`). They are **off by
default** (except the advice weight, on since round 25, and the time window and vector depth, on since
round 47), so recall behaves as calibrated above until a configuration turns one on; they are not
keys of the configuration file yet, and the bench sets them per run (round 19, folding the cycles'
`SPEC:` notes).

| Lever | What it does | Default |
| --- | --- | --- |
| Session diversity | After fusion, either at most `cap` memories per session ahead of the rest, or a greedy re-rank where each further memory of an already chosen session counts `decay` times less, so a question that needs several sessions is not answered by many hits of one | Off |
| Time-aware ranking | The question's time expressions (the deterministic temporal spotter: relative dates, months, ordinals, "before" and "after") boost memories valid inside the named window (`window`), and an ordering cue (`earliest`, `most recent`) favours older or newer candidates (`order`). The window boost is `1 + window` inside a window, falling to 1 over a margin as wide as the window outside it, applied to the fused scores before the cross-encoder, so it decides what the cross-encoder reads and how the rest is ordered | **Window on since round 47: 1.0**, order off (AM-ADR-132) |
| Vector depth | V returns min(`k`, `vector_depth`) memories instead of 50 when the recall asks for more than 50, from the same 1,600 code candidates, so a large recall is filled from deeper in the vector list rather than from the tails of the other generators; the hits past 50 join fusion as a tail and the whole list is fused again at `vector_extra` times its weight (§3.2) | **On since round 47: depth 200, extra 0.67** (AM-ADR-131; depth 0 keeps 50, extra 0 drops the second share) |
| Advice requests | A question that asks for suggestions, tips or recommendations scales the vector and lexical weights (`vector_scale`, `lexical_scale`), since such questions are about the person's tastes rather than the words | **On since round 25: vector ×2**, lexical ×1 (I1: LongMemEval preference turn NDCG@10 0.629 to 0.680 fit, 0.505 to 0.569 confirm, no other type changed; the bench's `av=1` turns it off) |
| Neighbours | The memories written just before and after one of the `top` fused hits in the same session join the candidates at `decay` times the hit's score | Off (`top` 0) |
| Facts generator (I3) | A recall that names `kinds` asks every generator for `generator_size` candidates before the kinds filter (instead of 50), so a facts-only recall is not limited to the facts that happen to be in each list's top 50 | Off (0) |

Two write-side switches from I3 are **on** by default (engine configuration, not recall levers): the
validator dates an extracted event by the day its text names ([ingestion §10](agent-memory-ingestion.md#10-validator-the-write-choke-point-for-model-output),
V10), and the link stage supersedes extracted claims of a single-valued predicate across episodes
([storage §3.3](agent-memory-storage.md#33-predicate-registry)); turning them off reproduces I2.

### 3.7 Cross-encoder rerank (round 28)

**Removed in round 54 (AM-ADR-137).** From round 28 on, one of two cross-encoders reordered recall's first 20 or 30 candidates after fusion. Both came
from data for non-commercial use only. With the verifier and the deeper vector list in place they no longer earned their cost: nothing on short memories, 10 of 419
questions on whole chat messages, for 10 ms per recall, 135 MB of memory and a 110 MB download
([numbers](../crates/agent-memory-testkit/external-results/longmemeval/round54/README.md)). Recall now answers in fused order, with the memories that
the verifier finds to answer the question first. The settings `recall.rerank*` are ignored with a warning, and no server sends `rerank_late` or
`rerank_unavailable` any more.

### 3.8 What the answer check reads

With `recall.verify_on_read`, the verifier reads the first six memories of the fused order (`recall.verifier_top`) and up to four excerpts. **A third of these places, two of the six, are for the
memories closest to the question by meaning (AM-ADR-174).** The others are for the best of the rest, so no more is read. The order also counts shared words and recent use, and can put the one that
answers just behind. The closest are looked for among the memories that the check may choose from: the first 24 of the order, or the first `k` if that is more, and the first 64 for keywords. If the search by meaning was late or isn't there, the best six are read.
**Each memory is read alone. Only if nothing answers, those of the assistant's words that the question is closer to together with what was said before them (their aside key, §3.1) are read once more with that (AM-ADR-179).** Unrelated text in front hides answers and makes the check less strict.
Keywords are settled by their words: only four or more of which no memory has two are checked. Text that asks nothing, such as a file name, isn't checked, and neither is a recall with `k` above 50.

## 4. Worked example: what did Alice say about the deploy

Agent store (excerpt): `Alice_Martin` (person, alias `alice`, identity `acme:member/…`),
`Alice_Notifier` (service, alias `alice`), `Deploy_Process` (concept, aliases `deploy`, `deploys`),
and these memories:

| Memory | Gist | Mentions | Trust | S | Activation `B` |
| --- | --- | --- | --- | --- | --- |
| m-2a3b4c5d6e | Deploys need a green canary for 30 min first | Alice_Martin (author), Deploy_Process (subject) | person | 0.55 | -0.6 |
| m-6e5d4c3b2a | 2026-11-21 Alice rolled back my Friday deploy: canary errors at 4% | Alice_Martin (subject), Deploy_Process (mention) | system | 0.82 | -0.8 |
| m-7a7a7a7a7a | Alice prefers PRs under 300 lines | Alice_Martin (subject) | person | 0.30 | -1.2 |
| m-9b9b9b9b9b | The deploy script lives in ops/deploy.sh | Deploy_Process (mention) | agent | 0.10 | -2.0 |

1. **Spotting**: `alice` matches two nodes (weight 0.35 each); `deploy` matches `Deploy_Process`
   (0.7); the workspace repo seeds at 0.2.
2. **Generators**:
   - L (terms `alice`, `say`, `deploy`; entity names are in `search_extra`): m-2a3b (1), m-6e5d (2),
     m-9b9b (3).
   - V: m-6e5d (1), m-2a3b (2), m-7a7a (5).
   - G: m-2a3b gets `0.35·0.8 + 0.7·1.0 = 0.98` and m-6e5d `0.35·1.0 + 0.7·0.6 = 0.77` (before fan
     normalization, which divides both seeds' contributions alike here): m-2a3b (1), m-6e5d (2),
     m-9b9b (3), m-7a7a (4).
   - E: message `e-1c2d3e4f5a` "never deploy billing on Fridays without the canary", authored by
     Alice_Martin, boosted.
3. **Fusion** (×1000, the defaults of §3.2):

| Memory | L | V | G | rrf | T | I | R | final |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| m-6e5d4c3b2a | 2 | 1 | 2 | 105.0 | 1.0 | 1.15 | 1.03 | 124.4 |
| m-2a3b4c5d6e | 1 | 2 | 1 | 106.7 | 1.0 | 1.07 | 1.05 | 119.9 |
| m-9b9b9b9b9b | 3 | - | 3 | 66.3 | 0.9 | 1.0 | 0.75 | 44.8 |
| m-7a7a7a7a7a | - | 5 | 4 | 40.9 | 1.0 | 1.0 | 0.75 | 30.7 |

   G counts at 0.7 for what `Deploy_Process` reaches and at 0.35 for m-7a7a. The last two are far behind the
   best of L and V, so `I` and `R` don't lift them. Relevance alone is a near-tie (106.7 vs 105.0); salience and activation (P1b factors) put the
   high-stakes rollback first. With only P1a factors, m-2a3b would rank first.
4. **Pack and render**: m-2a3b under FACTS, m-6e5d under EVENTS (label `[fear]` because S ≥ 0.6),
   the authored message under EVIDENCE, all inside the memory fence; m-7a7a and m-9b9b follow in
   their sections (the output in
   [interfaces §8.2](agent-memory-interfaces.md#82-recall) shows the top lines).

No keyword routing is involved: "say" is not parsed; author mentions and the episode author boost
make "what Alice said" rank first in any language.

## 5. About an entity

`about <entity>` answers "everything I know about this person, agent, project, repo, document or
thing" in one bounded call.

### 5.1 Algorithm

1. **Resolve** (§2.2). Ambiguity returns candidates. `resolved_by`
   records how: `ref`, `identity`, `name`, `alias`, `fuzzy`, `self` or `workspace`.
   **By text (round 55, AM-ADR-140):** agents often save a fact without saying whom it is about. So every section
   reads the memories linked to the entity and those whose text has its name or an alias as whole words
   (at most 200 per name, through L; a name that two entities bear doesn't count). A name that no entity bears
   answers with the memories whose text has it, without `entity` and with `ABOUT <name> (named in)` in the text.
   Only when there are none either, and for a ref or an identity, the answer is `not_found`.
2. **Profile**: name, kind, aliases, identities, derived summary; for a `document` or `file`, its
   source record (URI, version last read, stale chunks).
3. **Rules** (never dropped): rules whose target or `applies_to` is the entity (`via: target` or
   `applies_to`), plus rules reached from it through structural out-edges (the `check` walk, §7;
   `via: path`, with the path); always-rules included.
4. **Facts**: current (or as-of) claim edges with the entity as subject or object in families
   `attribute`, `structural`, `lineage` and `custom`, plus the other semantic memories mentioning it
   (H5, H6, H9), lessons included; collapsed by cardinality; ordered by trust, then salience, then
   recency. A memory appears in one section only: claims in the `social` and `work` families are
   relations.
5. **Relations**: claim edges in families `social` and `work`, grouped by predicate, one hop. The
   typed item carries the canonical predicate and `direction` (`out` or `in`); the text renders
   inverse names for in-edges (`LED_BY`).
6. **Relationship** (people, agents, teams, projects): the agent's relationship core memory for the
   entity (H27), `entity_stats` (interactions, first and last, feedback counts, valence mean, emotion
   counts), and the latest feedback event from that person.
7. **Episodes**: episodic memories mentioning the entity, merged from the most recent (H8) and most
   salient (H9) lists: `score = 0.5 · recency_rank_score + 0.5 · S`; deduplicated.
8. **Sources**: for a document or file, the agent's projection grouped by anchor ("what do I know
   from X"), stale anchors flagged; for other entities, the documents their memories came from.
   As built (C4a, round 33): one header line per source (`s-… <uri> read Nx, M memories, K
   stale`), then its memories ordered by anchor (`#` first) and newest first; a document's
   anchored memories show here only, not again under facts or episodes.
9. **Timeline** (only when requested): every dated memory about the entity ordered by `valid_from`,
   superseded versions included with their validity (history), paginated.
10. **Appraisal** (P1b): the agent's appraisal history with the entity, from `entity_stats` and the
    memories that mention it: emotion label counts, mean valence and its monthly trend (month,
    mean valence, count; at most 12 months), and the three most salient memories involving it.
11. **Pack**: rules first, outside the memory fence; then, inside the fence, the sections in order
    with shares of the remaining budget (profile 10 %, facts 20 %, relations 15 %, relationship
    15 %, episodes 25 %, sources 10 %, appraisal 5 %; unused share passes on); whole lines only; a
    final `MORE` line with totals and the cursor for each cut section. `meta.truncated` is set
    whenever a section returns a next cursor, cut by `per_section` or by the budget.

All of it is filtered by the caller's view of the agent's store (the agent or the admin: both
see personal memories; derived uses such as identity evidence never take them), with external-trust
memories in their own UNTRUSTED lines and cold memories only with `include_cold`. `as_of` applies to facts, relations, rules and the timeline. The result is
cached per (entity, sections, budget) and invalidated by events touching the entity.

### 5.2 Special subjects

- `about self`: every ordinary section of the self node (named `self`, kind `agent`, its display
  name an alias), with the self-model, the self-knowledge core memories and recent own outcomes and
  their appraisal added to the profile (what the agent knows about itself).
- `about .`: the current workspace repository: structure facts, conventions, lessons, stale
  anchors, recent events in it.
- `about <document>`: the agent's projection of the document (whole-document memory first, then by
  chunk), staleness, and what links it to the agent's work.

## 6. Relations (graph neighbourhood)

`relations` is the lower-level view for power users and the v2 UI:

```
input: entity, direction ∈ {out, in, both}, predicates (or families), edge_types ⊆ {claim, mention, link},
       depth ∈ {1, 2}, limit_per_node ≤ 50, max_nodes ≤ 500, as_of?
1. root := resolve(entity)
2. frontier := {root}; for d in 1..=depth:
     claim:   edges(filter(current or as_of), frontier, predicates, direction, limit_per_node)   (H5/H6)
     mention: mentions_of(node, Recent) for each node in frontier (memory nodes returned)        (H8)
     link:    links(memories reached, both, types)                                              (H30)
     frontier := new nodes; stop at max_nodes (meta.truncated = true)
3. return nodes (with depth), edges (with ref, predicate, trust, validity), next_cursor
```

`limit_per_node` caps a node's claim edges in all, whatever the direction (`both` shares it). A
mention edge is typed `mention`, with the memory's ref as `from` and the role word (`subject`,
`object`, `mention`, `author`, `source`) as its predicate; a link edge carries the link-type word
(`SUPPORTS`, `SAME_EVENT`, ...).

External-trust edges are included and labelled unless `include_untrusted = false`. The text
rendering prints one edge per line (`Alice_Martin -LEADS-> Team_Backend (since 2026-09-01)
m-77c0de21aa`).

## 7. Conflict check

Deterministic, bounded and explainable. Unchanged in substance from the first round except that the
graph is the agent's own store (REVIEW F-09, F-16).

```
input: names N (≤ 32), proposed edges P (≤ 32), depth D ∈ 1..=3 (default 3)
STRUCTURAL = predicates with in_check = 1 (IS_A, CONTAINS, DEPENDS_ON, REQUIRES_RUNTIME,
             USES_PROTOCOL, MERGED_INTO, RENAMED_TO, SPLIT_INTO)

1. nodes := resolve(N ∪ subjects and objects of P), canonicalized through merged_into;
   a name with no node that is the subject of an edge in P becomes a virtual node (its edges are P's)
   unresolved := { n ∈ N ∪ objects of P : no node and n is not the subject of an edge in P }
2. forbid := rules with polarity forbid and status active (block-capable) or proposed (warn-only),
             indexed by their target node
3. breadth-first from nodes(N) over states (node, clean), clean = every edge so far is block-capable
   (not external-trust, not stale-sourced, not on probation or suspect; proposed edges are clean):
     for depth in 1..=D:
       edges := edges(current ∧ {active, probation, suspect}, frontier, STRUCTURAL, out,
                      per_node_limit = none)          -- every edge; no per-node cap
                ∪ { p ∈ P : p.subject ∈ frontier }
                ∪ RENAMED_TO edges walked in reverse as well (rendered RENAMED_FROM)
       each state is visited once, with one parent pointer; a node is reached at most twice
       (clean and not clean), so a short external path never hides a longer trusted one
       truncated := true and stop if 5,000 distinct nodes are reached (starts included; a node
       reached clean and not clean counts once) or 20,000 edges are read
       (D is the question's depth, not a bound: reaching D with nothing found is clear)
4. for every rule r in forbid and every candidate, if r's target was reached (depth 0 included):
     path := the clean state's path if r's target was reached clean, else the other one,
             as [name, PREDICATE, name, ...]
     severity := block if r.status = active and the path is clean; warn otherwise
   one conflict per rule: the best over candidates (block first, then the shorter path, then the
   earlier candidate in N)
5. verdict := block if any block; else warn if any warn;
              else unknown if truncated or unresolved is not empty; else clear
   truncated also sets meta.warnings: ["check_truncated"] (and `truncated: true`)
```

- Matching is on the rule's **target** only; depending on a rule's subject is not a conflict.
- An ambiguous name walks from every matching node: a conflict through any of them is reported.
- "Stale-sourced" needs document sources (P2): until then block-capability judges trust and status
  only.
- Proposed edges count as the caller's own claims (`via_proposed: true`) and can produce `block`.
- `unresolved` is always reported; "no conflict" for an unknown entity is `unknown`, never `clear`.
- No per-node cap: a hub with hundreds of structural edges is read completely, so a forbidden target
  past any fixed position is found. If a walk bound is hit, a found `block` or `warn` is still
  reported, but `clear` never is: the answer is `unknown` with `check_truncated`. The S2 suite has a
  high-fan-out fixture (500 out-edges, the forbidden path through edge 400).
- The engine reports; hosts that need enforcement gate on `block`.

Cost: one resolution, the rules cache, at most three graph queries (each bounded by the walk caps).

## 8. Rules delivery

| Rule | Delivered by | Budget |
| --- | --- | --- |
| `always` | `context` pinned block, every time; `recall` and `about` too when matched as below | Write-time cap (`rules_always_max_tokens`, default 600): the estimated tokens (§10) of the rendered RULES block of the active always-rules, header and ref lines included; `rule add`/`rule apply` refuse beyond it |
| `on_match` | `recall` and `about` when matched: its target or `applies_to` is an explicit seed (an entity in `recall`'s `about`, or the entity of an `about` call), a spotted seed (§2.1) or a touched entity, or its target is reached by the conflict walk from those seeds; `check` | Never dropped |
| `proposed` (rule suggestions) | `recall` and `context` deltas as `PROPOSED RULE (unconfirmed)`, typed with `proposed: true`; `check` warns only; `context`'s pinned block holds active always-rules only | |

Matching uses only explicit, spotted and touched seeds and the walk from them, never the weak seeds
of §2.3, so the rules a recall delivers are a function of the store and
the input alone (rule recall = 1.0 is deterministic).

- Every rule in the agent's store applies, whether added directly by the admin, applied with a key,
  or adopted from an authoritative document (rendered with its source).
- Delivered rules are typed in the output (`rules` of `recall` and `about`, `pinned.rules` of
  `context`), in delivery order, each with `via` (`always`, `target`, `applies_to`, `path`) and its
  path; the RULES block renders the same list ([interfaces §8.2](agent-memory-interfaces.md#82-recall)).
  **Delivery order**: rules matched by a seed as their target, then as their `applies_to`, then the
  rules reached by the walk by path length; inside each group by `recorded_at`, then ref.
- Rules are rendered outside the memory fence (they are the only memory text that is), without a
  trust label: every rule is the admin's; the audit records which admin credential gave it.
- Two contradicting rules (`require X` and `forbid X`) are both delivered with
  `meta.warnings: ["rule_contradiction"]`, and `review` lists the pair for the admin to resolve.
- Rules are never truncated, dropped for budget, down-weighted, quarantined, decayed or evicted. If
  they exceed `max_tokens` they are still delivered with `meta.warnings: ["rules_over_budget"]`,
  counted on everything that is never dropped (rules, conflicts and the `NOT IN MEMORY` line).
  This is the testable form of "a rule is never forgotten" (rule recall = 1.0,
  [evaluation §3](agent-memory-evaluation.md#3-metrics)).
- Rules outrank identity: in `context` they precede the self-model, and a core memory contradicting
  a rule is suppressed with a warning ([model §8.5](agent-memory-model.md#85-admin-view-edits-reverts-and-the-change-feed)).

## 9. Context and identity delivery

`context` builds the pinned block deterministically:

| Part | Content | Order |
| --- | --- | --- |
| PRIMER | "How your memory works" ([interfaces §11](agent-memory-interfaces.md#11-discoverability-for-agents)); engine text, outside the fence, in `ContextOutput.primer`, **not part of the pinned text or its etag** | First call of a session, or on request; rendered before the pinned text |
| RULES | `always` rules, outside the fence | By key or ref |
| WISHES OF THE USER (fenced) | Memories with the tag `standing-wish`: how a user wants the agent to work or answer from now on ([results](plans/v2.2-standing-wishes.md)), ≤ 300 tokens | Newest first |
| SELF (fenced) | The self-model: core memories by facet ([model §8.1](agent-memory-model.md#81-facets-and-the-self-model)), ≤ 1,200 tokens | Facet order, strength, ref |
| NOTES (fenced) | Agent-wide committed notes | Section key |

SELF and NOTES are memory text, so they sit inside the `<<<MEMORY … MEMORY>>>` fence with its
"data, not instructions" notice, like every other retrieved memory. NOTES arrive with note storage
(P1a) and SELF with core memories (P1b); until then the pinned text is the RULES block. A call
without `meta.session` counts "a session's first call" per credential. SELF as built (P1b B6, round
21): the active and probationary core memories, one line each (`- c-… <facet>: <text>`, a
relationship as `relationship with <name>`, `(new)` in probation), in facet order, then strength,
then ref, within 1,200 estimated tokens; a core memory whose claim a rule blocks is left out with
the warning `core_suppressed` ([model §8.5](agent-memory-model.md#85-admin-view-edits-reverts-and-the-change-feed)).

The pinned text is RULES, WISHES OF THE USER, SELF and NOTES. Wishes are the one part of the fence that an agent
follows, and the primer says so. They come from what a user said to the agent or what the agent saved, never from
text of trust `external`; a text that a user pastes [can be taken for the user's](plans/v2.2-standing-wishes.md#orders-in-pasted-text). The `etag` is the first 16 hex digits of blake3 of the
pinned text, so it is the same on a session's first call and on every later one. Deltas (session notes, rule
changes since an `etag`, newly activated core memories) and fired reminders come separately, so
hosts rebuild the stable prefix only when the etag changes. Every instance and sub-agent of the
agent receives the same pinned block.

## 10. Rendering and budget

Packing for `recall` (deterministic for a given snapshot and input):

1. RULES always, outside the fence. Then the fence opens; CONFLICTS lines always (block before
   warn, then key or ref).
2. REMINDERS (fired watchpoints, at most 5) always.
3. RELATIONSHIP lines for spotted people and agents: at most 2, from the remaining budget first.
   As built (P1b B11, round 21): the relationship core memory of each explicit, spotted or touched
   person or agent seed, in seed order; text only (no typed field carries them).
4. EVIDENCE: snippets of ≤ 300 bytes around the best match, each with episode ref, message number, day and author
   (typed in `evidence`), as many of the 10 best as fit into 30 % of what the parts above and the
   memories that answer leave. A snippet that answers comes first and may take more than that share,
   with what was said around it; those that are only related follow (AM-ADR-159). When the check finds no answer there are none, and
   after a check a call with `kinds` or `about` gets only those that answer, because `E` doesn't know
   either. A sentence that is quoted by a memory which had ended at the recall's time (`as_of`, or now) is
   marked in the excerpt and in the framing, with the memory that ended it (AM-ADR-162). That is done after
   the check, which reads the words as they were said, and before packing, so a note of about 15 tokens counts
   against the share. Nothing changes in the budget split when `E` finds nothing.
5. Memories in descending `final` score up to `k`, packed greedily, whole lines only; a gist longer
   than 400 bytes is cut at a character boundary with `... (get <ref>)`.
6. Grouping for display: FACTS (observations included), EVENTS, LESSONS, PREFERENCES, STALE,
   SUSPECT, UNTRUSTED, EVIDENCE, then the `NOT IN MEMORY` line; score order inside a section; the
   fence closes after the last section. Under it stands the verdict: which of the memories answer, or
   that none does ([interfaces §9](agent-memory-interfaces.md#9-rendering-and-token-budgets)).
7. `meta.tokens`, `meta.truncated`, `meta.dropped` report the outcome.

The packing selects the result, whatever `render` is: the typed `memories` are exactly the memories
of step 5 (descending final score, `score` set, never rules, external-trust ones only with
`include.untrusted`), `rules` the rules of step 1 in order, `evidence` the snippets of step 4, and
`data.text` renders that selection. A host using `render: none` gets the same answer as the light
CLI, and Recall@K and NDCG@K are computed on the typed `memories`.

Token estimate: `ceil(bytes / 3.5) + ceil(structural_chars / 2)` over `{ } [ ] < > : ; " \n`,
conservative (target within +0 % / +30 % of a real tokenizer, verified in P1 by the bench). Format
and sanitization: [interfaces §9](agent-memory-interfaces.md#9-rendering-and-token-budgets).

## 11. Utility model

The discounted Beta-Bernoulli model of the first round is kept (REVIEW F-14). It applies only to
**preferences and lessons**; rules and facts are never utility-scored.

| Event | Memories | Weight `a` | Outcome `y` |
| --- | --- | --- | --- |
| `feedback helpful` / `reflect --helped` | listed refs | 1.0 (0.25 when "shown, not used") | 1 |
| `feedback harmful` / `reflect --misled` | listed refs | same | 0 |
| `feedback irrelevant` | listed refs | none (recorded for evaluation) | - |
| `trajectory resolve success` | `used` refs | 1.0 | 1 |
| `trajectory resolve failure` | `used` refs | 1.0 | 0 |
| Shown without use | | none | - |

Update per event (defaults `γ = 0.97`, `κ = 1.5`, prior `α₀ = 2, β₀ = 1` at commit):

```
α ← 1 + γ·(α − 1) + a·y
β ← 1 + γ·(β − 1) + a·(1 − y)·κ
u_obs ← u_obs + 1                        (events with a ≥ 0.25)
μ = α / (α + β)       σ = sqrt( α·β / ((α + β)² · (α + β + 1)) )
```

| From | To | Condition |
| --- | --- | --- |
| active | probation | `u_obs ≥ 2` and `μ < 0.45` |
| probation | active | two consecutive helpful events and `μ ≥ 0.45` |
| active or probation | retired (`evicted`) | trust ≠ admin and `u_obs ≥ 3` and `μ + 0.8416·σ < 0.40` |

Worked example (lesson committed at `α = 2, β = 1`, three full-weight harmful events):

| After | α | β | μ | σ | μ + 0.8416σ | u_obs | Status |
| --- | --- | --- | --- | --- | --- | --- | --- |
| commit | 2.0000 | 1.0000 | 0.6667 | 0.2357 | 0.8650 | 0 | active |
| loss 1 | 1.9700 | 2.5000 | 0.4407 | 0.2123 | 0.6194 | 1 | active (u_obs < 2) |
| loss 2 | 1.9409 | 3.9550 | 0.3292 | 0.1790 | 0.4798 | 2 | probation (μ < 0.45) |
| loss 3 | 1.9127 | 5.3664 | 0.2628 | 0.1530 | 0.3915 | 3 | retired (evicted) |

Eviction is soft and reversible (`revise restore`); admin-authored preferences go to probation
at most. Helpful events and the `used` refs of a resolved trajectory are also activation use events;
harmful ones are not ([model §6.1](agent-memory-model.md#61-base-level-activation)).

**As built (C2, round 30, AM-ADR-102).** `model/utility.rs` holds the update, the transitions and
`U`; the worked example above is its unit test and the `c2_utility` test through `feedback
harmful` on both backends. Ratings come from `feedback helpful|harmful` (`weight` 1.0 or 0.25),
`reflect --helped|--misled` (1.0) and the `used` refs of `trajectory resolve` (`success` 1,
`failure` 0; `partial`, `abandoned` and `timeout` rate nothing). `irrelevant` leaves only its F1
mark. Only `active` and `probation` memories are rated (`suspect` with C3). `N` is the store's
`utility_events` meta value. `revise restore` brings an `evicted` memory back to `active` at the
prior. The defaults above stay until dogfooding data can calibrate them: on LongMemEval no memory
is rated, so `U = 1` and the benchmark is unchanged.

**Ranking factor.** `U` compares a memory's optimistic utility with the prior's, so it is continuous
at the first rating:

```
c = sqrt(ln(1 + N))                          N = the agent's total utility events
U = 1.0                                       when u_obs = 0
U = clamp((μ + 0.8·σ·c) / (μ₀ + 0.8·σ₀·c), 0.10, 1.35)    otherwise; μ₀ = 2/3, σ₀ = 0.2357 (the prior)
```

With `N = 1`: one helpful rating (`α = 2.97, β = 1`) gives `U ≈ 1.07`; one harmful rating gives
`U ≈ 0.71`. The first round's unnormalized form gave a helpful rating `U ≈ 0.88`, below an unrated
memory.

## 12. Epochs and quarantine

- `epoch bump {label, stack?}` (admin) increments the agent's epoch
  (`model:claude-opus-5.5`, `stack:svelte@5`).
- In one transaction: lessons with `epoch < new` and status `active` or `probation` become `suspect`
  (only those whose `stack` starts with the given prefix, when one is given). Rules, facts,
  preferences and core memories are never touched; a core lesson whose memory becomes suspect is
  flagged for review.
- Suspect memories rank at 0.7 and render under SUSPECT. Resolution: `revise restore` (re-stamps the
  epoch), `revise retract`, or the counterfactual auditor (P4).
- **Auto-restore**: a suspect lesson that proves itself in the new epoch (one full-weight helpful
  rating, or a `used` ref of a trajectory resolved `success`) returns to `active` with the current
  epoch; a harmful rating keeps it suspect and counts toward probation. So, before the auditor
  exists, lessons that still work recover by being used.
- Agentic Org bumps an agent's epoch when that agent's model or provider changes.
- As built (C3, round 32, AM-ADR-108): the current epoch is the store's `epoch` meta value (1
  before any bump, exported), stamped on every write and extraction; each bump's label and stack
  live in its `epoch_bumped` event, which also names (`review`) the core memories whose lesson
  became suspect. A 0.25-weight rating does not restore; a harmful rating updates the utility and
  keeps the lesson suspect. `revise restore` of a suspect lesson re-stamps it.

## 13. Time and structured queries

Explicit, deterministic parameters replace natural-language intent routing (REVIEW F-17).

| Need | Call |
| --- | --- |
| "How many times did the migration fail?" | `list --predicate FAILED --subject Prod_Migration --mode count` |
| "Every deprecated service" | `list --predicate STATUS --object Deprecated` |
| "What did we test the week after the Redis rollback?" | `recall "Redis rollback"` → ref → `list --around m-... --after 7d --edge end --mode timeline` |
| "What was true on 1 March?" | `recall "<topic>" --as-of 2026-03-01`, `about X --as-of 2026-03-01` |
| "History of how we sign JWTs" | `list --subject Auth_Service --predicate USES_ALGORITHM --mode timeline` |
| "What do I know from the handbook?" | `about Engineering_Handbook` |
| "Which of my memories came from the handbook's deploy section?" | `list --source Engineering_Handbook --anchor '#deploy'` |
| "My most significant moments this month" | `list --min-salience 0.6 --valid-between 2026-11-01,2026-12-01 --order salience` |

`mode: count` returns `{groups: [{key, count}], total}`; `mode: timeline` renders one line per memory
with `valid_from` (and `valid_to`). Modes, default statuses, the `valid_between` and `around`
windows, order and group keys are defined in one table in
[interfaces §8.11](agent-memory-interfaces.md#811-get-and-list).

## 14. Watchpoints and anchors

- **Watchpoints** fire in `context`, `recall` and `about` when touched or spotted entities match
  `on_entity`, `touched.files` match `on_file_glob` (core glob matcher: `*`, `?`, `**`, `[...]`,
  workspace-relative), or `touched.tools` equals `on_tool`. Fired watchpoints render under
  REMINDERS; `watch done` completes one-shot ones.
- **Anchors**: a memory with a `file` source carries its path and blake3 hash. When `recall`, `get`
  or `about` runs with a workspace root the server can read (same machine and OS user), the server verifies the
  anchors of the returned memories only: path validator → `(size, mtime)` cache → blake3 of files
  ≤ 1 MiB; a changed hash is shown as `(file changed)` in this answer and marks the memory `stale`
  through a read side effect (§1). Otherwise (a remote server, a sandboxed agent) the client or host
  passes `anchors: [{path, hash}]` it computed, since the server cannot see the worktree. Document
  sources become stale through `source changed` ([ingestion §9](agent-memory-ingestion.md#9-document-projections)).

## 15. Cost per recall (embedded backend, typical)

| Step | Queries | Notes |
| --- | --- | --- |
| Spotting | 1 | One indexed `IN` query (no dictionary cache in P1b, AM-ADR-89) |
| Lexical | 1 (+ cached per-term document counts) | FTS5 with join filter; frequent-term shape when needed, with the frequent terms scored in the core on the top 200 |
| Query embedding | 0 | The query's first 32 tokens on the query pool, in parallel with the generators; skipped on a cache hit; left out after the cut-off (§3.5) |
| Vector | 0 + 1 rerank | Popcount scan of the resident codes in the core, then one primary-key rerank query (32k rows, 1,600 for k = 50); stops at the cut-off |
| Spreading activation | ≤ 2 per hop, 2 hops | H8, H9, H5/H6 |
| Episodes | 1 | FTS5 |
| Rules + conflict walk | cache + ≤ 3 | |
| Relationship | ≤ 2 | H27 per spotted person or agent |
| Watchpoints | 0-1 | Cached active set |
| Anchors | ≤ k file stats | Only when the server can read the workspace |

Budgets per operation: [architecture §8](agent-memory-architecture.md#8-performance-budgets); per query
and per store size: [storage §10.1](agent-memory-storage.md#101-complexity-and-budgets-per-agent).
At 10k and 100k an idle server answers within 80 ms p95,
for any query length (the deadline of §3.5 only bounds a busy one), and the end-to-end p95 from a sandboxed light CLI is ≤ 99 ms (A1a-9).

**Where the time went** (P1a A14's per-branch trace, round 19; **provisional**: a loaded shared
4-core VM, not the reference runner). The query embedding's forward pass (47-58 ms p50, 60-75 ms p95
at the 32-token cap) is what misses the 65 ms cut-off there; lexical search (24-term cap) took 4 ms
p50, and the query pool's queue was not the cause; the binary-code scan and rerank added 8 ms p50 at
10k; fusion and packing took 0.7 ms p50 and 1-2 ms p95 against the 15 ms reserve. Two experiment
flags, off by default, test remedies without changing the default: `recall.embed_first` (queue the
embedding before spotting, rules and the walk) and `recall.lexical_max_terms` (keep only the
highest-IDF terms). A13 re-set `recall.fusion_reserve_ms` from 15 to 4 ms from measurement (fuse + pack p99.9 2.2 ms), so
the cut-off was 76 ms, and is 246 ms since round 61; the budgets stand.
