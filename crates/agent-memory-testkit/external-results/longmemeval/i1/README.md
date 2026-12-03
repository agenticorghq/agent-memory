# I1 (answer quality): retrieval and reader-context coverage

No dataset text here. Raw numbers: `coverage_final.json/.md` (base vs chosen ranking, three packings),
`budget_sweep_base.json` (rounds x cap sweep), `ablations.json` (every lever, fit/confirm/all, per type),
`session_packing.json` (lever 6), `s3_*.md` (S3 gates, default and chosen, memory and SQLite),
`qa_batches_manifest.json` / `qa_batches_dry_run.json` (step 7). Tools: `tools/lme_i1_eval.py`,
`tools/lme_i1_pack.py`, `tools/lme_i1_batches.py`. Levers: `--tune name:key=value,...` of the bench
(`cap`, `decay`, `tw`, `to`, `av`, `al`, `nb=N@X`); chosen ranking = `tw=1.5,av=2`.

Metric: fraction of questions whose packed reader context holds all evidence user turns (any/all), 419
retrieval-scored questions, fit 208 / confirm 211 (seed 20261203, stratified by type).

| Packing, ranking | fit all-turns | confirm all-turns | confirm any | mean tokens |
| --- | ---: | ---: | ---: | ---: |
| 10 rounds / 6k, default (baseline) | 82.7 | 79.6 | 93.8 | 5.7k |
| 20 rounds / 11.8k, default ranking | 88.9 | 86.3 | 96.7 | 11.3k |
| 20 rounds / 11.8k, chosen ranking | 89.9 | 86.3 | 97.2 | 11.3k |
| 2 sessions whole + rounds to 16k (S2f), chosen ranking | 94.2 | 91.9 | 98.6 | 16.0k |

Findings: the context budget is the main lever; session diversity (cap, decay) lowers coverage at every
setting (evidence sits in few sessions); the time-window boost and the advice weight are within noise on
coverage (advice raises preference nDCG@10 on fit, 0.629 to 0.68 at x2); neighbour expansion is neutral
or negative; whole-session packing helps multi-session and temporal at 16k but loses to rounds at equal
tokens (at 12k).
