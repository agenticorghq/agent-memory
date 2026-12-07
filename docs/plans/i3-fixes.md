# Improvement cycle I3: fixes from the I2 results

Status: plan, 2026-12-07 (owner decision: apply the I2 follow-up fixes now; **no paid evaluation runs**
in this cycle). Implemented by a Sonnet sub-agent; reviewed and committed by the coordinator.

## Why

I2 (GPT-4o reader and judge, confirm half,
[i2/qa_gpt4o.md](../../crates/agent-memory-testkit/external-results/longmemeval/i2/qa_gpt4o.md)):
85.3 % overall, multi-session 85.1 (+12), but temporal reasoning fell 3 points (79.1), and preference
and knowledge-update each lost a question. Causes found: about half the extracted events carry the
session date instead of the event date; one block of notes at the top competes with the sessions'
own dates; outdated and current facts both reach the reader when supersession did not link them;
recall's cap of 100 limits facts to about 52 per question.

## Fixes

| # | Fix | Where | Free measure (no LLM calls) |
| --- | --- | --- | --- |
| F1 | **Event dates at apply time**: resolve relative and explicit date expressions in an extracted event's text ("last Sunday", "two weeks ago", "on May 3") against the episode time with the I1 temporal spotter, and set `valid_from` when the model left the session date; prompt rule tightened for future extractions | core apply, extract prompt | share of events dated away from the session date, on the cached I2 extraction; spot checks |
| F2 | **Facts in timeline position**: render each fact as a dated item placed chronologically among the packed sessions instead of one notes block | engine rendering for `recall`/`context` where it applies; benchmark packer | prompt structure tests; coverage unchanged or better |
| F3 | **Hide outdated facts**: supersede extracted facts with the same subject and a single-valued predicate across episodes (predicate normalisation through the registry), so only current values are packed; history stays queryable with `as_of` | link stage, predicate registry | contradictory pairs (same subject and single-valued predicate, different object) among packed facts, before and after |
| F4 | **More facts**: a dedicated facts generator with its own budget, so recall is not limited by the shared cap of 100 | recall | facts per question; evidence coverage by facts |

## Rules

No paid API calls (extraction replays from the I2 cache; no reader or judge). Generic agent-memory
behaviour only. Every S3 gate and fixture suite green on both backends; full quality bar. Results go
to `external-results/longmemeval/i3/`. The QA confirmation is deferred until the owner chooses to run
it; QA batches are prepared so it costs one command.
