# I1 QA confirmation with GPT-4o (reader and judge)

Run of 2026-12-03 on the **confirm half** (252 questions: 211 retrieval-scored, 15 abstention, 26 whose
evidence is not in a user turn), seed 20261203. Reader and judge `gpt-4o-2024-08-06` with the
official LongMemEval reader template and `evaluate_qa.py` judge (temperature 0). 95 % Wilson
intervals. Cost about $28.35 (readers $27.36, judge $1.00).

| Condition | Context | Overall | multi-session | temporal | preference | ss-user | ss-assistant | knowledge-update | abstention |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `i1_base` (E2 defaults) | 10 rounds, 6k (avg 5.1k) | 79.0 [73.5, 83.5] | 71.6 | 71.6 | 60.0 | 94.3 | 93.1 | 87.2 | 93.3 |
| **`i1_best`** | 2 whole sessions + rounds, 16k (avg 14.3k); tw=1.5, av=2 | **83.3** [78.2, 87.4] | 73.1 | **82.1** | 66.7 | 97.1 | 93.1 | 89.7 | 86.7 |
| `i1_budget` | 20 rounds, 12k (avg 10.1k); default ranking | 81.3 [76.1, 85.7] | 73.1 | 74.6 | 60.0 | 100.0 | 93.1 | 89.7 | 86.7 |
| `i1_rounds` | 20 rounds, 12k; tw=1.5, av=2 | 80.2 [74.8, 84.6] | 73.1 | 73.1 | 60.0 | 97.1 | 93.1 | 87.2 | 86.7 |

Paired against `i1_base` on the same questions (McNemar):

| Condition | Fixed | Broke | Net | p |
| --- | ---: | ---: | ---: | ---: |
| `i1_best` | 23 | 12 | +11 (+4.4 pts) | 0.090 |
| `i1_budget` | 18 | 12 | +6 (+2.4 pts) | 0.362 |
| `i1_rounds` | 14 | 11 | +3 (+1.2 pts) | 0.690 |

## Reading

- **Whole-session packing is the gain**: +4.4 points overall, +10.5 on temporal reasoning. Suggestive,
  not yet significant at 0.05 on 252 questions.
- **The ranking levers did not help at QA level**: with the same 12k budget, the chosen ranking
  (`tw=1.5, av=2`) scored below the default ranking (80.2 vs 81.3). Keep them off.
- **Multi-session barely moved** (71.6 to 73.1) although all evidence now reaches the reader far more
  often (coverage 67.2 to 85.2 % on confirm). The bottleneck for these questions is no longer
  retrieval: the reader fails to aggregate and count across sessions in a long context. Structured
  facts from extraction (P2), not more context, is the lever for them.
- Abstention fell one question (93.3 to 86.7, n = 15).
- Against published GPT-4o-reader results (full test set, their own pipelines): Zep 71.2 %,
  Supermemory 81.6 to 85.4 %. Ours is a half-set estimate with a ±4.6-point interval.
