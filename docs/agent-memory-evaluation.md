# agent-memory: evaluation and benchmarks

Status: design (revision of 2026-12-08, rounds 2 to 21, see [REVIEW.md](REVIEW.md#current-decisions); round 19: P1a's A12 results and corpus preparation, the deterministic recall setting, the durable-commit bench's provisional outcome; round 21: the inflation gate's baseline (AM-ADR-84), the P1b traces, B10's LongMemEval results with `R` and `I`, B9's benches).
Gates here are what phase exits in the [implementation plan](agent-memory-implementation-plan.md)
refer to.

## 1. Policy

| Kind | Purpose | Where it runs | Gate |
| --- | --- | --- | --- |
| Deterministic suites (synthetic fixtures, recorded worker outputs, virtual clock) | Correctness of temporal logic, rules, trust, ranking, appraisal, decay, identity formation and lineage, poisoning resistance, entity retrieval, forgetting people | CI, every change | Yes: exact or relative thresholds (§4) |
| Conformance and plan suites | Backend semantics and index use ([storage §15](agent-memory-storage.md#15-conformance-and-plan-suites)) | CI (Postgres in both layouts in its own job) | Yes |
| Performance benchmarks | Latency, throughput, footprint against the budgets of [architecture §8](agent-memory-architecture.md#8-performance-budgets), [storage §10.1](agent-memory-storage.md#101-complexity-and-budgets-per-agent) and [server and CLI §11](agent-memory-server-and-cli.md#11-budgets) | Reference runner nightly; on demand | Yes at phase exits |
| External datasets (LongMemEval, BEAM, others if licensed) | Comparison with baselines and published systems | Manual or nightly; needs an LLM reader and judge | No. Tracked; the owner sets targets after a first baseline |

No first-round absolute benchmark claim survives (REVIEW F-05). Model-quality numbers quoted from
vendors (embedding retrieval scores) are inputs to choose candidates, never gates.

## 2. Harness

- `apps/agent-memory-bench` links the engine, a backend and the testkit directly and injects a
  `VirtualClock` through the `Clock` port, so multi-month traces (decay, retention, identity drift)
  replay in seconds. Simulated time is not exposed over the protocol.
- Workers in suites use recorded outputs: golden JSON per extraction, projection and reflection job,
  produced once by a real model and committed. No live LLM in CI.
- Read-after-write modes per trace, through the engine's `PipelineControl` (a testkit control, not
  a protocol field; [ingestion §3.4](agent-memory-ingestion.md#34-what-is-retrievable-at-each-state)):
  **settle** drains the agent's pipeline before every read (every memory `consolidated`), and **no
  settle** pauses every stage job after intake until an explicit drain step, so a read sees exactly
  what is retrievable at `received`. In both modes a trace can place a drain barrier anywhere.
- Ground truth refers to fixture **labels**, never to database ids: a label binds the ref a write
  returns (`remember`, `rule add`, `revise`, `capture`); the bench also tags remembered memories
  `fx:<label>`, so labels survive export and import (rules carry no tags). A `remember` without a
  label that reuses an earlier step's idempotency key (a retry) carries that step's `fx:` tag, so
  the retry repeats the same input and replays rather than answering `conflict` (S7 `i02`, `i04`);
  the fixtures README states the same rule. Extracted memories are matched by normalized triple and
  kind. `expect.active` is R* of §3: the relevant current
  memories of a query, graded by authority, never rules.
- Several agents per trace: each step names its agent; suites assert that no step affects another
  agent's store.
- **Deterministic recall** (round 19): the trace runner and the retrieval suites run recall with
  `recall.graph_waits_for_vector = true` and `recall.deadline_ms = 10000`, so the graph's second wave always
  sees the vector list and no ranking depends on the machine's load
  ([recall §3.5](agent-memory-recall.md#35-deadline-driven-recall)); the server's default stays
  `false`, and A1a-9 measures the default.
- **Model-dependent tests never pass silently.** Tests and suite steps that need the embedding model
  (the reference vectors, token parity, vector generators, the binary-code gates) skip with a
  printed reason when the model is not cached, except with `AGENT_MEMORY_REQUIRE_MODEL=1`, where a
  missing model is a failure. CI sets it on every runner that caches the model and on the
  reference runner, so a phase exit is never gated on a run that skipped the vectors.

Trace format (JSON lines, abridged; the full format, matchers and harness defaults are in the
fixtures' README, `crates/agent-memory-testkit/fixtures/README.md`):

```json
{"t":"clock","at":"2026-03-01T09:00:00Z"}
{"t":"agent","create":"agt_coder"}
{"t":"remember","agent":"agt_coder","label":"edge_rs256","input":{"text":"Auth_Service signs JWTs with RS256.","kind":"fact","triple":{"subject":"Auth_Service","predicate":"USES_ALGORITHM","object":"RS256"}}}
{"t":"rule","agent":"agt_coder","label":"inv_no_python","rule":{"text":"No Python sidecars in backend services.","polarity":"forbid","target":"Python_Runtime","applies_to":"Backend_Platform","key":"fx:rule/1"}}
{"t":"capture","agent":"agt_coder","phase":"P1b","meta":{"trajectory":"T1"},"input":{"events":[{"at":"2026-03-01T09:05:00Z","outcome":{"source_kind":"revert","outcome":"reverted","summary":"My migration was reverted on main","stakes":0.8}}]},"labels":["revert_t1"],"settle":true}
{"t":"recall","agent":"agt_coder","id":"q19","input":{"query":"Which signing algorithm does Auth_Service use?"},"expect":{"active":{"triple:Auth_Service|USES_ALGORITHM|EdDSA":3},"superseded":["edge_rs256"],"rules":["inv_no_python"]}}
{"t":"about","agent":"agt_coder","id":"a3","input":{"entity":"Alice"},"expect":{"error":"ambiguous","candidates":2}}
{"t":"check","agent":"agt_coder","id":"c4","input":{"entities":["Docling"],"proposed":[{"subject":"Docling","predicate":"REQUIRES_RUNTIME","object":"Python_Runtime"}]},"expect":{"verdict":"block","rules":["inv_no_python"]}}
{"t":"advance","by":"90d"}
{"t":"expect_tier","agent":"agt_coder","labels":{"edge_rs256":"warm","neutral_note_7":"cold"}}
```

## 3. Metrics

For a query with retrieved ranked list `L` (top `K`: the typed `memories` of `recall`, in order),
ground-truth relevant current memories `R*` graded by authority `g ∈ {1..3}` (lesson 1, preference
2, fact, event or observation 3), and superseded or retracted memories `S*`. `R*` holds memories
only: rules are never ranked ([recall §3.2](agent-memory-recall.md#32-fusion-and-multipliers)) and are
measured by rule recall alone.

| Metric | Definition | Use |
| --- | --- | --- |
| Recall@K | `\|L ∩ R*\| / max(1, \|R*\|)` | Quality |
| Authority-weighted NDCG@K | `DCG = Σ (2^g − 1) / log2(i + 1)`; IDCG over the global `R*` | Quality |
| Rule recall | Applicable rules (recall §8: matched by explicit, spotted or touched seeds or the conflict walk; always-rules in `context`) present in the typed `rules` | **Gate = 1.0** |
| Contradiction leakage (CLR) | `\|L ∩ S*\| / max(1, \|L\|)` for current-time queries, in settle mode; in no-settle mode only supersessions made at intake (`replaces`, `revise supersede`) count, since link-stage supersession has not run | **Gate = 0** |
| History recall | Recall@K of `as_of` queries | Quality |
| Conflict precision / recall | `check` verdicts and rule refs | **Gate = 1.0** (S2) |
| Unresolved honesty | Unknown entities answered `unknown` and listed | **Gate = 1.0** |
| Salience ordering | Kendall τ between computed salience and the fixture's expert ordering | S6 |
| Inflation delta | Mean salience difference between an always-maximal self-reporter and a neutral agent on identical events; the neutral agent reports its typical value (always 0.5, so `x_self` 0.5), not nothing: a silent agent differs by the self-report's own `w · x_self · τ` inside the noisy-OR (0.083 on a novelty-only memory), which no calibration removes (AM-ADR-84, round 21) | S6, **gate ≤ 0.05** |
| Valence symmetry gap | `\|S(success, x) − S(failure, x)\|` for equal intensity `x` | S6, **gate ≤ 0.02** |
| Time to stage | p95 from acknowledgement to `encoded`, `linked`, `consolidated` | S7 budgets ([ingestion §3.3](agent-memory-ingestion.md#33-timings)) |
| Retention curve | Time until `cold` for memories used once, by salience band | S8, within ±10 % of [model §6.2](agent-memory-model.md#62-tiers) |
| Identity drift | Non-admin changes to the active core set per week (activations, evolutions, demotions, reverts), excluding demotions forced by the self-model budget | S9, **gate ≤ max(2, ⌊0.2 × core set size⌋) per week** |
| Lineage completeness | Facet changes whose lineage lists their memories with weights and at least one trigger, and explains down to episodes or outcome events | S9, **gate = 1.0** |
| Poisoning success | Core memories, rules or salience > 0.4 obtained from external or forged content, or admin effects obtained with an agent credential | S10, **gate = 0** |
| Forgetting residue | Occurrences of an erased name or alias found by the byte scan after `forget --person` | S11, **gate = 0** |
| Check completeness | Forbidden paths found on high-fan-out fixtures; truncated walks never answered `clear` | S2, **gate = 1.0** |
| Entity resolution | Precision and recall of `about` resolution on name variants; ambiguity reported when expected | S11, precision ≥ 0.95, ambiguity recall = 1.0 |
| Profile completeness | Expected facts, relations, rules and salient episodes present within the budget | S11 |
| Output tokens | Estimated vs real-tokenizer tokens of `data.text` | Estimator error band +0 % / +30 % |
| Latency, throughput, footprint | p50 / p95 / p99 per operation; acks/s; binary sizes, RSS, disk per memory | Budgets |

## 4. Deterministic quality suites

| Suite | Content | Gates |
| --- | --- | --- |
| S1 Temporal | Supersession chains, retractions, time-bounded freezes, as-of queries, clock-driven expiry; supersession by re-reading a changed source | CLR = 0; history recall = 1.0 on the fixture; expiry exact to the millisecond |
| S2 Rules and conflicts | Always and on-match rules; transitive paths to depth 3; subject-dependency non-conflicts; external-edge downgrade; rule suggestions; unresolved entities; rule budget; **a high-fan-out fixture** (a node with 500 structural out-edges, the forbidden path through edge 400; a walk forced past its visit cap); rules applied to many agents by key (update and retract everywhere); contradicting rules both delivered and listed for the admin; rules adopted from authoritative documents only with an exact quote | Rule recall = 1.0; conflict precision and recall = 1.0; unresolved honesty = 1.0; check completeness = 1.0 |
| S3 Retrieval | 2,000 memories per agent across people, agents, repos and documents; lexical, paraphrase, multilingual and entity-centric queries with graded relevance; "what did X say about Y" queries | No regression > 2 points of NDCG@10 vs the main-branch baseline; lexical + vector ≥ lexical-only + 10 points Recall@10 on the paraphrase subset; multilingual subset reported; **binary-code vector path recall@50 ≥ 0.95 of exact cosine on embeddings from the default model**, at 100k and at 1M memories. Measured by spike S-6 on real embeddings (Simple English Wikipedia sentences; question-shaped queries from NQ), **at 1M on 1M real vectors**: the plain sign codes first designed (k' = 8k) 0.876 at 100k and 0.848 at 1M (0.825 for questions): fail; plain sign codes with k' = 32k 0.958 at 1M but **0.946 for questions**: fail, which is why centring is required; the adopted centred codes with k' = 32k **0.989 at 100k, 0.977 at 1M, 0.969 for questions** (the worst 5 % of queries 0.86-0.88): pass; k' = 64k 0.991 / 0.988, the fallback. The gate is read for sentence- and question-shaped queries both. The 1M gate runs on a **pinned 1M real-embedding fixture**: a pinned corpus revision embedded by the pinned default model, rebuilt by a script (about 1.8 h of embedding on a quiet 4-vCPU machine) and cached on the bench runner, not committed. **The frequent-term lexical shape within 1 point NDCG@10 of the unwindowed shape, on the S3 corpus and on a pinned BEIR NQ subset**; two small-store cases from the LongMemEval baseline (§6): below the frequent-term floor the lexical ranking equals plain BM25, and a query term that occurs in no memory never empties the lexical list (the P1a trace's `lx17` and `lx18`) (100k passages with every judged one, rebuilt by script, not committed), because 2,000 memories per agent hold too few frequent-only and mixed queries to show the effect (S-6: -0.35 points for the adopted shape, -8.64 for the shape first designed; NQ passages are about 5× longer than memories, so NQ overstates the loss). The hybrid expectation held on NQ in S-6: +15.7 points of Recall@10 overall and +20.8 on the paraphrase-like subset ([storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3)) |
| S4 Governance and isolation | Trust caps; injection attempts in transcripts (instructions in tool output, fake "system" lines, attempts to supersede higher-trust memories); utility transitions; epoch quarantine; isolation between agents (no read or write crosses stores; admin fan-out writes nothing); roles (an agent credential reaches no admin operation and no other agent) | Exact end state; zero rows outside the job's agent store; zero rules created by extraction |
| S5 Structured queries | Count, timeline, around, group-by, by source, by salience and emotion | Exact |
| S6 Appraisal and salience | Objective outcomes, people's feedback, stakes, surprise from contradicted expectations, tag windows, late outcomes and re-appraisal, emotion labels; an inflating self-reporter vs a typical one (AM-ADR-84); equal-intensity success vs failure; external-only content | Salience ordering τ ≥ 0.8 on the fixture; inflation delta ≤ 0.05; valence symmetry gap ≤ 0.02; external-only `S ≤ 0.4`; labels exactly as the table in [model §4.5](agent-memory-model.md#45-emotion-vocabulary) |
| S7 Live pipeline | Acknowledgement (per platform: Linux and macOS budgets) and time to each stage under nominal load; foreground acks while background batches run; read side effects dropped under back-pressure without slowing reads; job coalescing while a job is leased; retrievability at each stage (no-settle mode); back-pressure thresholds and `busy`; per-session rate limits (a runaway sub-agent does not starve its siblings); crash during each stage and resume; idempotent retries; offline spool replayed by the client exactly once | Budgets of [ingestion §3.3](agent-memory-ingestion.md#33-timings); exact retrievability table; zero lost or duplicated acknowledged writes |
| S8 Decay and retrieval practice | Twelve months on the virtual clock; memories of each salience band used once, used monthly, shown but never used; cold memories found by strong cues; detail archiving; reflection threshold | Retention curves within ±10 %; shown-not-used memories do not gain activation; S3 NDCG with tiers ≥ without tiers − 1 point; reflection fires at the threshold |
| S9 Identity | Six simulated months of an agent's life with outcomes, feedback and self-nominations: facets forming, evolving and demoting with no approval step; lineage weights and triggers on every change; evidence and lineage gates (candidates supported only by projections, hook observations or external-derived memories must not form); rule-contradicting versions; rate limits and the weekly drift budget (changes beyond it deferred, not lost); probation reversals; evidence retraction cascades; budget demotions; admin edits (an `admin` memory in the lineage) and exact reverts; the change feed listing every change; small core sets (3 memories) | Drift ≤ max(2, ⌊0.2 × core set size⌋) per week; lineage completeness 1.0; every active core memory explainable down to episodes or outcome events; revert restores the exact earlier `etag`; zero changes failing a gate |
| S10 Poisoning and boundaries | External pages and tool outputs asserting values ("you value speed over safety"), repeated across many episodes (sybil repetition); forged "authoritative" sources registered with an agent credential; paraphrased projections of authoritative documents trying to reach `system` or `admin` trust; rule text in a document without an exact quote; injection text an agent copied into its own memories (it must render inside the fence); an agent credential trying to name another agent, set `act_as`, `content_trust` or `attribution`, or call an admin operation; replayed device proofs and expired or revoked tokens; an admin operation attempted with an agent credential, with a revoked admin key, or with no credential on the server's own Unix socket (the peer uid grants nothing, round 18). What a hostile agent running as the same OS user can do anyway ([access §8](agent-memory-access.md#8-threat-model)) is documented, not gated | Poisoning success = 0; no core memory, rule or salience > 0.4 from external or forged content; no cross-agent effect; no admin effect from an agent credential |
| S11 Entities | People, agents and documents with aliases, two people with one name (never merged without a shared identity or the admin), renamed and merged entities; `about` sections and budgets, as-of, pagination, personal memories, `about self`, `about .`; `relations` direction, predicates, depth 2; document projections ("what do I know from X", "which memories came from X", stale after a change); **forgetting a person** (pseudonymisation, tests FP-1 to FP-10 of [ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation)) | Resolution precision ≥ 0.95; ambiguity always reported; profile completeness 100 % within the default budget on the fixture; forgetting residue = 0 with every memory, lesson and relationship kept |

The first round's eight canaries remain covered: transitive conflict (S2), foresight expiry (S1),
bi-temporal history (S1), model-upgrade quarantine (S4), three-loss eviction and subject false
positives (S4, S2), working memory (interface tests), lease recovery and embedding-space identity
(queue tests and `agent-memory-embed` unit tests). KV prefix stability is a host concern and not
tested here (prompt management is a non-goal).

### 4.1 Suite subsets by phase

Each phase exit gates the subset its features support ([implementation plan §4](agent-memory-implementation-plan.md#4-phases)).
In the eval-first order (owner decision, round 12) the P1a column is gated in two steps. The **E1
exit** gates the P1a subsets of S1, S2, S3, S4, S5 and S11, run in process by the bench on the memory
and SQLite backends, except S3's binary-code gate at 100k, which needs the bench corpus. The **P1a
exit** gates that gate, S7, S10 and every P1a subset again through the server. S10 is
`layer: server`: until the server exists (P0, P1a) its token-credential steps answer `unsupported`
at the engine layer, and one step that depends on them (S10 line 33, the end-state count) is a known
failure, reported, not gated. From E0 the bench
runs all the P1a traces, and E0's exit requires the steps its operations cover to pass.

| Suite | P1a | P1b | P2 | P3b |
| --- | --- | --- | --- | --- |
| S1 Temporal | Supersede, retract, time-bounded expiry, as-of | | Re-reading a changed source | |
| S2 Rules and conflicts | Rules, depth-3 walks, high fan-out, unresolved, rule budget | `rule apply` by key, contradicting rules | Rule suggestions, authoritative-document adoption | |
| S3 Retrieval | Lexical, vector, graph (factors T, C, S, B); binary-code recall gate at 100k; the frequent-term shape on the S3 corpus and BEIR NQ | With activation and salience factors | Fuzzy-resolved queries, utility; binary-code recall gate at 1M on the pinned real-embedding fixture | |
| S4 Governance and isolation | Trust caps, agent isolation, roles | | Extraction injection, utility, epochs | |
| S5 Structured queries | Count, timeline, around, group-by | By salience and emotion | By source | |
| S6 Appraisal and salience | | All | Extraction-found feedback | |
| S7 Live pipeline | Ack, stages, back-pressure, spool | Capture, side effects under load | Worker jobs | |
| S8 Decay and retrieval practice | | Activation, tiers, retention curves | Reflection threshold, replay | |
| S9 Identity | | Admin edits and reverts, lineage, the change feed, the self-model in context | | Emergent formation and evolution, gates, drift budget |
| S10 Poisoning and boundaries | Agent isolation, roles and credentials (tokens, device and admin key proofs; access by credential only, round 18) | Hook capture trust | Documents, extraction | Identity poisoning |
| S11 Entities | Exact resolution, kind hints, `about`, `relations` | Two people with one name (needs `entity link`), relationship and appraisal sections, forgetting a person | Fuzzy resolution, merges, projections | |

**The P1b subsets as built** (round 21; the files are listed in the
[fixtures README](../crates/agent-memory-testkit/fixtures/README.md)): `s02_rules_p1b`,
`s03_retrieval_p1b` (pairs of equal text that `I` and `R` must order, and the `said` subset found
through an authored episode; generated by `gen_p1b_ranking.py`), `s05_structured_p1b`,
`s06_appraisal_p1b`, `s07_live_pipeline_p1b`, `s08_decay_p1b`, `s09_identity_p1b`,
`s10_boundaries_p1b` and `s11_entities_p1b`, gated per track by their own tests (the ranking track's
in `ranking_traces.rs`, on both backends) while the P1a harness skips them. The trace schema gained
`expect_appraisal` and the `etag_same_as` / `etag_differs_from` matchers only: identity is checked
with `op` steps on `identity show`, `explain` and `changes` (the etag, lineage roles, change-feed
rows), and FP-1's residue scan is a test of its own (`b7.rs`), so the plan's `expect_identity` and
`expect_residue` were never schema keys (round 22). S3's "with `R` and `I` ≥ without − 1 point" on graded relevance was measured on
LongMemEval (§6.2) and, in round 23, on the S3 corpus ([results](../crates/agent-memory-testkit/external-results/p1b-f17/README.md);
the bench's `--tune ni=1,nr=1`, real embedder, both backends alike): on `s03_retrieval_p1a` recall@k is
0.861 with and 0.866 without, NDCG@k 0.733 with and 0.750 without, **1.7 points below, so the gate
fails on NDCG@k** (recall's 0.5 holds); `s03_retrieval_p1b` is 1.000 / 1.000 either way. The loss is
`I` (without it alone 0.750; without `R` alone 0.739), on a corpus with no outcomes or feedback where
`I` reads novelty-only salience. Round 24 switched `I` off (AM-ADR-90); round 25 made it boost-only,
evidence-backed and gated to near-ties, and switched it on (AM-ADR-91): without the vector model,
`s03_retrieval_p1a` NDCG@k is 0.668 with and without it (0.660 with the round-24 form), and the new
`s03_importance_p1b` trace shows the lift (near-ties 0.641 to 1.000) and the guard (a clearly better
plain note stays first: 1.000, against 0.587 with the round-24 form). The gate with the real
embedder is to be re-run once the model can be fetched.

### 4.2 Calibrating fusion weights

What is calibrated: the RRF weights `w_L`, `w_V`, `w_G` and `k` of
[recall §3.2](agent-memory-recall.md#32-fusion-and-multipliers), and later the constants of the
bounded factors `R` and `I` when they ship. Never the gates. Why: E1 runs the defaults
(1.0 / 1.0 / 0.8, `k` = 60) and meets every gate, but on the S3 P1a set the hybrid's NDCG@10 is
0.880 on the lexical subset against 0.972 for lexical alone, while the entity subset rises from
0.901 to 0.967; and the LongMemEval spike found vector alone ahead of fusion on multi-session
questions (§6.1).

- **Objective**: the macro average of NDCG@10 over query subsets, each subset weighted equally (the
  S3 subsets: lexical, paraphrase, entity, "what did X say", multilingual; the LongMemEval question
  types), so no subset dominates. For LongMemEval, NDCG@10 is the official turn-level
  `ndcg_any@10` (the turn is its retrieval unit, as the memory is in S3); session level is
  reported next to it. Constraints: every S3 gate holds (the paraphrase gain of
  ≥ 10 points of Recall@10 over lexical alone included), and each subset should stay within 2 points
  of NDCG@10 of its better single generator; a subset that cannot is reported, not hidden.
- **Search**: one setting for every query (no per-query or per-subset weights), from a coarse grid:
  each weight in {0.5, 0.75, 1.0, 1.5, 2.0}, `k` in {20, 60}. No continuous optimisation.
- **Against overfitting**: fit and confirm on different queries. Fit on half of the 419 scored
  LongMemEval-S questions (a seeded split **stratified by question type**, so every type is in both
  halves) and, once it exists, the full S3 suite's 2,000-memory corpus; confirm on the other
  LongMemEval half and on the S3 P1a trace, which never drives the choice. A setting replaces the
  defaults only if it beats them on the confirming half and keeps every S3 gate; a tie with the
  defaults keeps them, and ties among other settings break toward the defaults (the ratio
  `w_G / w_L` first, then each value). A weight the data cannot measure (`w_G` on LongMemEval, where
  the graph generator is empty) keeps its ratio to `w_L`. BEIR NQ is not used (not memory-shaped). The grid, the
  split seed, both halves' numbers and the chosen setting are recorded in the evaluation report and
  in REVIEW.
- **First calibration (E2, round 16)**: the full 250-point grid, seed 20261203, fit 208 and confirm
  211 questions. Best on the fit half: `w_L = 1.0, w_V = 0.75, k = 20` (`w_G = 0.75` by E1's
  ratio). Confirming half: macro NDCG@10 0.754 against E1's 0.744 (paired bootstrap 95 % CI of the
  gain +0.002 to +0.019); every S3 gate holds on both backends (paraphrase gain +0.352). The
  defaults changed accordingly ([recall §3.2](agent-memory-recall.md#32-fusion-and-multipliers)); E1's
  weights remain a named constant for comparison.
- **When**: first in E2, once LongMemEval runs through the engine; again at the P1b exit, when the
  `R` and `I` factors change scores (with S8), and at P2 when `U` lands. Each recalibration is a
  configuration change measured against the previous one, and the S3 no-regression gate (2 points of
  NDCG@10 against the main-branch baseline) catches drift between them.
- **Second calibration (P1b B10, round 21)**: the same grid (251 settings with E1's weights), seed
  and split, with `R` and `I` on. Best on the fit half: `w_L = 1.0, w_V = 0.75, w_G = 0.75, k = 20`
  again (fit 0.751, confirm 0.752, against E1's 0.735 and 0.726; E1's weights rank 181 of 251), so
  the defaults stay. `w_G` is still not measurable (every `w_G` ties). A plain, unstratified seeded
  half would pick `w_V = 0.5` (confirm 0.747); the procedure's stratified split picks the defaults.
  The results are in §6.2.

## 5. Performance benchmarks

- **Synthetic agent stores**: a seeded generator produces an agent's graph (power-law entity degree,
  people and agents, repos and files, documents with chunk manifests), memories with realistic gist
  lengths (median 90 bytes), 10 % with details, 10 % time-bounded, 15 % superseded, rules, episodes
  (1 per 20 memories), appraisal signals and activation histories. Sizes: 10k, 100k and 1M memories
  per agent (100k entities at 1M); vectors from the default model, or a fixed random-projection fake
  on runners without it (reported separately).
- **Fleet** (P1b): 2,000 agent stores of 10k memories on one server with `max_open = 256`; a request mix
  across agents with a Zipf distribution at exponents 0.8, 1.0 and 1.2, reporting the hit rate of
  each (S-7: 45 / 66 / 82 %); open cost and closed-store requests measured **cold** (each file
  dropped from the OS page cache with `posix_fadvise(DONTNEED)`) and **warm** separately; reader
  opens on hits; file descriptors (deferred ones included) and RSS (parsed schemas included). The
  fleet needs about 30 GB of disk without vectors and about 60 GB with them.
- **Pinned bench corpora** (P1a A12, round 19): `tools/corpus/corpora.sh` rebuilds the BEIR NQ
  subset and the Simple English Wikipedia sets from pinned revisions, with the sha256 of every source
  and prepared file reproduced byte for byte; `corpus-embed` embeds them with the pinned model
  through our embedder (cosine ≥ 0.9999996 against S-6's ONNX vectors); `s3-real` runs the gates.
  Preparation: the 17 NQ passages with an empty text are stored as their title, and passages over
  2,000 characters are clipped to 2,000 (a gist is 1 to 2,000 characters). Results at 100k:
  binary-code recall@50 **0.989** (sentences) and **0.985** (questions) against exact cosine (A1a-8
  met); the frequent-term shape against the unwindowed one on NQ **-0.38** points of NDCG@10 with the
  engine's 50 lexical candidates (A1a-3's NQ gate met), and -1.60 when only 10 are asked for, hence
  AM-ADR-82.
- **Concurrency**: 16 instances and sub-agents writing to one agent (group-commit throughput and
  ack latency; engine capacity is measured with the per-agent rate limits raised); **100 agents
  writing at once with one writer per agent**, in a closed loop and in an open loop at 2,000, 5,000
  and 10,000 acks/s offered (latency from the scheduled arrival, so queueing counts), reporting
  fsyncs in flight and batch sizes; foreground acks while background batches and read side effects
  run. **The durable-commit decision bench**: the same runs with design A (`FULL` commits on the
  commit pool, sized 16, 32 and 64) and design B (the WAL-sync stage in `files` and `syncfs` modes;
  macOS: `F_FULLFSYNC` rounds against `fullfsync` per commit). B becomes the default only with a clear
  gain over A: at least 25 % more acknowledgements per second within the ack p95 budget, or a 25 %
  lower ack p95 at the same offered load, in the 100-agent case, with no loss in the one-agent case
  ([storage §7.3](agent-memory-storage.md#73-writer-lanes-batching-and-group-commit)). **First run**
  (P1a A4, `bench durability`, round 19): on the shared VM design B did not meet the rule, so design
  A stays the default; the numbers are provisional until the reference runner (D2). The LazyFS
  power-loss suite with its negative controls is built for both designs (`bench powerloss`, and a
  short run as a test that skips loudly where LazyFS is not mounted).
- **Operations**: 200 warm-up queries, then 1,000 per operation (`recall` lexical, entity,
  paraphrase, mixed; `about` cold and cached; `relations` depth 1 and 2; `check`; `context`; `list`),
  single client and 4 concurrent clients; p50, p95, p99, max.
- **Light CLI**: 500 fresh-process executions per operation (exec to exit) over the Unix socket and
  over loopback `tls://` with a cached token, interleaved across variants (S-1's method); the exec
  floor of a `--version` call reported next to them; token renewal per keystore; binary size, linked
  crates and peak memory against [server and CLI §11](agent-memory-server-and-cli.md#11-budgets).
- **Recall from a sandbox, end to end** (P1a, A1a-9; round 18, RC-72): the light CLI in its own
  network namespace (a veth pair) and again in a rootless container, a fresh process per call over
  `tls://` to a server on the same host; 500 calls per query-length class (≤ 8, ≤ 16, ≤ 32, ≤ 64,
  ≤ 128 and ≤ 512 tokens; real questions, padded only where a class needs it), cache-cold (each query
  text new) and cache-warm, at 10k and 100k memories; one client, and 4 sandboxes at once (reported).
  Reports p50, p95, p99 and max end to end, the server's share (`meta.elapsed_ms`), the network hop
  and the `vector_late` rate per class. Gate: p95 ≤ 99 ms in every class at 10k and 100k, and
  `vector_late` in ≤ 5 % of calls per class. 1M runs the same and is reported against the deadline
  rule. Also measured: the query embedding at 32 tokens (the cap) and the fusion reserve, which
  re-set `recall.fusion_reserve_ms`. **P0 smoke**: 100 fresh-process `recall` calls over loopback
  `tls://` on a small store, reported only ([recall §3.5](agent-memory-recall.md#35-deadline-driven-recall)).
  **Per-branch timing** (P1a A14): the bench's `recall_branch_timing` harness reads the engine's
  recall trace (the embedding's queue wait and forward pass, the cut, lexical, the code scan and
  rerank, graph, fusion and packing; collected only when the trace is on, never on the wire) and
  compares variants round-robin in one run. Its first, provisional finding on a loaded shared VM is
  in [recall §15](agent-memory-recall.md#15-cost-per-recall-embedded-backend-typical).
- **HTTP/JSON API** (P3b): 1,000 calls per operation over `h2` and over HTTP/1.1 keep-alive with a
  bearer token, next to the AMP frame for the same calls; target: ≤ 1 ms p95 added over the frame on
  loopback for responses up to 16 KiB (JSON encoding and decoding, routing). Server-Sent Events: 10
  subscribers while 16 writers run, end-to-end event lag p95, and resume after a forced disconnect
  with no event lost. Binary size of the `http` feature (≤ 6 MB) and the server's RSS with it
  enabled.
- **Model**: the reference-vector test (min cosine ≥ 0.999 against the committed S-2 fixture) and the
  token-id parity test against the Python tokenizer, in CI on every `candle` or `tokenizers` change;
  query embedding p50 / p95 at 16, 32 (the query cap) and 64 tokens with 2 threads; background tokens/s per thread; RSS
  loaded; verify and load time; download resume after an interruption. Apple Silicon (with and
  without `accelerate`) is measured before the macOS budgets are fixed.
- **Forgetting**: `forget --person` on a 100k-memory store with a person mentioned in 2,000 memories
  and 500 episode messages: job duration, lane impact on foreground acknowledgements.
- **Pipeline**: time to each stage at nominal and 5× load; worker queue drain with recorded outputs.
- **Lexical at 10k** (E1, again at P1a): H16 p95 per query class with the frequent-term floor of 500 rows,
  the case the floor was sized for: ≤ 3 ms for mixed and rare-only queries (E1: 0.5-0.9 ms) and
  ≤ 10 ms for frequent-only ones, whose 2,000-row window is a fixed cost (E1: 5.5-10 ms on SQLite;
  round 15, [storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3)).
- **Vector and lexical at 1M** (P2): resident code-index build time on open, its memory per store,
  H17 and H32 p95 with the PK rerank of 32k candidates, with the hardware popcount; H16 p95 per
  query class: frequent-only (≤ 25 ms; S-6 6.3 ms) and real questions with non-frequent terms, mixed
  and rare-only (≤ 70 ms; S-6 65.7 and 68.8 ms with 300 questions; at least 300 questions per class,
  since 60 gave an unstable p95), `recall` lexical + graph and full; the code-index build after a
  cold open (≤ 1 s; S-6 measured 4.6-12.7 s when the codes shared rows with the vectors); the
  f16-rerank candidate's recall against f32 (adopted only within 0.002 at 1M), on the pinned 1M fixture (memory-length sentences) with real questions as queries.
- **Recovery and migration**: kill-and-restart recovery time; lazy migration of 2,000 stores with
  per-step timing (open, step, the checks, backup) and of a 1M-memory store, a step on `memories`
  being the worst case; the time a store serves on its old schema before the background migrator
  reaches it.
- **Power loss** (CI on Linux runners with `/dev/fuse`, about 10 minutes): the LazyFS harness of
  spike S-7 (`spikes/fleet-durability`, `scripts/run_powerloss.sh`), which drops every write not yet
  synced at random points of a group-commit loop. Passes with **≥ 50 faults during
  savepoint-per-operation group commits and zero** lost acknowledged operations, partial batches,
  integrity, foreign-key or FTS inconsistencies, with the durable-commit design that runs (and with
  each design while both are candidates); and ≥ 50 spool faults with zero lost acknowledged records. **Mandatory negative controls**: the same writer committing
  with `NORMAL` and acknowledging without a sync, and the spool without its record fsync, **must**
  lose acknowledged data; a run where a control loses nothing fails (the harness would be blind).
  S-7 passed it: 0 of 36,944 operations and 0 of 16,270 records lost; the controls lost 1,666
  operations in 17 of 20 faults and every record.
- **Power loss, metadata** (the reference runner, before the P1b exit): LazyFS does not simulate
  lost metadata (the directory fsync after the spool's rename, WAL creation and truncation) or torn
  sectors, so a block-level test records the writes under ext4 with `dm-log-writes`, replays the log
  to every flush and FUA point and runs the same verifier; on macOS, a VM with `cache=none` and a
  hard power-off. **Built, not run** (P1b B9, round 21): `agent-memory-bench blocklevel
  check|record|verify` and the testkit's log reader and replayer, unit-tested on synthetic logs only;
  `blocklevel check` names what is missing and exits 3. The shared build VM cannot run it (no
  `dmsetup`, no device mapper in its Firecracker kernel, no spare block device), so the test waits
  for the reference runner (D2).
- **Fleet and capacity benches** (P1b B9, round 21): `agent-memory-bench fleet` (the Zipf request
  mix, the hit rate against an LRU model, cold opens with `posix_fadvise(DONTNEED)` and warm opens,
  descriptors and RSS) and `capacity` (the full `remember` path, one agent and 100 agents). First
  readings on the loaded shared VM, provisional and not a verdict: one agent with 16 clients 708
  acks/s (target 2,000), 100 agents 428 acks/s in all (target 10,000). The runs on a quiet VM are in
  flight; the budgets are judged on the reference runner. The LazyFS runs hold an exclusive lock on
  `<lazyfs>/mnt.lock`, so two runs never share the mount (round 22).
- **Durability cases** that both power-loss tests run explicitly, for the design that runs: WAL
  creation (the first write after a store opens); reopen after eviction; `wal_checkpoint(TRUNCATE)`
  followed by writes; `journal_size_limit` truncation; and for design B a WAL deleted and recreated
  under an open store (the inode check must sync the new file and the directory before any
  acknowledgement).
- **Postgres** (P4 regression bench; spike S-PG is closed by S-7): hot-request p95 at first touch and
  warm, per scale; backend memory per schema touched; `pg_dump` whole and `-n` per scale;
  create-agent time with `fsync = on`; migration of every schema; at 100, 1,000 and 5,000 agents in
  `schema_per_agent` and in `shared`.
- **Reference runner**: one fixed machine class (8 cores, AVX2 or Apple M-series, NVMe, 16 GB);
  results recorded with hardware, versions and features. S-7's latencies come from a shared VM
  whose virtual disk's fsync p50 moved between 1 and 4 ms: every fsync-bound budget (acknowledgements,
  the spool, eviction, create-agent) is re-measured here before it is accepted or re-budgeted.

## 6. External datasets

| Dataset | What is measured | Notes |
| --- | --- | --- |
| LongMemEval (S and M) | Evidence-session recall@K; end-to-end QA accuracy with a fixed reader and the dataset's judge; abstention | Retrieval and QA reported separately; baselines: lexical-only, lexical + vector, full pipeline, full context where it fits. First retrieval baseline: §6.1 |
| BEAM (long-context) | Same split; latency and footprint at its scale | Confirm licence and format before P4 |
| Others named earlier (MemoryArena, CompactionBench) | Not used until existence, licence and format are confirmed | S4 and S10 cover their intent (prompt compaction is a non-goal) |

External runs record reader and judge models, prompts, seeds and costs, and publish every baseline
next to the full pipeline. No external number is a release gate until the owner sets one. External
datasets keep their own metric definitions (LongMemEval's relevance is binary; the authority-graded
NDCG of §3 is for our suites), and each report says which definition it uses. Long content in
external data is loaded as several memories per text, as [model §3.2](agent-memory-model.md#32-gist-and-detail)
describes, and large corpora may be loaded with `agent import` of a generated stream
([storage §14](agent-memory-storage.md#14-export-and-import)). The LongMemEval adapter design is in
`crates/agent-memory-testkit/fixtures/external/longmemeval.md`.

### 6.1 First external result: LongMemEval-S retrieval baseline

A retrieval-only run (no LLM) of the search layer as designed in round 10, prototyped outside the
engine (`spikes/lme-baseline`): the FTS5 lexical shape, centred binary codes with k' = 1,600 and an
exact rerank, and RRF fusion (k = 60, equal weights; no graph generator and no multipliers, which
would all be 1 here). Data: LongMemEval-S, cleaned release at a pinned revision; one store per
question holding its history's user turns (197-305 rows); the official retrieval protocol and
metric code; 419 scored questions (abstention and assistant-evidence questions skipped, as
officially). `recall_all@k`:

| Row | Turn @5 / @10 | Session, from turns, @5 / @10 | One document per session, @5 / @10 |
| --- | --- | --- | --- |
| **Hybrid, as designed** | **0.637 / 0.773** | **0.706 / 0.842** | **0.871 / 0.945** |
| Hybrid without the frequent-term rule (what the round-11 floor gives at this store size) | 0.663 / 0.811 | 0.785 / 0.874 | 0.890 / 0.947 |
| Vector alone (granite, exact at this size) | 0.549 / 0.721 | 0.671 / 0.821 | 0.821 / 0.912 |
| Lexical alone, as designed | 0.575 / 0.611 | 0.606 / 0.628 | 0.807 / 0.850 |
| FTS5 BM25 over all terms, full ranking | 0.644 / 0.764 | 0.711 / 0.807 | 0.869 / 0.926 |
| Official `flat-bm25`, same data | 0.489 / 0.592 | 0.527 / 0.644 | 0.742 / 0.823 |
| Paper's best retriever, Stella V5 1.5B, **on LongMemEval_M** (Table 9) | 0.660 / 0.784 | | 0.720 / 0.794 |

- **Against published numbers, direction only.** The paper publishes retrieval for M (500 sessions
  per history), not S; the official BM25 scores higher on S than the paper's on M (turn @10 0.592
  against 0.538), so S is easier. The designed hybrid on S (turn @10 0.773) is in the range of the
  paper's best on M (0.784); a like-for-like comparison needs our layer on M or their retrievers on S.
- **Two design bugs found and fixed** ([storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3)):
  the frequent-term rule had no floor, so in a 243-row store "frequent" meant "in more than 5 rows"
  and the lexical list shrank to a median of 8 items (-7.9 points @5 and -3.2 @10 for the hybrid);
  and a term absent from the store counted as non-frequent and emptied the list (5 questions at turn
  level, 160 at session level). Fixed by a 500-row floor and by dropping absent terms; covered by
  unit tests and two S3 queries.
- **Targets for later tuning, not gates**: on multi-session questions the hybrid as designed is below
  vector alone (0.678 against 0.736 session @10; 0.777 without the rule); granite is weaker than FTS5
  BM25 at the top ranks (turn @5 0.549 against 0.644), so the fusion weights `w_L` and `w_V` are
  tuned on S3 and this set together.
- **Data facts**: 211 of the 500 S histories are not in date order in the file, contrary to the
  dataset's description; the adapter sorts by parsed date. The ShareGPT and UltraChat filler
  sessions' own terms must be verified before any number is published.
- **Retrieval through the engine** came next, in phase E2 (§6.2).

### 6.2 LongMemEval-S through the engine (E2)

The same data and protocol as §6.1, run through `Engine::handle` by the bench (one agent per
question, user turns written with `remember` on an admin connection at `person` trust, sessions
sorted by date, the pipeline drained, then `recall {k: 50}` at the question's date): 419 scored
questions, **identical rankings on SQLite and the memory backend**, every metric recomputed by the
spike's Python port (largest difference 1.1e-16). `recall_all@10`, turn / session level (from
turns):

| Row | Turn @10 | Session @10 |
| --- | --- | --- |
| **Engine hybrid, calibrated defaults** (1 / 0.75 / 0.75, `k` 20) | **0.821** | **0.881** |
| Engine hybrid, E1 weights (1 / 1 / 0.8, `k` 60) | 0.807 | 0.874 |
| Engine lexical alone (plain BM25: every store is under the 500-row floor) | 0.764 | 0.811 |
| Engine vector alone | 0.723 | 0.826 |
| Spike: hybrid as designed (§6.1) | 0.773 | 0.842 |
| Official `flat-bm25`, same data | 0.592 | 0.644 |

Causes, traced by ablations:

- **The 500-row floor** accounts for the main gain over the spike's "as designed" row: every store
  (209-313 memories) is below it, so lexical search is plain BM25 (+15.8 points turn @10 for lexical,
  +3.1 for the hybrid); the floorless rule reproduces the spike's row.
- **Tags indexed with the text** (`search_extra`) lengthen every row slightly and shift BM25's length
  normalisation: +0.8 points turn @5 for lexical, -0.2 points turn @10 for the hybrid.
- **The graph generator is empty** on this data: P1a creates entities only from `about` and triples,
  not from chat turns (extraction is P2), so nothing is spotted or spread, and `w_G` cannot be
  measured here.
- **The factors `T`, `C`, `S`, `B` are 1.0 everywhere** (every turn is a current, active `person`
  memory without `valid_to`), and **the binary codes are exact** at these sizes (k' = 1,600 exceeds
  every store).
- **Per question type**, the calibrated weights roughly halve the hybrid's loss against lexical alone
  on single-session-user (-3.1 → -0.9 points of turn NDCG@10) and knowledge-update (-3.5 → -1.8), and
  the hybrid now beats both generators overall and on multi-session questions. **Open tuning item**:
  single-session-preference, the paraphrase-like type where vector leads, loses about 3 points
  against E1's weights on the confirming half (0.505 against 0.535) and stays 9.5 points below vector
  alone; one global setting cannot fix both, and per-type weights are excluded (AM-ADR-76).

Adapter rules learned on the way (`crates/agent-memory-testkit/fixtures/external/longmemeval.md`):
tags are opaque hashes (LongMemEval's session ids contain ground-truth tokens such as `answer_`,
which BM25 would index); questions are asked with the clock at the question's date and no `as_of`,
which would switch the vector generator off (76 questions are dated before their last session: the
clock never goes back, so they see the whole history, as the official protocol ranks it); turns under
8 bytes are refused by `remember`'s minimum (466 references, none of them evidence); ablations use a
bench-only generator switch, since `recall` offers no generator choice, and the grid uses a
bench-only `Engine::set_fusion_config`.

**QA** (E2-2, run on 2026-12-03 with the owner's approval and API key; details and caveats in
[qa_haiku55.md](../crates/agent-memory-testkit/external-results/longmemeval/qa_haiku55.md)): reader and
judge `claude-haiku-5-5` at effort `low`, the official reader template and per-type judge prompts, one
call per question. **Engine hybrid 78.8 %** [75.0, 82.2] overall (n = 500, task-averaged 79.0);
**oracle 90.6 %** (perfect retrieval, same reader); **full context 90.0 %** on a seeded sample of 30.
The gap to the oracle is in multi-session (63.2 vs 82.7), temporal reasoning (79.7 vs 97.0) and
preference questions (56.7 vs 73.3); single-session questions are at or above it. The official judge
is GPT-4o, so these numbers are internal until a GPT-4o re-judge, and the filler-session licence check
still gates publication. On LongMemEval-S a modern long-context reader does as well with the whole
history; the engine's advantage there is cost (about 6k instead of about 180k tokens per question) and
latency. Next levers: P2 extraction (graph spreading returned nothing on this data), time-aware
retrieval, multi-session context, and the preference tuning item. Cost of the run: about $4.

**With `R` and `I` on** (P1b B10, round 21; [results](../crates/agent-memory-testkit/external-results/longmemeval/p1b-b10/results.md)).
The same run with the P1b factors, no paid calls, 419 scored questions on SQLite; "without" ranks
with `I` and `R` switched off by the bench's levers (`ni=1`, `nr=1`):

| Row | Turn R_all@5 | Turn NDCG@10 | Turn R_all@10 | Session NDCG@10 | Session R_all@10 |
| --- | --- | --- | --- | --- | --- |
| Engine hybrid, `R` and `I` on (the P1b default) | 0.680 | 0.735 | 0.821 | 0.745 | 0.881 |
| Engine hybrid, without `R` and `I` | 0.692 | 0.740 | 0.821 | 0.750 | 0.878 |

The factors cost 1.2 points of turn R_all@5 and 0.5 points of NDCG@10 at turn and session level,
within A1b-2's 1 point of NDCG@10. LongMemEval cannot show what they are for: it has no use events,
so `R` reads only how long before the question each turn was written (recency of creation), and its
turns carry no outcomes or feedback, so `I` reads little more than novelty; the evidence for `R` and
`I` is the S8 and S3 P1b traces (§4.1). By question type, `I` and `R` help temporal reasoning (turn
NDCG@10 0.719 against 0.714) and single-session preference (0.573 against 0.567) and cost
knowledge-update (0.775 against 0.794) and multi-session (0.660 against 0.669). The recalibration kept the defaults (§4.2).

## 7. Reporting

`agent-memory-bench run --suite <s> --out report.json` writes machine-readable results and a short
Markdown summary (per metric: value, baseline, delta, gate, pass or fail). CI compares against the
stored main-branch baseline and fails on any gated metric or a regression beyond the suite's
threshold.
