# Round 31: the best cross-encoder reads 30 deep, aside keys, recency under rerank (LongMemEval-S, free metrics)

No paid run: retrieval and reader-context coverage only. 419 scored questions; fit and confirm halves
of the fixed split (seed 20261203). "Evidence in context" = every evidence turn inside the reader
context the QA prompt builder packs (20 rounds, 11.8k tokens, or 10 rounds, 6k).

## Depth of the best model (`results_depth.md`, `coverage_depth.md`)

`--rerank <TinyBERT-L2> --rerank-best <MiniLM-L6> --tune bN:rr=N` (the best model runs: bench deadline 10 s).

| Condition | turn NDCG@10 | session R_all@10 | evidence in 11.8k context | in 6k |
| --- | ---: | ---: | ---: | ---: |
| hybrid, no rerank | 0.736 | 0.883 | 87.6 % | 81.1 % |
| best, top 20 | 0.825 | 0.895 | 88.3 % | 85.2 % |
| **best, top 30** | **0.828** | **0.928** | **92.6 %** | **86.6 %** |
| best, top 50 | 0.826 | 0.936 | 93.3 % | 86.6 % |
| best, top 30, without `R` | 0.828 | 0.924 | 92.1 % | 86.2 % |

Top 30 takes most of the gain of 50 at 60 % of its cost; it is the best model's default
(`recall.rerank_best_top`). **Recency (`R`) no longer costs anything:** round 25 measured 0.8 NDCG
points on knowledge-update without a reranker; with it, knowledge-update is 0.897 with and without `R`,
and removing `R` loses 0.5 points of evidence in context. No gate is needed.

## Aside keys (`results_aside.md`, `coverage_aside.md`)

The same engine with aside keys on (the 69,336 aside texts embedded once, `--extra-emb`):

| Condition | turn NDCG@10 (fit / confirm) | evidence in 11.8k context | evidence in top 50 |
| --- | ---: | ---: | ---: |
| hybrid, no aside | 0.736 (0.762 / 0.710) | 87.6 % | 95.0 % |
| hybrid, aside | **0.753** (0.774 / 0.733) | **89.5 %** | 95.5 % |
| best top 30, no aside | 0.828 (0.832 / 0.822) | 92.6 % | |
| best top 30, aside | 0.828 (0.834 / 0.822) | **93.1 %** (94.2 / 91.9) | |
| best top 50, aside | 0.827 | 93.8 % | |

Aside keys help most where no cross-encoder runs (the fast path and recalls without a reranker). Cost:
about 0.7 extra vectors per memory here (the share of user turns with two sentences or more), so 70 %
more vector rows and encode work; `EngineConfig.aside_keys` switches them.

Why: in the 21 questions whose evidence was outside the fused top 50, the evidence was a fact said in
passing in a message about something else ("by the way, an ENT specialist diagnosed my sinusitis").
Word keys per sentence (BM25 over sentences, fused) gained nothing (95.0 % to 95.2 % in the top 50);
meaning keys did.

Reproduce: the round-28 recipe plus `--rerank-best <dir>`, `--tune b30:rr=30`, and for aside keys the
aside texts embedded with `py/embed.py` and passed as `--extra-emb` (the bench otherwise embeds them
live with candle).
