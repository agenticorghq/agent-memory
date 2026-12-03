# E2: LongMemEval-S retrieval through the engine, and the first fusion calibration

Status: 2026-12-03, branch `eval-first-build` on `8ac4c96` plus the uncommitted E2 changes. No LLM
was called. Generated reports next to this file: [results.md](results.md) and
[results.json](results.json) (SQLite, the calibrated defaults), [results_memory.md](results_memory.md)
(memory backend, identical rankings), [results_run1_e1_defaults.md](results_run1_e1_defaults.md)
(first SQLite run with E1's weights as the defaults and the real embedder for every cache miss),
[results_no_tags.md](results_no_tags.md) (the tag ablation), [crosscheck.json](crosscheck.json),
[qa_manifest.json](qa_manifest.json), [qa_dry_run.json](qa_dry_run.json).

**Verdict.** Through `Engine::handle`, the engine reproduces the spike's "frequent-term rule off"
hybrid (turn R_all@10 0.807 vs 0.811, session R_all@10 0.874 vs 0.874 with E1's weights), as the
500-row floor predicts; every engine generator matches its spike counterpart within a point. The
first calibration (E2-3) picks `w_L = 1.0, w_V = 0.75, k = 20`; it improves the confirming half
(macro NDCG@10 0.754 vs 0.744, bootstrap 95 % CI of the gain [+0.002, +0.019]) and every S3 gate
holds on both backends, so by evaluation §4.2's rule it is now the default (`FusionConfig::default`,
with `E1_FUSION` kept as a constant). With it the engine reaches turn R_all@10 **0.821**, NDCG@10
**0.740**, session R_all@10 **0.881**: above every spike row. QA batches from the engine's
ranking are built and the spike's dry run passes.

## 1. Run

| Item | Value |
| --- | --- |
| Data | `xiaowu0162/longmemeval-cleaned` @ `98d7416c`, `longmemeval_s_cleaned.json` 277,383,467 bytes, blake3 `cd766d50…` (the file whose sha256 `d6f21ea9…` the spike pins); pinned check passes |
| Questions | 500; **419 scored** (30 abstention and 51 without a user evidence turn skipped, as officially) |
| Agents | one per question, `lme-s-<question_id>`, created by `agent create` (admin) |
| Writes | every user turn (the official retrieval unit) with `remember` on an admin connection, `content_trust = person`, `kind = event`, `valid_from` = the session date (read as UTC), `meta.session` per session, two tags (session, turn); sessions sorted by parsed date (211 histories are unsorted in the file); the clock at `session date + j s` for the j-th write of a session, never backwards |
| Long turns | 832 turn references over 2,000 bytes (608 unique) split at paragraph, sentence, then word boundaries into memories of at most 2,000 bytes (model §3.2, G1); a turn ranks at its best chunk. 124,637 `remember` calls for 122,416 user turns |
| Refused | 466 turns under 8 bytes (`remember`'s minimum: "hi", "7", "more", ...), `invalid_input`; none is evidence |
| Settle | `PipelineControl::drain` per agent (encode, appraise, link, consolidate); nothing pending |
| Questions asked | clock = `question_date`, `recall {query, k: 50, max_tokens: 8000}`, no `as_of` (it would switch the vector generator off, recall §3.1). 76 questions are dated before their last session: the clock never goes back, so they are asked right after the last write and the whole history is current, as the official protocol ranks it |
| Mapping | each returned memory to its turn through its tag (0 misses), cross-checked against the refs `remember` returned (0 mismatches); first occurrence per turn |
| Metrics | the official `recall_any@k`, `recall_all@k`, `ndcg_any@k`, k = 1, 3, 5, 10, 30, 50, turn level and session level (official turn->session aggregation), ported to Rust; `tools/lme_crosscheck.py` recomputes every value of every condition with the spike's Python port: max difference 1.1e-16 (PASS) |
| Backends | SQLite (FULL commits) and memory: **identical rankings** for every condition and every grid setting |
| Ablations | the bench-only generator switch (`recall`'s input has none): lexical, vector, graph, lexical + vector; the 2 % rule without its floor (`lexical_no_floor`, `hybrid_no_floor`: the spike's "as designed" shape); E1's weights (`hybrid_e1_weights`) |
| Model | granite-embedding-97m-multilingual-r2 on candle (`spikes/embed-candle/models/granite`) behind the caching embedder (§6) |

## 2. Comparison (419 scored questions)

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Engine hybrid, calibrated defaults** (1 / 0.75 / 0.75, k 20) | **0.692** | **0.707** | **0.821** | **0.740** | 0.947 | 0.778 | **0.726** | **0.881** | **0.750** | **0.971** |
| Engine hybrid, E1 weights (1 / 1 / 0.8, k 60) | 0.663 | 0.690 | 0.807 | 0.727 | 0.947 | 0.785 | 0.716 | 0.874 | 0.737 | 0.959 |
| Engine lexical (plain BM25: every store is under the 500-row floor) | 0.652 | 0.690 | 0.764 | 0.722 | 0.928 | 0.716 | 0.702 | 0.811 | 0.728 | 0.933 |
| Engine vector | 0.549 | 0.593 | 0.723 | 0.638 | 0.890 | 0.671 | 0.622 | 0.826 | 0.658 | 0.938 |
| Engine graph | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| Engine hybrid, no floor, E1 weights | 0.625 | 0.666 | 0.776 | 0.701 | 0.931 | 0.702 | 0.680 | 0.845 | 0.714 | 0.957 |
| Engine lexical, no floor | 0.568 | 0.634 | 0.606 | 0.643 | 0.800 | 0.601 | 0.637 | 0.625 | 0.645 | 0.804 |
| Spike: hybrid as designed | 0.637 | 0.672 | 0.773 | 0.704 | 0.931 | 0.706 | 0.684 | 0.842 | 0.717 | 0.955 |
| Spike: hybrid, frequent-term rule off | 0.663 | 0.687 | 0.811 | 0.726 | **0.952** | **0.785** | 0.714 | 0.874 | 0.735 | 0.962 |
| Spike: lexical, full FTS5 BM25 | 0.644 | 0.684 | 0.764 | 0.718 | 0.928 | 0.711 | 0.696 | 0.807 | 0.724 | 0.933 |
| Spike: vector | 0.549 | 0.592 | 0.721 | 0.637 | 0.890 | 0.671 | 0.622 | 0.821 | 0.656 | 0.933 |
| Official flat-bm25 (spike, same data) | 0.489 | 0.531 | 0.592 | 0.564 | 0.804 | 0.527 | 0.540 | 0.644 | 0.572 | 0.833 |

Deeper cut-offs (turn R_all@30 / @50): calibrated 0.931 / 0.952, E1 weights 0.928 / 0.962, spike
rule off 0.926 / 0.962. All k, all levels: [results.json](results.json).

### 2.1 Per question type: session R_all@5 / R_all@10, turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine hybrid, calibrated | 0.984 / 1.000, 0.932 | 1.000 / 1.000, 0.886 | 0.733 / 0.867, 0.567 | 0.587 / 0.769, 0.669 | 0.764 / **0.874**, 0.714 | 0.944 / 0.972, 0.794 |
| Engine hybrid, E1 weights | 0.969 / 1.000, 0.910 | 1.000 / 1.000, 0.886 | 0.800 / 0.833, 0.585 | 0.595 / 0.785, 0.660 | 0.764 / 0.843, 0.696 | 0.958 / 0.972, 0.778 |
| Engine lexical | 0.984 / 0.984, 0.941 | 0.800 / 1.000, 0.749 | 0.600 / 0.667, 0.446 | 0.512 / 0.678, 0.638 | 0.709 / 0.787, 0.703 | 0.875 / 0.972, 0.813 |
| Engine vector | 0.922 / 0.969, 0.825 | 1.000 / 1.000, 0.800 | 0.800 / 0.900, 0.662 | 0.488 / 0.736, 0.584 | 0.583 / 0.756, 0.557 | 0.833 / 0.931, 0.682 |
| Spike: hybrid, rule off | 0.984 / 1.000, 0.911 | 1.000 / 1.000, 0.886 | 0.800 / 0.833, 0.571 | 0.587 / 0.777, 0.658 | 0.764 / 0.850, 0.694 | 0.958 / 0.972, 0.785 |
| Spike: hybrid as designed | 0.969 / 1.000, 0.908 | 0.800 / 1.000, 0.753 | 0.867 / 0.933, 0.641 | 0.504 / 0.678, 0.605 | 0.661 / 0.827, 0.683 | 0.819 / 0.958, 0.749 |
| Official flat-bm25 | 0.828 / 0.859, 0.766 | 0.600 / 0.600, 0.471 | 0.400 / 0.667, 0.339 | 0.289 / 0.421, 0.429 | 0.551 / 0.638, 0.567 | 0.667 / 0.833, 0.706 |

### 2.2 Hybrid against its better single generator (the E1b effect)

Hybrid minus max(lexical, vector), turn NDCG@10 / session R_all@10:

| Type | E1 weights | Calibrated |
| --- | --- | --- |
| all | +0.005 / +0.048 | +0.018 / +0.055 |
| single-session-user | **-0.031** / +0.016 | -0.009 / +0.016 |
| single-session-assistant | +0.086 / 0 | +0.086 / 0 |
| single-session-preference | **-0.077** / -0.067 (vector better) | **-0.095** / -0.033 |
| multi-session | +0.023 / +0.050 | +0.032 / +0.033 |
| temporal-reasoning | -0.007 / +0.055 | +0.011 / +0.087 |
| knowledge-update | **-0.035** / 0 | -0.018 / 0 |

**The E1b effect shows here.** On the types whose questions reuse the user's own words
(single-session-user, knowledge-update) the fused NDCG@10 falls below lexical alone with E1's
weights, as on S3's lexical subset (0.880 vs 0.972). With `k` = 60 the RRF curve is flat (rank 1 is
worth 1/61, rank 10 still 1/70), so an item both generators put in their middle ranks outranks the
lexical generator's first hit when vector misses it, and vector's own head interleaves with
lexical's at equal weight: the weaker generator decides the order of the stronger one's top. The
calibrated weights (less vector, a steeper `k` = 20) halve the loss, and the hybrid now
beats both generators overall and on multi-session (where the spike found vector ahead of its
"as designed" fusion). The cost is single-session-preference, the paraphrase-like type where vector
leads: there the hybrid moves further below vector (-9.5 points NDCG@10). No single global weight
fixes both, which is evaluation §4.2's reason for a macro objective; per-type weights are not
allowed by AM-ADR-76.

## 3. Where the engine differs from the spike, traced

| Difference | Effect | Evidence |
| --- | --- | --- |
| **The 500-row floor** (round 11): every store (197-305 turns, 249 memories on average, at most 313) is below it, so lexical is plain BM25 over all query terms | +15.8 points turn R_all@10 for lexical (0.764 vs 0.606 with the 2 % rule), +3.1 for the hybrid (0.807 vs 0.776), +8.3 session R_all@5 (0.785 vs 0.702) | `lexical_no_floor` and `hybrid_no_floor` reproduce the spike's "as designed" rows (0.606 / 0.611, 0.776 / 0.773) |
| **Absent query terms dropped first** (round 11) | No empty lexical list (0 of 500) | same in both |
| **Tags in `search_extra`** (two tags, 4 tokens per memory, column weight 0.6): every row is 4 tokens longer, which flattens BM25's length normalisation slightly | +0.8 points turn R_all@5 and +0.4 NDCG@10 for lexical; -0.2 points turn R_all@10 for the hybrid | The no-tags ablation: lexical 0.644 / 0.685 / 0.761 / 0.718 = the spike's FTS5 BM25 (0.644 / 0.684 / 0.764 / 0.718); identical top 10 for 218 of 419 questions without tags against 93 with them (top-10 overlap 0.968 vs 0.958) |
| **Query terms unique by stem** (the spike counts `run` and `running` twice), FTS5's tie order (the engine keeps the older row on a tie, the spike the newer), and redaction (emails and phone numbers become `[REDACTED]` before indexing and embedding) | Small permutations inside the lexical list | the residual 3 % top-10 difference without tags |
| **Chunking of long turns** (G1) | Negligible on retrieval: only 1 scored question has an evidence turn over 2,000 bytes | engine vector vs spike exact cosine: top-10 overlap 0.984, identical top 10 for 373 of 419; vector R_all@10 0.723 vs 0.721. The `k` = 50 memories map to 37-50 distinct turns (chunks of one turn), which costs depth at @50 only |
| **Binary codes** | None: `k'` = 32 x 50 = 1,600 exceeds every store, so the code path is exact cosine | engine vector = spike vector to 3 decimals |
| **Graph generator** | Empty on every question: P1a's link stage creates entities only from `about` and triples, and mention spotting in text arrives with appraisal (P1b), so chat turns have no mentions and the query spots no entity. `w_G` is therefore not measurable on LongMemEval | `graph` returns 0 memories for all 500 |
| **Factors T, C, S, B** | None: every memory has trust `person` (1.0), confidence 1.0, status active, no `valid_to`, so the multiplier is 1 everywhere | - |
| **Collapse and dedupe** | None on evidence: 628 duplicate-text turn references within histories are merged at link (`SAME_EVENT`); none is an evidence turn; collapse finds nothing left | data facts |
| **Packing** | None: no response truncated at `max_tokens` 8,000 (gists cut at 400 bytes in the rendered line) | `truncated` = 0 for every call |
| **Fusion weights** | E1's equal weights put the weaker generator's head between the stronger one's results (§2.2); the calibrated weights add 1.4 turn R_all@10 and 1.3 NDCG@10 points overall | §4 |

With E1's weights, the engine's hybrid and the spike's rule-off hybrid differ on session R_all@10
for 2 questions (one each way); with the calibrated weights the engine wins 6 and loses 3.

## 4. Calibration (E2-3, evaluation §4.2, AM-ADR-76)

| Item | Value |
| --- | --- |
| Grid | `w_L`, `w_V`, `w_G` in {0.5, 0.75, 1, 1.5, 2}, `k` in {20, 60}: 250 settings, plus E1's weights (`w_G` 0.8 is not a grid value) as the baseline; the full grid ran (125,500 recalls per backend, 13 ms p50 on SQLite) |
| Objective | macro average over the six question types of the official turn-level `ndcg_any@10` (session level reported next to it) |
| Split | seed 20261203, **stratified by question type** (fit 208, confirm 211; every type in both halves). The plain seeded half put all five scored single-session-assistant questions in the confirming half; its result is reported below |
| Ties | `w_G` cannot be told apart on LongMemEval (G is empty), so ten settings tie at the top; ties go to the setting closest to the defaults (the ratio `w_G / w_L`, then each value) |
| Best on the fit half | **`w_L = 1.0`, `w_V = 0.75`, `w_G = 0.75`, `k = 20`** |
| Fit half | 0.758 vs E1's 0.751 (E1 ranks 151 of 251); session-level macro 0.766 vs 0.758 |
| Confirming half | **0.754 vs 0.744**; paired bootstrap (2,000 resamples within type) 95 % CI of the gain [+0.002, +0.019], P(gain <= 0) = 0.011; session-level macro 0.762 vs 0.752 |
| Plain seeded half | the same best setting; fit 0.751 vs 0.733, confirm 0.747 vs 0.746 (CI [-0.009, +0.010]: improves, within noise) |
| All 419 | turn NDCG@10 0.740 vs 0.727; turn R_all@10 0.821 vs 0.807; session R_all@10 0.881 vs 0.874; session R_all@5 0.778 vs 0.785 (-0.7) |

Per type, confirming half, turn NDCG@10 (calibrated vs E1): knowledge-update 0.804 vs 0.777,
multi-session 0.665 vs 0.646, single-session-user 0.875 vs 0.846, temporal 0.674 vs 0.662,
single-session-assistant 1.000 vs 1.000, single-session-preference **0.505 vs 0.535**. Within 2 points
of the better single generator (reported, not a gate): on the confirming half preference (0.505 vs
vector 0.635) and single-session-user (0.875 vs lexical 0.916) are not; on the fit half preference,
knowledge-update and single-session-assistant are not.

The grid's shape (both halves, by `w_V / w_L` and `k`): the macro objective peaks at
`w_V / w_L` 0.67-0.75 with `k` = 20; the all-question turn NDCG@10 alone would prefer much less vector
(0.25 at `k` = 60: 0.747), and session R_all@10 alone more (>= 1 at `k` = 20: 0.883). The type macro
sits between them.

**S3 with the calibrated weights (the confirming trace, both backends identical):**

| | Paraphrase gain (gate >= 0.10) | Frequent-term shape (>= -0.01) | lx17, lx18 | Rule recall | NDCG@10 entity / lexical / multilingual / paraphrase / "said" | S3 macro |
| --- | --- | --- | --- | --- | --- | --- |
| E1 weights | 0.335 pass | 0.000 pass | 1.0 pass | 1.0 pass | 0.967 / 0.880 / 0.714 / 0.350 / 0.830 | 0.748 |
| Calibrated | **0.352 pass** | 0.000 pass | 1.0 pass | 1.0 pass | 0.966 / 0.887 / 0.723 / 0.340 / 0.830 | 0.749 |

Every S3 gate holds on memory and SQLite, no subset moves by more than 1 point, and the whole bench
(`run --suite all`) gives the same gate table as with E1's weights (rule recall, leakage, conflicts,
honesty, completeness, S11 precision all pass). Within 2 points of the better single generator: only
the entity subset (as with E1's weights); lexical (-8.5), multilingual (-5.7), paraphrase (-17.0)
and "said" (-6.0) are reported. One step fails in both runs, unrelated to fusion:
`s10_boundaries_p1a:33` (`list` total), S10 is not in the P1a exit.

**Recommendation and what changed.** The confirming half improves and every S3 gate holds on both
backends, so the rule says change: `FusionConfig::default()` is now `w_L = 1.0, w_V = 0.75,
w_G = 0.75, k = 20`, with a comment citing this run; E1's weights stay available as
`rank::E1_FUSION`. Caveats for the architect: the gain is about 1 point and comes from the fusion
shape (`w_V / w_L` and `k`), not from `w_G`, which LongMemEval cannot see (keep it at E1's ratio
until the full S3 corpus or P1b's mention spotting gives G something to retrieve here); it trades
-3 points NDCG@10 on preference questions and -0.7 points session R_all@5 overall for gains
elsewhere; and recall §3.2 still states 1.0 / 1.0 / 0.8, `k` = 60, so the spec needs the new values
(or the owner keeps E1's and the code reverts to `E1_FUSION`).

## 5. Performance (informational; 4 workers on a 4-vCPU VM, one agent store per worker)

| | SQLite (FULL commits) | Memory |
| --- | --- | --- |
| Ingest per agent (about 250 `remember`) | p50 448 ms, p95 556 ms (533 `remember`/s per worker) | p50 7.2 ms, p95 9.3 ms |
| Settle per agent, all embeddings cached | p50 249 ms, p95 309 ms | p50 7.8 ms, p95 10.0 ms |
| Settle per agent, cache misses embedded (run 1) | p50 1,581 ms, p95 10,784 ms (p50 130 ms for the 103 agents without a long turn): the real embedder on 2,162 chunk texts of ~450 tokens dominates | - |
| `recall`, first call of a store (builds the code index) | p50 20.4 ms, p95 29.7 ms | p50 6.0 ms, p95 7.8 ms |
| `recall` hybrid, warm | p50 13.2 ms, p95 20.1 ms | p50 1.24 ms, p95 1.63 ms |
| `recall` lexical / vector only, warm | p50 11.2 / 6.4 ms, p95 18.5 / 8.2 ms | p50 0.90 / 0.87 ms |
| Grid recalls (125,500) | p50 12.8 ms, p95 19.9 ms | p50 1.2 ms, p95 1.7 ms |
| Whole run (500 agents, 8 conditions + 251 grid settings) | 546 s (747 s in run 1 with the misses embedded) | 63 s |

Store sizes 209-313 memories (mean 249) for 197-305 user turns. Peak RSS about 1.4 GB (the dataset is parsed once, then
only user turns are kept; the embedding table is 153 MB). SQLite stores: 2.7 GB for the 500 (about 5.5 MB each), kept under the output directory.

## 6. The embedding cache

`longmemeval::cache::CachingEmbedder` looks each text up by blake3 (with the purpose's prefix,
empty for granite) in the spike's merged vectors (`data/work/{turns,queries}.jsonl` with
`data/emb/{turns,queries}.f32`: 99,553 rows) and falls back to the real granite embedder,
memoizing misses (saved as `embedding_misses.{jsonl,f32}` and loadable with `--extra-emb`).
**Parity was checked first**: 313 samples (every 499th turn, the 64 longest turns within 2,000
bytes, every 10th question) embedded by candle against the table: min cosine 0.99999999999935,
so the vectors are the same and nothing was mixed (the run stops below 0.9999).

| Purpose | Lookups | Table hits | Hit rate | Memo hits | Embedded |
| --- | ---: | ---: | ---: | ---: | ---: |
| Documents | 124,171 | 121,072 | **97.5 %** | 937 | 2,162 (chunks of long turns, and redacted turns) |
| Queries | 500 | 500 | 100 % | 0 | 0 |

## 7. QA preparation (no LLM called)

`tools/lme_qa_prep.py` runs the spike's own `make_batches.py` on the engine's `hybrid` ranking
(calibrated defaults) and the spike's `validate_pipeline.py` dry run; the spike is only read (the
dry run's scratch directory is redirected under the output directory). Batches, answers and the
dry-run files contain dataset text and stay outside the repository (`/home/user/lme-e2/qa/`).

| Item | Value |
| --- | --- |
| Hybrid batches | 20 files (`hybrid_01`-`hybrid_20`), 500 prompts, official reader template (CoT, JSON history), top 10 rounds under a 6,000-token cap |
| Tokens (chars / 4) | **2.82M input** (median 5,972, max 6,172 per prompt; 121k-148k per file); output planning 175k (max 400k) |
| Cost estimate (spike's Haiku 5.5 assumption, one call per question) | **$0.37** for hybrid; with oracle (3.51M) and fullctx_sample (3.88M, unchanged from the spike) and one judge pass (0.54M): 10.2M input tokens, about **$2.84** |
| Sub-agent harness estimate | 36.2M input tokens with one reader sub-agent per question (139M with one per batch file), before caching |
| Rounds | mean 9.52; 342 questions with 10; 185 with one cut round |
| Evidence in the prompts (419 scored) | any evidence turn 94.8 %, all evidence turns 81.2 %, all evidence sessions 83.1 % (spike's hybrid: 93.1 / 75.9 / 77.8) |
| Dry run | **PASS**, 0 failures: templates equal the official source, 42 files and 1,030 prompts parse back into verbatim dataset turns, 4 negative controls caught, the synthetic reader / judge / score run reproduces 250/500, 250/500, 14/30 and kappa 0.714557 |

## 8. Quality bar

`cargo build --workspace`, `cargo test --workspace --all-features` with the model required
(`AGENT_MEMORY_REQUIRE_MODEL=1`: 116 tests, 0 failed, the engineering tests and the S3 vector gate
included), `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo fmt --check`,
`fixtures/tools/validate.py` (all pass) and `agent-memory-codegen check` (exit 0): all clean.

## 9. SPEC notes (also as `// SPEC:` in the code)

1. **Tags leak labels.** longmemeval.md §2.1 tags `lme:s:<session_id>` and `lme:t:<session_id>_<turn>`,
   but tags are indexed lexically (`search_extra`), and LongMemEval's session ids carry the ground
   truth (`answer_…` for evidence sessions, `…_abs_…`); `lme:` would also add the tokens `s` and `t`,
   which "what's" and "don't" match. The adapter tags `lmes:<16 letters>` / `lmet:<16 letters>` (a
   hash of the session id, and of the session id and turn index; letters only, so the redactor's
   phone rule cannot touch them) and keeps the tag-to-turn map itself; `meta.session` uses the same
   hash. Even neutral tags shift BM25 slightly (§3).
2. **`as_of` and the question date.** longmemeval.md §2.3 asks at `question_date` without `as_of`;
   recall §3.1 turns V off with `as_of`, so the clock is set to the question date and recall reads
   the current state. 76 S questions are dated before their last session; the clock never goes
   back, so they are asked after the last write (the official protocol ranks the whole history).
3. **The calibration objective's NDCG@10** is read as the official turn-level `ndcg_any@10` for
   LongMemEval (the turn is the retrieval unit, as the memory is in S3); session level is reported.
4. **The split** is stratified by question type (evaluation §4.2 says "a seeded half"); the plain
   half left one type out of the fit half. Both give the same setting.
5. **Ties between grid settings** other than the defaults are broken toward the defaults (ratio
   `w_G / w_L`, then each value); evaluation §4.2 only says that a tie keeps the defaults. On
   LongMemEval `w_G` always ties (G is empty).
6. **Turns under 8 bytes** cannot be written (`remember`'s minimum); 466 references, no evidence. The
   official corpus keeps them; they count as never retrieved.
7. **Ablations** use the bench-only generator switch: `RecallInput` has no generator choice.
8. **Fusion weights** were already `EngineConfig.fusion`; E2 adds the bench-only
   `Engine::set_fusion_config` override (as `set_lexical_config`) so one engine sweeps the grid, makes
   the graph-seeding fusion use the configured `k`, and adds `RunOptions.fusion` and
   `run --fusion wL,wV,wG,k` for the S3 check. The new defaults differ from recall §3.2's text.

## 10. Reproduce

```sh
export AGENT_MEMORY_MODEL_DIR=spikes/embed-candle/models/granite
cargo build --release -p agent-memory-bench
target/release/agent-memory-bench longmemeval --data spikes/lme-baseline/data --backend sqlite \
    --out /home/user/lme-e2/sqlite2 --workers 4 --embed-threads 4 --grid \
    [--extra-emb /home/user/lme-e2/sqlite/embedding_misses]          # 9 min; 12.5 min embedding the misses
target/release/agent-memory-bench longmemeval ... --backend memory ...   # 1 min
target/release/agent-memory-bench longmemeval ... --backend memory --no-tags   # the tag ablation
spikes/lme-baseline/.venv/bin/python -I crates/agent-memory-testkit/tools/lme_crosscheck.py \
    spikes/lme-baseline /home/user/lme-e2/sqlite2                      # CROSSCHECK PASSED
spikes/lme-baseline/.venv/bin/python -I crates/agent-memory-testkit/tools/lme_qa_prep.py \
    spikes/lme-baseline /home/user/lme-e2/sqlite2/rankings_hybrid_turn.jsonl /home/user/lme-e2/qa
target/release/agent-memory-bench run --suite S3 --backend sqlite --out s3.json [--fusion 1,1,0.8,60]
```
