# Round 25 on LongMemEval-S: retrieval, free metrics only

No paid call and no dataset text here. Run on 2026-12-08, memory backend, real embedder (granite,
candle) with the spike's onnxruntime table for turns and queries, 419 retrieval-scored questions.
`results_main.md` is main at 0f62dbe; `results_pr.md` is PR 1 (round 25) with the conditions
`hybrid` (the new defaults: `I` boost-only and gated, advice weight x2), `base` (`av=1,ni=1`, which
reproduces main exactly), `noI` (`ni=1`) and `best` (`tw=1.5,av=2`); `results_pr_noR.md` adds
`nr=1`. `coverage.md` is `tools/lme_i1_eval.py` (evidence in the packed reader context) for main's
and PR 1's default rankings.

| All 419 | Turn R_all@5 | Turn NDCG@10 | Turn R_all@10 | Session R_all@5 | Session NDCG@10 |
| --- | ---: | ---: | ---: | ---: | ---: |
| main defaults | 0.687 | 0.732 | 0.823 | 0.792 | 0.742 |
| **PR 1 defaults** | **0.699** | **0.736** | **0.826** | **0.802** | **0.745** |
| PR 1 without `I` (`ni=1`) | 0.699 | 0.736 | 0.826 | 0.802 | 0.745 |
| PR 1 without `R` (`nr=1`) | 0.702 | 0.744 | 0.823 | 0.783 | 0.754 |

- PR 1's base condition equals main to the third decimal: the comparison is like for like.
- The gain is the advice weight: preference turn NDCG@10 0.573 to 0.627, session R_all@5 0.733 to
  0.867; no other type changes.
- `I` changes nothing here (no outcomes or feedback in LongMemEval): the round-24 loss is gone by
  construction.
- `R` (recency of creation here) still costs 0.8 points of turn NDCG@10 (knowledge-update 0.775 against
  0.794) but helps session R_all@5 (0.802 against 0.783): the next candidate for the near-tie gate.
- Evidence of all turns in the packed context (10 rounds, 6k tokens): 80.7 % to 81.2 % (preference
  70.0 to 76.7); at 20 rounds and 11.8k tokens equal (87.6 %).

Reproduce: `spikes/lme-baseline/download.sh`, `prep.py`, embed turns and queries with `py/embed.py`
(the spike README), then `agent-memory-bench longmemeval --data spikes/lme-baseline/data --backend
memory --out <dir> --workers 4 --embed-threads 4 --tune base:av=1,ni=1 --tune noI:ni=1 --tune noR:nr=1`
with `AGENT_MEMORY_MODEL_DIR` set to the absolute model directory.
