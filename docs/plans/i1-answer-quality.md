# Improvement cycle I1: answer quality

Status: plan, 2026-12-03 (owner decision: improve answer quality before P0). Implemented by a
Sonnet sub-agent; reviewed and committed by the coordinator.

## Where we start

LongMemEval-S QA, Haiku 5.5 reader and judge, official prompts
([qa_haiku55.md](../../crates/agent-memory-testkit/external-results/longmemeval/qa_haiku55.md)):
engine hybrid **78.8 %**, oracle (perfect retrieval) **90.6 %**, full context 90.0 % (sample of 30).

| Type | Engine | Oracle | Gap |
| --- | ---: | ---: | ---: |
| multi-session | 63.2 | 82.7 | 19.5 |
| temporal-reasoning | 79.7 | 97.0 | 17.3 |
| single-session-preference | 56.7 | 73.3 | 16.6 |
| single-session-assistant | 89.3 | 98.2 | 8.9 |
| knowledge-update | 89.7 | 92.3 | 2.6 |
| single-session-user | 95.7 | 92.9 | -2.8 |

The gap is retrieval and packing: the right evidence is not in the ~6k-token reader context
(any evidence 94.8 %, all evidence 81.2 %). Graph spreading returns nothing on this data because P1a
creates no entities from chat turns (extraction is P2, out of scope here).

## Targets (confirm half, n = 211 scored plus its abstention questions)

- QA overall at least **85 %** (from 78.8 %); multi-session at least 75, temporal at least 88,
  preference at least 65.
- No type loses more than 2 points; every S3 gate holds on both backends; fixture suites green.
- Reader context stays at or below 12k tokens per question (about 2x today).

## Method (AM-ADR-76 discipline)

1. Develop and choose on the **fit half** (seed 20261203, stratified by type, 208 scored); report
   the **confirm half** only. Retrieval metrics are free and are the inner loop; QA (about $0.50
   per condition on the confirm half) confirms the final choice once.
2. Every lever lives behind configuration with the current defaults unchanged until chosen; each
   gets an ablation, then the best combination is chosen on the fit half.
3. Generic agent-memory behaviour only: nothing keyed to LongMemEval's format or question wording
   beyond what any agent's questions share.

## Steps

| # | Step | Why | Measure |
| --- | --- | --- | --- |
| 0 | **Reader-context evidence coverage**: fraction of evidence turns and sessions inside the packed context, any/all, per type | QA tracks this, not recall@10 | Baseline by type |
| 1 | **Context budget sweep**: top 10/15/20 rounds; 6k/9k/12k token caps | Cheapest lever; multi-session needs more pieces | Coverage vs tokens |
| 2 | **Session diversity**: MMR-style penalty or per-session cap with round-robin after fusion | Multi-session answers need several sessions, not many rounds of one | Coverage on multi-session |
| 3 | **Time-aware retrieval**: deterministic temporal spotter (relative dates, months, ordinals, "before/after", "how many days") relative to now, turned into a time-window boost or ordering on `valid_from` | Temporal reasoning gap; the LongMemEval paper found time-aware expansion helps | Coverage and recall on temporal |
| 4 | **Advice and preference queries**: requests for suggestions or tips raise the vector weight | Preference evidence is paraphrase-like; calibrated weights cut vector | Preference coverage; no loss elsewhere |
| 5 | Neighbour expansion (optional): adjacent turns of a top hit in the same session | Partial evidence | Coverage |
| 6 | **Combine and choose** on the fit half; report the confirm half (retrieval) | | Confirm-half tables |
| 7 | **QA confirmation**: reader batches for the confirm half, `i1_base` and `i1_best`; the coordinator runs the API reader and judge | One paid check, about $1 | QA by type, with intervals |
| 8 | Architect records the decisions (recall spec, evaluation §6.2); commit and merge | | |

## Out of scope for I1

P2 extraction (entities and claims from conversations: the largest remaining lever), LLM-based query
expansion, changing the reader model, and the GPT-4o re-judge needed for any external claim.

## Risks

Overfitting the fit half (mitigated by the confirm half and S3); temporal spotting that helps
LongMemEval's phrasing but not real agents (keep it to general expressions, unit-tested);
larger contexts that raise cost (capped at 12k tokens).
