# LongMemEval-S QA accuracy: first run (E2-2)

Run of 2026-12-03, through the Anthropic API with `crates/agent-memory-testkit/tools/lme_api_run.py`
(one call per question, resumable; the API key comes from the environment and is never written).

- **Reader**: `claude-haiku-5-5`, effort `low`, adaptive thinking (the model default), the official
  LongMemEval chain-of-note reader template at commit `9e0b455f`.
- **Judge**: `claude-haiku-5-5`, effort `low`, the official `evaluate_qa.py` prompt per question
  type, label = "yes" in the response (the official rule). **The official judge is GPT-4o**, so these
  numbers are not directly comparable with published ones; a GPT-4o re-judge is needed before any
  external claim.
- **Conditions**: `hybrid` = the engine's calibrated hybrid ranking (E2), top-10 rounds, about 6k
  tokens per prompt; `oracle` = the gold evidence sessions only (upper bound for retrieval);
  `fullctx_sample` = the whole ~115k-token history for a seeded sample of 30 questions (no memory
  system).
- Single run; 95 % Wilson intervals in brackets. Cost: about $4.01 in all (readers $3.93, judge $0.08).

| Condition | Overall | Task-averaged | Abstention | single-session-user | single-session-assistant | single-session-preference | multi-session | temporal-reasoning | knowledge-update |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| hybrid (engine) | **78.8** [75.0, 82.2] (n=500) | 79.0 | 70.0 (n=30) | 95.7 (n=70) | 89.3 (n=56) | 56.7 (n=30) | 63.2 (n=133) | 79.7 (n=133) | 89.7 (n=78) |
| oracle (perfect retrieval) | 90.6 [87.7, 92.9] (n=500) | 89.4 | 70.0 (n=30) | 92.9 | 98.2 | 73.3 | 82.7 | 97.0 | 92.3 |
| full context (sample) | 90.0 [74.4, 96.5] (n=30) | 90.3 | 66.7 (n=3) | 100.0 (n=4) | 100.0 (n=5) | - | 88.9 (n=9) | 75.0 (n=4) | 87.5 (n=8) |

## Reading

- The engine's retrieval costs about 12 points against perfect retrieval with the same reader. The gap
  is concentrated in **multi-session** (63.2 vs 82.7) and **temporal reasoning** (79.7 vs 97.0) and
  **preferences** (56.7 vs 73.3): questions that need evidence from several sessions or about dates,
  where top-10 rounds miss pieces. Single-session questions are at or above the oracle.
- A modern long-context reader handles LongMemEval-S's histories well (about 115k tokens by the dataset's count, about 180k Claude tokens per prompt): the full-context
  sample scores about 90 %. On S, a memory system's value is cost (about 6k instead of ~180k tokens
  per question, roughly 30× cheaper) and latency, not accuracy; LongMemEval-M (~1.5M tokens per
  history) is where full context stops fitting.
- What should close the gap: the P2 extraction stage (entities and claims from chat turns, so graph
  spreading contributes; it returned nothing on this data), time-aware retrieval for temporal
  questions, more or session-grouped context for multi-session questions, and the open preference
  tuning item (evaluation §6.2).

## Re-judged with the official judge (GPT-4o)

The same 1,030 Haiku 5.5 answers, re-judged with `gpt-4o-2024-08-06` (the official
`evaluate_qa.py` judge: temperature 0, max_tokens 10, "yes" in the reply), 2026-12-03, about $1.09:

| Condition | Overall | Task-averaged | Abstention | single-session-user | single-session-assistant | single-session-preference | multi-session | temporal-reasoning | knowledge-update |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| hybrid (engine) | **82.6** [79.0, 85.7] | 84.5 | 86.7 | 95.7 | 89.3 | 80.0 | 67.7 | 83.5 | 91.0 |
| oracle | 95.0 [92.7, 96.6] | 94.8 | 90.0 | 94.3 | 100.0 | 90.0 | 91.0 | 98.5 | 94.9 |
| full context (sample of 30) | 93.3 [78.7, 98.2] | 95.3 | 66.7 | 100.0 | 100.0 | - | 88.9 | 100.0 | 87.5 |

Haiku as judge was stricter than GPT-4o: raw agreement 95.3 %, Cohen's kappa 0.80 overall
(hybrid 0.85, oracle 0.64). The largest difference is on preference questions (56.7 with Haiku as
judge, 80.0 with GPT-4o), whose official rubric accepts answers that use the user's preferences
without exact wording. **The official-judge number for the engine with a Haiku 5.5 reader is 82.6 %**;
the reader still differs from published runs (most use GPT-4o), which the GPT-4o reader run after I1
addresses.
