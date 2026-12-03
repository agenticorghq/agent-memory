# I2 (extraction): prompt choice, full extraction, coverage and QA batches

No dataset text here. Raw numbers: `dry40_*.json` (the 40-session prompt comparison), `full_extraction.json`
(final report of the full run), `fit_sweep*.json/.md` (coverage by half and type, facts-cap sweep),
`retrieval.json/.md` (retrieval metrics of the mixed ranking), `qa_batches_manifest.json` and
`qa_batches_dry_run.json` (step 6). Tools: `tools/lme_i2_pack.py`, `lme_i2_eval.py`, `lme_i2_batches.py`; the
bench subcommands `extract-sessions` and `longmemeval --episodes --extract-cache`.

## 1. Prompt comparison (40 fit-half sessions: 34 with evidence, 6 without; `gpt-4o-mini`)

Evidence-turn capture = the share of the dataset's evidence turns (the user's `has_answer` turns) cited by at
least one applied memory. Dated events = event memories whose `valid_from` is not the session time (so
"recently" resolved to the session date counts as undated: a lower bound).

| prompt | evidence-turn capture | sessions with any | dated events | entities / session | memories / session | assistant-only | validator pass | tokens in / out per session | cost |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| verbatim section 7.3 (`agent`) | 56.4% (22/39) | 63.6% | 6.7% | 0.0 | 6.13 | 38.8% | 100% | 4274 / 573 | $0.039 |
| `conversation` v1 | 92.3% (36/39) | 93.9% | 41.7% | 5.95 | 7.43 | 7.4% | 99.0% | 4687 / 798 | $0.047 |
| **`conversation` v2 (chosen)** | **94.9% (37/39)** | **97.0%** | **51.1%** | **7.4** | 6.83 | **1.8%** | 100% | 4761 / 791 | $0.048 |
| `conversation` v3 (rejected: lower on every metric) | 92.3% (36/39) | 93.9% | 40.4% | 6.15 | 6.73 | 3.7% | 100% | 4787 / 756 | $0.047 |

Total spent on the dry runs: $0.181 (the replay of the chosen prompt after a revert cost $0). The prompt text is
`agent-memory-extract/src/prompt.rs` (`EPISODE_EXTRACTION_1_CONVERSATION`); `prompt_profile = agent | conversation`
(`prompt::Profile`, bench `--prompt`), the agent profile stays the default.

## 2. Full extraction (all 19,195 session ids of LongMemEval-S, `gpt-4o-mini`, `conversation` v2)

- 18,464 distinct inputs (731 ids repeat another session's text); 73.1M input and 12.4M output tokens;
  **$18.38** at $0.15 / $0.60 per million (budget $20); 3,960 / 669 tokens per distinct session.
  The sessions that occur under several dates were extracted once and rebased at replay.
- 110,955 memories applied of 111,908 proposed (99.1%); 118,161 entities (6.2 per session); 5.8 memories per session.
  Kinds in the payloads: 87.9k fact, 16.7k event, 2.1k preference, 10 lesson.
- Dropped by the validator, in `full_extraction.json`: V12 14,565 (triples dropped, memory kept), V11 4,306 (a
  `match` that was not an offered id: ignored), V10 896, V7 18 (supersession refs: none were offered in this
  run), V2 22, V5 15, V13 4, V16 4, duplicates 140. No payload failed V1. No job failed after retries.

## 3. Coverage of the evidence in the reader context (16k cap)

The context is the dated facts item (at most 4,000 tokens; about 1.4k are used: every retrieved fact fits) and the
I1 packing (2 whole sessions plus rounds) in the rest of the cap. "By text" = the evidence turn is in the packed
text; "text or facts" = it is, or an included fact cites it as evidence. Ranking: `best` (`tw=1.5,av=2`), `k = 100`,
`max_tokens = 8000` (the engine's maximum), plus a second recall of facts and preferences alone.
Chosen on the fit half (facts cap 4,000 tokens, S2f:16000; the cap makes no difference between 2,000 and 6,000).

fit half (retrieval-scored questions; share of questions whose context holds ALL evidence turns / ALL evidence sessions)

| type | n | i1_best turns / sessions | i2_best by text | i2_best text or facts: turns / sessions | facts only (about 1.4k tokens) | tokens i1 / i2 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| ALL | 208 | 94.2 / 94.2 | 93.3 / 93.3 | **99.0 / 99.0** | 93.3 / 94.7 | 16040 / 16048 |
| single-session-user | 32 | 100.0 / 100.0 | 100.0 / 100.0 | **100.0 / 100.0** | 96.9 / 96.9 | 16031 / 16039 |
| single-session-assistant | 2 | 100.0 / 100.0 | 100.0 / 100.0 | **100.0 / 100.0** | 100.0 / 100.0 | 16114 / 16094 |
| single-session-preference | 15 | 100.0 / 100.0 | 100.0 / 100.0 | **100.0 / 100.0** | 80.0 / 100.0 | 16033 / 16032 |
| multi-session | 60 | 86.7 / 86.7 | 83.3 / 83.3 | **98.3 / 98.3** | 93.3 / 93.3 | 16039 / 16048 |
| temporal-reasoning | 63 | 93.7 / 93.7 | 93.7 / 93.7 | **98.4 / 98.4** | 95.2 / 95.2 | 16044 / 16048 |
| knowledge-update | 36 | 100.0 / 100.0 | 100.0 / 100.0 | **100.0 / 100.0** | 91.7 / 91.7 | 16043 / 16059 |

confirm half (retrieval-scored questions; share of questions whose context holds ALL evidence turns / ALL evidence sessions)

| type | n | i1_best turns / sessions | i2_best by text | i2_best text or facts: turns / sessions | facts only (about 1.4k tokens) | tokens i1 / i2 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| ALL | 211 | 91.9 / 92.4 | 91.0 / 92.4 | **96.7 / 97.6** | 89.1 / 92.4 | 16041 / 16043 |
| single-session-user | 32 | 100.0 / 100.0 | 100.0 / 100.0 | **100.0 / 100.0** | 90.6 / 90.6 | 16038 / 16038 |
| single-session-assistant | 3 | 100.0 / 100.0 | 100.0 / 100.0 | **100.0 / 100.0** | 100.0 / 100.0 | 16044 / 16076 |
| single-session-preference | 15 | 86.7 / 86.7 | 86.7 / 86.7 | **93.3 / 93.3** | 73.3 / 86.7 | 16043 / 16028 |
| multi-session | 61 | 85.2 / 86.9 | 80.3 / 85.2 | **91.8 / 95.1** | 86.9 / 91.8 | 16026 / 16041 |
| temporal-reasoning | 64 | 90.6 / 90.6 | 92.2 / 92.2 | **98.4 / 98.4** | 89.1 / 90.6 | 16052 / 16058 |
| knowledge-update | 36 | 100.0 / 100.0 | 100.0 / 100.0 | **100.0 / 100.0** | 97.2 / 100.0 | 16045 / 16030 |

Retrieval metrics of the ranking itself (raw turns plus the evidence turns of retrieved facts, `retrieval.md`), confirm
half, all types: turn nDCG@10 0.722 to 0.803, turn recall-all@10 0.815 to 0.853, session recall-all@10 0.863 to 0.886
(`i1_best` to `i2_best`).

## 4. QA batches (confirm half, 252 questions as in I1: 211 scored plus 41 abstention and unscored)

`/home/user/lme-e2/qa_i2/batches/` (`manifest.json`, `i2_best_NN.jsonl` and `i2_facts_NN.jsonl`, 25 rows each,
11 files per condition). The official reader template is unchanged. The extracted facts are one retrieved history
item, first in the history:

```
### Session 1:
Session Date: <the question date>
Session Content:

[{"role": "assistant", "content": "Notes from earlier conversations with the user (date: note):\n- 2023-05-20: <fact>\n- ..."}]
```

Lines are in date order (ties by retrieval rank); the date is the fact's `valid_from` (the event date when the model gave
one, else the session date). The sessions follow as `### Session 2...` in date order.

| condition | context | mean tokens | facts per prompt | sessions or rounds per prompt |
| --- | --- | ---: | ---: | ---: |
| `i2_best` | facts item (cap 4,000) + 2 whole sessions + rounds to 16,000 tokens in all | 16,048 | 51.9 | 15.9 |
| `i2_facts` | facts item only (cap 6,000) | 1,387 | 51.9 | 0 |

The dry run (the I1 validator extended: the facts item's lines against the engine's retrieved facts, sessions verbatim
and in date order, caps, label leaks, six negative controls, the answer and judge round trip) passed: 504 prompts, 0
failures. No reader or judge model was called.

## 5. Gates

S3 on both backends, default and `--tune tw=1.5,av=2`: the four reports are identical to the I1 `s3_*` files. The
fixture suites, the workspace tests, clippy and fmt pass.
