# Round 46: a bigger reader budget, and question facets tried (LongMemEval-S, free metrics)

No paid run and no dataset text here. Run of 2026-12-11 on the cloud VM (4 vCPU), memory backend, real
embedder, the best cross-encoder reading 30 deep (`--tune b30:rr=30`), aside keys off (to halve the run
time; round 31 measured +0.5 points of evidence in context with them), `k = 100`. 419 retrieval-scored
questions. `results.md` is the bench's report (the fw* rows are the facet conditions below);
`coverage_budgets.md` is `tools/lme_i1_eval.py` on the `b30` ranking.

## Evidence in the reader context by budget (all evidence turns inside the packed context, both halves)

| packing | tokens | ALL | multi-session | temporal | preference |
| --- | ---: | ---: | ---: | ---: | ---: |
| 10 rounds | 6k | 86.6 % | 77.7 | 83.5 | 76.7 |
| 2 sessions + rounds | 12k | 92.6 % | 86.0 | 90.6 | 93.3 |
| 2 sessions + rounds | 16k | 94.7 % | 90.9 | 92.1 | 96.7 |
| 3 sessions + rounds | 20k | 95.2 % | 90.9 | 92.9 | 100.0 |
| **4 sessions + rounds** | **30k** | **96.9 %** | **93.4** | **96.1** | **100.0** |
| 60 rounds | 30k | 95.0 % | 91.7 | 93.7 | 90.0 |

All evidence turns rank within the top 100 for 98.1 % of the questions (top 30: 93.3 %), so past 12k the
budget, not the ranking, decides most of what is missing. `recall` therefore accepts up to 32,000 tokens
and 200 memories (AM-ADR-130).

## Question facets: tried and dropped

Sub-queries searched on their own and fused at `fw` times the lexical weight: an aggregate's topic ("how
many model kits have I worked on or bought?" → "model kits worked on or bought") and each option of a
choice ("…, Tom or Alex?"). `fs=1` also put each session's best memory ahead of any session's second.

| condition | all evidence @10 / @20 / @50 | multi-session @20 | temporal @20 |
| --- | ---: | ---: | ---: |
| b30 (reference) | 87.4 / 93.1 / 95.0 | 88.4 | 91.3 |
| fw = 0.5 | 86.6 / 91.9 / 95.0 | 84.3 | 91.3 |
| fw = 1 | 86.9 / 91.9 / 95.0 | 84.3 | 91.3 |
| fw = 0.5, fs = 1 | 76.1 / 78.5 / 93.6 | 58.7 | 79.5 |

The topic's words pull in other memories that share the category word without being an instance; the
choices' options were already found by the whole question; one memory per session first pushes the
second evidence turn of a session down. None ships.

Reproduce: the round-28 recipe with `--k 100 --no-aside-keys --tune b30:rr=30`, then
`lme_i1_eval.py ... --budget 10:6000 --budget S2f:12000 --budget S2f:16000 --budget S3f:20000
--budget S4f:30000 --budget 60:30000 b30=<rankings_b30_turn.jsonl>` (the split from `../results.json`,
`calibration.split.fit_ids` / `confirm_ids`).

## Reader run: Haiku on a 118-question sample (2026-12-11)

A fixed, type-stratified sample of 118 confirm-half questions (`qa_sample_ids.json`, seed 20261211).
Claude Haiku 5.5 sub-agents read each packed context (official chain-of-note prompt, one question per
agent) and Haiku sub-agents graded each answer with the official per-type `get_anscheck_prompt`
templates. The grader is not the official GPT-4o judge, so compare the two budgets with each other,
not with published numbers.

| question type | n | 12k (S2f:12000) | 30k (S4f:30000) |
| --- | ---: | ---: | ---: |
| knowledge-update | 18 | 18 | 17 |
| multi-session | 32 | 26 | 26 |
| single-session-assistant | 14 | 14 | 14 |
| single-session-preference | 7 | 5 | 6 |
| single-session-user | 16 | 16 | 16 |
| temporal-reasoning | 31 | 28 | 29 |
| **all** | **118** | **107 (90.7 %)** | **108 (91.5 %)** |

30k fixed 4 answers and broke 3: within noise on 118 questions. Of the 10 misses at 30k, 6 are
counting or summing across sessions (the evidence was in context; the reader miscounted, double counted
or kept a superseded item), 2 are date arithmetic, 1 is a knowledge update read as "stated count plus
additions", 1 is a preference answer that ignored the user's field. So at Haiku, more context no longer
helps; the next gains are aggregation (a deduplicated per-topic list) and computed dates, not budget.
For reference, Haiku with perfect retrieval scored 90.6 % in the 2026-12-03 runs (full half, other grader).

## Reader hints and a stronger reader (2026-12-11, same sample, same Haiku grader)

| condition | correct of 118 | multi-session (32) | preference (7) | temporal (31) |
| --- | ---: | ---: | ---: | ---: |
| Haiku, 12k (baseline above) | 107 (90.7 %) | 26 | 5 | 28 |
| Haiku, 12k + relative dates + counting note | 106 (89.8 %) | 26 | 5 | 28 |
| **Sonnet 5.5, 12k** (same packed contexts) | **113 (95.8 %)** | 30 | 7 | 28 |

Relative dates on each session header ("(16 days before the current date)") and a note before the
question ("list every distinct instance once, drop what was cancelled or replaced, use the latest
value, then count") changed nothing: Haiku missed almost exactly the same questions, so its misses are
reasoning, not presentation. Sonnet on the identical 12k contexts fixed 6 of Haiku's 11 misses and
broke none. The 5 left: 3 temporal (date arithmetic over two events) and 2 multi-session counts
(one where the evidence names a subscription the user only discussed). Retrieval at 12k carries
95 %+ with a strong reader; the reader model is now the lever. Sample of 118: about ±4 points at 95 %
confidence, and the grader is Haiku, not GPT-4o, so this is not a leaderboard number.
