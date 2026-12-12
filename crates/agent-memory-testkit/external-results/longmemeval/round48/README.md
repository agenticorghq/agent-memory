# Round 48: the full LongMemEval-S QA with GPT readers (paid run, official GPT-4o judge)

Run on 2026-12-12 over all 500 questions. The reader contexts are the round-47 shipped ranking
(`p1x5`: deep V list, time window, best cross-encoder, `k = 200`, aside keys off) packed densely at
12,000 tokens (`tools/lme_i1_pack.py` spec `D3c:12000`, mean 12.1k tokens). Each one goes into the
official reader template (Chain-of-Note, `cot=True`), and every answer is graded by the official
judge: `gpt-4o-2024-08-06`, temperature 0, max_tokens 10, the `evaluate_qa.py` templates including
abstention, labelled by `'yes' in response.lower()`. The runner is `tools/lme_openai_full.py`. This
folder holds no dataset text, only a correct/incorrect label per question and the score files.

| reader | correct | accuracy | reference |
| --- | ---: | ---: | --- |
| **gpt-5.4-mini** (reasoning effort medium) | **443 / 500** | **88.6 %** | Mastra, gpt-5-mini: 94.9 % |
| **gpt-4o-2024-08-06** (temperature 0, 800 tokens, official) | **425 / 500** | **85.0 %** | Mastra, gpt-4o: 84.2 %; ours in I2: 85.3 % |

OpenAI has retired gpt-5-mini (and its `2025-08-07` snapshot), and the API returns "model
deprecated" for both. gpt-5.4-mini is its successor, run at medium effort, which was gpt-5-mini's
default. It is not the model Mastra used, so its row is not a like-for-like comparison. The gpt-4o
row is.

## Misses by question type

| type | n | gpt-5.4-mini missed | gpt-4o missed |
| --- | ---: | ---: | ---: |
| single-session-user | 70 | 2 | 2 |
| single-session-assistant | 56 | 4 | 5 |
| single-session-preference | 30 | 3 | 9 |
| knowledge-update | 78 | 12 | 8 |
| temporal-reasoning | 133 | 16 | 23 |
| multi-session | 133 | 20 | 28 |
| total | 500 | 57 | 75 |
| of which abstention (`_abs`) | 30 | 10 | 3 |

398 questions are right in both runs and 470 in at least one. 30 fail in both.

Every evidence turn is in the context for 99.5 % of the scored questions, so the misses come from
the reader. The gpt-5.4-mini temporal misses we read are date arithmetic. It takes a session's
"today" for the question's current date ("0 days ago"), counts 26 days instead of 21, or orders
three trips wrongly. Several knowledge-update and abstention misses go the other way: it says the
history does not hold an answer that it does hold, or it answers an unanswerable question. At this
budget the Sonnet 5.5 reader scored 114 of 118 on the round-46 sample, against the Haiku grader.

## Tried: dates relative to the question (no gain)

Each `Session Date:` line was given its age at the question date, for example `2023/05/20 (Sat)
02:57 (10 days before the current date)`, with `tools/lme_rel_dates.py` (`lme_i4_pack.rel_date`).
The prompts were otherwise the same, and the reader was gpt-5.4-mini at medium effort again. The
result was **447 / 500 (89.4 %)** against 443: 17 questions fixed and 13 broken, spread over the
types (temporal 5 fixed, 5 broken). Temporal misses stay at 16, and abstention misses rise from 10
to 15. That is within run-to-run noise, the same finding as round 46 with Haiku, so nothing ships.
The date errors are reasoning errors, not a missing number. Labels: `labels_mini_rel.jsonl`. Cost
$5.51.

## Cost (list prices)

| run | input tokens | output tokens | cost |
| --- | ---: | ---: | ---: |
| gpt-5.4-mini reader ($0.75 / $4.50 per M) | 5.69 M | 0.18 M | $5.09 |
| gpt-4o judge for it ($2.50 / $10) | 0.15 M | <0.01 M | $0.38 |
| gpt-4o reader and its judge | 5.88 M | 0.12 M | $15.91 |
| dated prompts, gpt-5.4-mini reader and judge | 5.98 M | 0.18 M | $5.51 |
| total | | | about $26.90 |

## Reproduce

`spikes/lme-baseline/download.sh`. Build the round-47 rankings (`--tune p1x5:rr=30,vx=0.67`) and pack
them with `lme_i1_batches.py --cond d12k=<rankings>:D3c:12000`. Then run `lme_openai_full.py reader
--prompts <file> --model <m> --out <dir>`, then `judge --out <dir>`, then `score --out <dir>`, with an
OpenAI key in `OPENAI_API_KEY` or injected by the proxy.
