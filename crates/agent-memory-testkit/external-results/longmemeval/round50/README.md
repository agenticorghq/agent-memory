# Round 50: one fixed memory-reasoning reader prompt (no gain, not shipped)

Run on 2026-12-12 and 2026-12-14 on the round-46 sample of 118 questions (`round46/qa_sample_ids.json`),
with the round-47 shipped ranking packed densely at 12k (`D3c:12000`, the same contexts as rounds 48
and 49). This folder holds no dataset text, only prompts, the split and a label per question and run.

## The question

Can one fixed prompt, shipped with agent-memory next to what recall returns and the same for every
question, teach the answering model to reason better over memory? Leaders publish results with their
own reader prompts, so this is fair as long as the prompt is a single fixed text, not chosen per
question or question type, and is disclosed.

## Method

- **Prompt.** The official chain-of-note instruction is replaced by a list of reasoning rules; the
  history, `Current Date` and question slots are unchanged. Rules: read every session; resolve
  relative dates against each session's own date; for counts and totals list every candidate with its
  date, keep only real matches, merge repeats, then count; latest statement wins for changed facts;
  compute date gaps explicitly and round to the nearest unit; check again before abstaining and
  combine facts across messages; commit to one answer; use the user's preferences for suggestions.
  Three versions (`prompt_v1.txt` to `prompt_v3.txt`); v3 was frozen before the held-out runs.
- **Split.** `split.json`: 59 dev / 59 held-out, seeded, stratified by question type and by whether
  the round-49 Haiku baseline missed the question (so both halves have headroom). The prompt was only
  developed on dev; the held-out answers were first read after v3 was frozen.
- **Readers.** Claude Haiku 5.5 sub-agents, 6 questions each, answering from the prompt file only;
  Claude Sonnet 5.5 sub-agents for the regression check. Baseline and prompt were run in the same
  harness on the same day.
- **Grading.** Claude Sonnet 5.5 sub-agents with the official `evaluate_qa.py` templates, blind:
  baseline and prompt answers are shuffled together under random ids. The OpenAI GPT-4o judge could
  not be used (no credits).

## Result

| reader | half | baseline (official prompt) | memory-reasoning prompt |
| --- | --- | ---: | ---: |
| Haiku | dev, 1 run | 54 / 59 | v1 55, v2 54, v3 55 |
| Haiku | held-out, run 1 | 54 / 59 | 54 / 59 |
| Haiku | held-out, run 2 | 57 / 59 | 53 / 59 |
| Haiku | held-out, 2 runs | **111 / 118** | **107 / 118** |
| Sonnet | held-out, 1 run | **58 / 59** | **56 / 59** |

On the held-out half the prompt is 4 answers worse for Haiku over two runs and 2 worse for Sonnet.
Single runs flip about 5 questions each way, so this is no gain at best, and the losses below are
caused by the prompt.

## Why it doesn't help

- **The "the user probably means this event" rule breaks false-premise questions.** v3 told the
  reader to answer about the closest event when a detail in the question does not match. Haiku then
  answered a question about an apartment the history never mentions (2133c1b5_abs, right in both
  baseline runs, wrong in both prompt runs), and Sonnet answered "yes, with a friend" about a museum
  visit from the wrong month (0bc8ad93). The same rule is what fixed a dev question; it does not
  generalise.
- **The dedupe rule over-merges.** "Merge mentions of the same item so each counts once" made Sonnet
  count an exchange (return the old boots, pick up the new pair) as one item (0a995998, gold 3).
- **Rules that do help on dev were already handled.** Instance lists and explicit date math fixed two
  dev questions (2ce6a0f2, gpt4_ab202e7f) but the baseline already gets most such questions right, and
  the remaining misses are judgment calls (what counts as an instance, estimating versus abstaining)
  that a general rule pushes the wrong way about as often as the right way.

## Conclusion

Nothing ships: the official reader prompt stays the recommended one. This is the fourth reader-side
or memory-side aid with no gain (relative dates in round 48, the dated timeline in round 49, the
round-46 reader notes, and this prompt). With the evidence in context for 99.5 % of questions, the
reader model is what moves the score. Not tried: confirming on the 500 with gpt-5.4-mini (the plan if
the prompt had won; no OpenAI credits), and a trimmed prompt without the mismatch and dedupe rules,
which could only be judged on a fresh sample now that the held-out half has been read.

## Files

- `prompt_v1.txt`, `prompt_v2.txt`, `prompt_v3.txt`: the prompt versions (`{history}`, `{date}`,
  `{question}` slots).
- `split.json`: dev and held-out ids.
- `labels.jsonl`: per question, a label per run (`dev_*` on dev, `ho_*` Haiku held-out, `son_*`
  Sonnet held-out; `_base` is the official prompt).
- `harness/`: the scripts used (prompt building, batching, blind judge pool, scoring). They expect
  the round-47 prompt file `d12k_p1.jsonl` and the LongMemEval data under the paths written in them.
