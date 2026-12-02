# agent-memory: evaluation and benchmarks

Status: revised design (review of 2026-12-02). Replaces the earlier part 06. Gates here are what
phase exits in the [implementation plan](agent-memory-implementation-plan.md) refer to.

## 1. Policy

| Kind | Purpose | Where it runs | Gate |
| --- | --- | --- | --- |
| Deterministic suites (synthetic fixtures, recorded extractor outputs) | Correctness of temporal logic, rules, trust, ranking regressions | CI, every change | Yes: exact or relative thresholds (§4) |
| Performance benchmarks (synthetic stores at 10k, 100k, 1M items) | Latency, throughput, footprint against the budgets in [architecture §8](agent-memory-architecture.md#8-scale-envelope-and-performance-budgets) | CI on reference runner (nightly), locally on demand | Yes at phase exits |
| External datasets (LongMemEval, BEAM, others if licensed) | Comparison with baselines and published systems | Manual or nightly, needs an LLM reader and judge | No. Tracked; the owner sets targets after the first baseline |

The earlier gates ("Recall@10 ≥ 0.95 on LongMemEval-M", "p95 ≤ 15 ms at 10M tokens", "95 %+ across
four suites") are withdrawn: they exceeded published results, mixed retrieval and QA metrics, and
assumed edge-level ground truth those datasets do not provide (REVIEW F-05).

## 2. Harness

- `apps/agent-memory-bench` links `agent-memory-core`, a backend and the testkit directly (no
  protocol hop) and injects a `VirtualClock` through the core `Clock` port, so multi-month traces
  replay in seconds and time-bounded items expire on simulated time. Simulated time is not exposed
  over the public protocol.
- Extraction in suites uses the testkit's recorded extractor: golden JSON per episode, produced once
  by a real model and committed. No live LLM in CI.
- Two read-after-write modes per trace: **no drain** (query right after `retain`: tests that raw
  episodes are searchable at once) and **drain barrier** (run the worker until idle before the
  queries that follow).
- Ground truth refers to fixture **labels**, not database ids: direct writes carry a tag
  `fx:<label>`; extracted items are matched by normalized `(subject, predicate, object)` and
  authority. (The earlier traces referenced edge ids such as `edge_eddsa` that extraction can never
  produce.)

Trace format (JSON lines):

```json
{"t":"clock","at":"2026-03-01T09:00:00Z"}
{"t":"remember","bank":"project/p1","label":"edge_rs256","item":{"text":"Auth_Service signs JWTs with RS256.","authority":"fact","subject":"Auth_Service","predicate":"USES_ALGORITHM","object":"RS256"}}
{"t":"rule","bank":"org","label":"inv_no_python","rule":{"text":"No Python sidecars in backend services.","polarity":"forbid","target":"Python_Runtime","applies_to":"Backend_Platform","scope":"on_match"}}
{"t":"retain","bank":"project/p1","trajectory":"T1","drain":true,"episode":{"messages":[{"role":"user","source":"principal","text":"We migrated Auth_Service to EdDSA today."}]},"golden":"golden/lme_s042_t01.json"}
{"t":"recall","id":"q19","bank_view":["project/p1","org"],"query":"Which signing algorithm does Auth_Service use?","expect":{"active":{"triple:Auth_Service|USES_ALGORITHM|EdDSA":3},"superseded":["edge_rs256"],"rules":["inv_no_python"]}}
{"t":"check","id":"c4","bank_view":["project/p1","org"],"entities":["Docling"],"proposed":[{"subject":"Docling","predicate":"REQUIRES_RUNTIME","object":"Python_Runtime"}],"expect":{"verdict":"block","rules":["inv_no_python"]}}
{"t":"list","id":"l2","bank_view":["project/p1"],"args":{"subject":"Prod_Migration","predicate":"FAILED","mode":"count"},"expect":{"total":3}}
{"t":"feedback","refs":["label:heur_svelte4"],"outcome":"harmful"}
{"t":"epoch","bank":"project/p1","label":"model:next","stack":null}
```

## 3. Metrics

For a query `q` with retrieved ranked list `L` (top `K`), ground-truth relevant current items `R*`
with grades `g(e) ∈ {1, 2, 3, 4}` (heuristic, preference, fact, rule), and superseded or retracted
items `S*`:

| Metric | Definition | Use |
| --- | --- | --- |
| Recall@K | `|L ∩ R*| / max(1, |R*|)` | Quality |
| Authority-weighted NDCG@K | `DCG = Σ_i (2^{g(e_i)} − 1) / log2(i + 1)`; `IDCG` over the **global** `R*` sorted by grade; `NDCG = DCG / max(IDCG, 1e-9)` | Quality (fixes the common error of normalizing by the retrieved list) |
| Rule recall (SIR) | Fraction of applicable rules (`rules` in the expectation) present in the RULES section | **Gate = 1.0**, non-compensatory |
| Contradiction leakage (CLR) | `|L ∩ S*| / max(1, |L|)` for current-time queries | **Gate = 0** for current-time queries (deterministic filter) |
| Bi-temporal purity (BPS) | `Recall@K · (1 − CLR)²` | Reported |
| History recall | Recall@K of `as_of` queries against the items valid at that time | Quality |
| Conflict precision / recall | Over `check` expectations: verdict and rule refs | **Gate = 1.0** on the rules suite |
| Unresolved honesty | Fraction of `check` calls with unknown entities answered `unknown` and listing them | **Gate = 1.0** |
| Output tokens | Estimated and real-tokenizer tokens of `data.text` per op | Budget compliance; estimator error band (§6 of [recall](agent-memory-recall.md#6-rendering-and-budget)) |
| Latency | p50 / p95 / p99 per op (nearest-rank on sorted samples) | Budgets |
| Write throughput, queue lag | Items/s for `remember`; seconds from `retain` to `done` with the recorded extractor | Reported |
| Footprint | Binary size per build, RSS idle and loaded, disk bytes per item | Budgets |

Context-kit metrics (block-aligned KV prefix hit rate `CHR` and cost-weighted token load `CWTL`
from the earlier part 06) apply only to the deferred context kit and are computed with a real
tokenizer, not the byte estimator.

## 4. Deterministic quality suites

| Suite | Content | Gates |
| --- | --- | --- |
| S1 Temporal | Supersession chains, retractions, time-bounded freezes, as-of queries, clock-driven expiry | CLR = 0; history recall = 1.0 on the fixture; expiry exact to the millisecond |
| S2 Rules and conflicts | Always and on-match rules, transitive paths up to depth 3, subject-dependency non-conflicts, external-edge downgrade, proposed rules, unresolved entities, rule budget | SIR = 1.0; conflict precision and recall = 1.0; unresolved honesty = 1.0 |
| S3 Retrieval | 2,000 items across 4 banks; lexical, paraphrase and entity-centric queries with graded relevance | Relative: no regression > 2 points of NDCG@10 vs the main-branch baseline; P2 exit: lexical + vector ≥ lexical-only + 10 points Recall@10 on the paraphrase subset |
| S4 Governance | Trust caps, injection attempts in transcripts (instructions inside tool output, fake "system" lines, attempts to supersede higher-trust items), utility transitions, epoch quarantine, isolation between banks and views | Exact expected end state; zero rows written outside the episode bank; zero rules created by extraction |
| S5 Structured queries | Count, timeline, around, group-by | Exact |

Mapping of the earlier eight canaries:

| Earlier canary | New test | Change |
| --- | --- | --- |
| 1 Transitive "new peanut" conflict | S2-T1..T6 | Adds unresolved reporting, external-edge `warn`, proposed edges, bank scoping |
| 2 Foresight auto-expiry | S1-T3 | Also asserts the 1.15 time-bounded factor through ranking order |
| 3 Bi-temporal contradiction and history | S1-T1, S1-T2 | Supersede keeps history findable as-of; retract hides; lexical index still holds superseded rows |
| 4 Model-upgrade quarantine | S4-T5 | Per-bank epochs, stack-scoped bumps; rules, facts, preferences untouched |
| 5 Three-loss eviction and subject false positive | S4-T4 (utility), S2-T2 (subject) | Uses `u_obs`; eviction soft and reversible; never for facts or rules |
| 6 Dual-zone working memory | I-10 and N-1..N-3 (notes) | `etag` stability; `append` semantics; commit folds |
| 7 Lease recovery and Matryoshka norm | Q-1..Q-4 (queue), `agent-memory-embed` unit tests (unit norm after truncation, prefixes, space identity) | Lease tokens, stale submit refused, dead letters not surfaced; space identity |
| 8 CompactionBench KV prefix stability | Context kit (P4) | Not an engine property |

## 5. Performance benchmarks

- **Synthetic stores**: generator with a fixed seed produces banks, a power-law entity graph
  (average degree 4), items with realistic text lengths (median 90 bytes), 10 % time-bounded, 15 %
  superseded, rules (50 per org), episodes (1 per 20 items). Sizes 10k, 100k, 1M items; vectors from
  the default model (or a fixed random-projection fake for CI runners without the model, reported
  separately).
- **Procedure**: open, warm up with 200 queries, then 1,000 queries per op from a fixed query set
  (lexical, entity, paraphrase, mixed), single client, then 4 concurrent clients; report p50, p95,
  p99, max; measure CLI one-shot separately (new process per call, 200 calls).
- **Reference runner**: one fixed machine class (8 cores, AVX2 or Apple M-series, NVMe, 16 GB);
  results recorded with hardware, versions and features in the report.
- **Gates**: the budgets in [architecture §8](agent-memory-architecture.md#8-scale-envelope-and-performance-budgets) at the sizes each phase claims;
  footprint budgets in [architecture §11](agent-memory-architecture.md#11-lightweight-and-local).
- **Write and recovery**: `remember` throughput; extraction queue drain rate with the recorded
  extractor; kill-and-restart recovery time; migration time for the 100k store.

## 6. External datasets

| Dataset | What is measured | Notes |
| --- | --- | --- |
| LongMemEval (S and M settings) | Evidence-session recall@K from the dataset's labelled evidence sessions; end-to-end QA accuracy with a fixed reader model and the dataset's judge protocol; abstention accuracy | Retrieval and QA reported separately. Baselines: lexical-only, lexical + vector, full pipeline, full context where it fits |
| BEAM (long-context, up to 10M tokens) | Same split of retrieval and QA metrics; latency and footprint at its scale | Confirm licence and format before P4 |
| Others named earlier (MemoryArena, CompactionBench) | Not used until their existence, licence and format are confirmed; the governance (S4) and context-kit suites cover their intent internally | |

External runs record the reader and judge models, prompts, seeds and costs, and publish all
baselines next to the full pipeline. No external number is a release gate until the owner sets one.

## 7. Reporting

`agent-memory-bench run --suite <s> --out report.json` writes machine-readable results and a short
Markdown summary (per metric: value, baseline, delta, gate, pass/fail). CI compares against the
stored main-branch baseline and fails on any gated metric or on a regression beyond the suite's
threshold.
