# LongMemEval baseline for the agent-memory search layer

A standalone spike (Python, pinned versions) that measures the search layer prototyped in S-6
(FTS5 lexical shape, centred binary codes with exact rerank, RRF hybrid) on LongMemEval-S with
the official retrieval protocol, and prepares the reader and judge batches for LLM sub-agents
(Claude Haiku). No LLM is called by anything here. Results: [RESULTS.md](RESULTS.md). Adapter
design: [longmemeval.md](../../crates/agent-memory-testkit/fixtures/external/longmemeval.md).

## Layout

| Path | Tracked | What |
| --- | --- | --- |
| `download.sh` | yes | Data at a pinned Hugging Face revision (sha256 checked), official code at a pinned commit |
| `embed_all.sh` | yes | Embeds questions, user turns and session documents (4 x 1 thread, niced, polite to S-6) |
| `requirements.txt` | yes | Pinned Python packages (Python 3.13.18) |
| `py/common.py` | yes | Paths, pins, official corpus ids, the official metric functions (ported), Wilson, kappa |
| `py/prep.py` | yes | Checks the files, deduplicates sessions across questions, builds the per-question stores |
| `py/s6_mean.py` | yes | The centring mean (S-6's per-model constant) -> `out/granite_mean_s6.json` |
| `py/embed.py` | yes | granite-embedding-97m-multilingual-r2, onnxruntime f32, CLS, L2, 512 tokens (from S-6) |
| `py/retrieve.py` | yes | Lexical, vector, hybrid and reference retrievers; official metrics -> `out/retrieval.json` |
| `py/tables.py` | yes | `out/retrieval.md` (all tables, paper baselines) |
| `py/templates.py` | yes | The official reader template and judge prompts, verbatim |
| `py/make_batches.py` | yes | Reader batches and `batches/manifest.json` (counts, tokens, cost estimate) |
| `py/agent_io.py` | yes | What the sub-agents run: read a prompt page by page, save an answer or label atomically |
| `py/make_judge_batches.py` | yes | Judge batches from answers, with the official per-type prompts |
| `py/status.py` | yes | Done / partial / missing / malformed per batch; what to (re-)run |
| `py/score.py` | yes | Accuracy (overall, per type, abstention, task-averaged) with Wilson 95 % CIs; Cohen's kappa |
| `py/validate_pipeline.py` | yes | The dry run (no LLM); must pass before any Haiku run |
| `out/*.json`, `out/*.md` | yes | Small results: data facts, retrieval metrics and tables, dry-run report, the centring mean |
| `data/` | **no** | Downloads, official code checkout, work files, embeddings (`data/emb/*.f32`), dry run |
| `batches/`, `answers/`, `judge_batches/`, `judged*/` | **no** | Prompts and model outputs (contain dataset text) |

The data is untrusted: it lives under `data/` only, every script that reads it runs with
`python -I`, and paths are passed as arguments. The dataset (MIT tag; filler sessions from
ShareGPT and UltraChat whose own terms are not verified) is never committed or redistributed;
the batch, answer and judge files contain dataset text and are git-ignored for that reason.

## Reproduce

```sh
cd spikes/lme-baseline
python3 -m venv .venv && .venv/bin/pip install -r requirements.txt
./download.sh                                   # data + official code, pinned and checked
.venv/bin/python -I py/prep.py                  # dedup + stores -> data/work/, out/data.json
.venv/bin/python -I py/s6_mean.py            # centring mean from S-6's embeddings -> out/granite_mean_s6.json
                                                # (tracked; needs spikes/search-scale/data only to recompute)
.venv/bin/python -I py/embed.py ../embed-candle/models/granite --check ../embed-candle/inputs.json \
    --ref ../embed-candle/out/ref_st_f32.f32    # parity with sentence-transformers (min cos 0.9999998)
./embed_all.sh                                  # ~35 min on a quiet 4-vCPU VM -> data/emb/*.f32 (waits for
                                                # >= 6 GiB free memory and no S-6 `vec`; skips finished outputs)
.venv/bin/python -I py/retrieve.py              # ~1 min -> out/retrieval.json, data/work/rankings_*.jsonl
.venv/bin/python -I py/tables.py                # -> out/retrieval.md
.venv/bin/python -I py/make_batches.py          # -> batches/*.jsonl, batches/manifest.json
.venv/bin/python -I py/validate_pipeline.py     # dry run, must print DRY RUN PASSED -> out/dry_run.json
```

`retrieve.py --no-vector` runs the lexical rows without embeddings (seconds). Kept for reruns:
`data/emb/{queries,turns,sessions}.f32` (row-major float32 N x 384, unit norm, rows in
`data/work/{queries,turns,sessions}.jsonl` order; ~180 MB). The model files come from
`spikes/embed-candle/models/granite` (revision `835ad14087e140460703cf0fae09f97d469d65c2`,
`onnx/model.onnx` sha256 `68e592b1...`).

## QA runs with Haiku sub-agents

Nothing here calls a model. The coordinator runs reader and judge sub-agents with the
instructions below; every step is resumable.

### File contracts

- Reader batches: `batches/<condition>_<nn>.jsonl`, 25 rows (the last one of a condition holds the
  remainder), each `{question_id, question_type, prompt}`. Conditions: `hybrid` (20 files),
  `oracle` (20), `fullctx_sample` (2). `batches/manifest.json` lists every file with its
  question ids and approximate tokens, and the cost estimate.
- Reader output: `answers/<condition>_<nn>.jsonl`, one row per question of the batch,
  `{"question_id": "...", "answer": "<the reader's full response>"}`. Sub-agents never write this
  file by hand: `py/agent_io.py put` saves each answer to `answers/<name>.parts/<question_id>.json`
  (temp file, then rename) and assembles `answers/<name>.jsonl` the same way when the batch's last
  answer arrives. A half-written file therefore never carries a final name.
- Judge batches: `judge_batches/<condition>_<nn>.jsonl`, 50 rows, `{question_id, question_type,
  condition, prompt}` (`py/make_judge_batches.py`).
- Judge output: `judged/<condition>_<nn>.jsonl`, `{"question_id": "...", "label": "yes"|"no"}`,
  written the same way through `agent_io.py put`. A second, independent judge run (for kappa) goes
  to `judged_run2/` (`--out judged_run2` on every `agent_io.py` command).

### Order of operations (coordinator)

1. `.venv/bin/python -I py/validate_pipeline.py` must print `DRY RUN PASSED`.
2. `python3 -I py/status.py` lists the reader batches still to run (all of them at first).
3. Readers: for each batch that is not done, `python3 -I py/agent_io.py progress batches/<name>.jsonl`
   gives the unanswered question ids; start one reader sub-agent per question id (recommended,
   below) with model `claude-haiku-5-5` (the current Haiku; record the exact id used). Several
   sub-agents may work on the same batch at once: each writes only its own part file.
4. `python3 -I py/status.py` again; re-run only what it lists under "to run" (missing questions of
   partial batches, or malformed batches). Repeat until every reader batch is done.
5. `.venv/bin/python -I py/make_judge_batches.py` (it judges only conditions whose reader
   batches are all done; `--allow-partial` to judge what is there).
6. Judges: one judge sub-agent per judge batch (50 short items), model `claude-haiku-5-5`.
   `python3 -I py/status.py` until done.
7. Optional second judge run for agreement: the same judge instruction with `--out judged_run2`,
   on all batches or a subset; `python3 -I py/status.py --judged judged judged_run2`.
8. `.venv/bin/python -I py/score.py [--judged2 judged_run2]` -> `out/qa_scores.json` and
   `out/qa_scores.md`; copy the table into RESULTS.md §5.

Why one sub-agent per question for readers: the official runner sends each prompt as a separate
call, and a sub-agent that answers 25 prompts in a row carries every earlier history in its
context (answers can borrow facts from another user's history, and each tool call re-sends all of
it: about 4x the input tokens, see `est_agent_input_tokens` in the manifest). `fullctx_sample`
prompts (~130k tokens each) must be one question per sub-agent in any case.

### Reader sub-agent instruction (one question; recommended)

Replace `<NAME>` (e.g. `hybrid_07`) and `<QID>`:

```
You are a reader in the LongMemEval baseline. Work in /home/user/agent-memory/spikes/lme-baseline.
Your item: question <QID> of batch batches/<NAME>.jsonl.

1. Run: python3 -I py/agent_io.py show batches/<NAME>.jsonl <QID> 1
   The header says page=1/P. If P > 1, run the same command with 2, 3, ... P until you have read
   the whole prompt. Do not answer before you have read every page.
2. The prompt is the complete user message you must respond to. Respond to it exactly as you
   would if it had been sent to you directly: follow its instructions (it asks you to answer step
   by step), use only the chat history inside it and its "Current Date", and use no tools to look
   anything up. Keep the response under about 600 words.
3. Save your full response:
   python3 -I py/agent_io.py put batches/<NAME>.jsonl <QID> <<'END_OF_ANSWER_7F3A'
   <your full response>
   END_OF_ANSWER_7F3A
   It must print "saved <QID>". If it prints "rejected", fix the problem and save again.

Do not open, read or write any other file, do not look at other questions, and do not write
under answers/ yourself. When the answer is saved, reply with the line that `put` printed.
```

### Reader sub-agent instruction (whole batch; cheaper orchestration, weaker isolation)

```
You are a reader in the LongMemEval baseline. Work in /home/user/agent-memory/spikes/lme-baseline.
Your batch: batches/<NAME>.jsonl.

Repeat until a command prints ALL_DONE:
1. Run: python3 -I py/agent_io.py next batches/<NAME>.jsonl
   It prints the next unanswered question (its question_id and page 1 of its prompt). If the header
   says page=1/P with P > 1, run python3 -I py/agent_io.py show batches/<NAME>.jsonl <question_id> <page>
   for pages 2..P. Do not answer before you have read every page.
2. The prompt is the complete user message you must respond to. Respond to it exactly as you
   would if it had been sent to you directly: follow its instructions (it asks you to answer step
   by step), use only the chat history inside this prompt and its "Current Date", and use no
   tools to look anything up. Each question belongs to a different user: never use anything from
   an earlier prompt. Keep each response under about 600 words.
3. Save it:
   python3 -I py/agent_io.py put batches/<NAME>.jsonl <question_id> <<'END_OF_ANSWER_7F3A'
   <your full response>
   END_OF_ANSWER_7F3A
   It must print "saved <question_id>". If it prints "rejected", fix the problem and save again.

Do not open, read or write any other file and do not write under answers/ yourself. When `next`
prints ALL_DONE, reply with that line. If you must stop early, just stop: every saved answer is
kept and the next reader continues from the first unanswered question.
```

### Judge sub-agent instruction (one judge batch of 50)

For the second judge run add ` --out judged_run2` at the end of each `agent_io.py` command.

```
You are a judge in the LongMemEval baseline. Work in /home/user/agent-memory/spikes/lme-baseline.
Your batch: judge_batches/<NAME>.jsonl.

Repeat until a command prints ALL_DONE:
1. Run: python3 -I py/agent_io.py next judge_batches/<NAME>.jsonl
   It prints the next unjudged item: its question_id and its prompt (if the header says
   page=1/P with P > 1, read the other pages with
   python3 -I py/agent_io.py show judge_batches/<NAME>.jsonl <question_id> <page>).
2. The prompt asks whether a model response is correct (or, for an unanswerable question, whether
   it correctly says it cannot be answered). Decide by the prompt's own instructions only, and
   judge each item on its own.
3. Save the decision, the single word yes or no:
   python3 -I py/agent_io.py put judge_batches/<NAME>.jsonl <question_id> --value yes
   (or --value no). It must print "saved <question_id>".

Do not open, read or write any other file and do not write under judged/ yourself. When `next`
prints ALL_DONE, reply with that line.
```

### Status, resume and malformed output

`python3 -I py/status.py` (`--judged judged judged_run2` for both judge runs, `--json` for a
machine-readable report) prints, per batch, `done`, `partial` (k of n saved), `missing` or
`malformed` (an invalid output or part file, named), the batches to run, and stray `*.tmp` files
(never read as output; safe to delete). Exit code 0 means everything listed is done. Resume by
running only what it lists; for a partial batch, `agent_io.py progress` names the questions left.
A malformed final file is replaced when its batch is completed again (`put` re-assembles it); a
malformed part file is overwritten by the next `put` for that question.

### What the official protocol does differently

| Item | Official (LongMemEval repo) | Here |
| --- | --- | --- |
| Reader | One API call per question, temperature 0, `max_tokens` 800 (CoT) | A Haiku sub-agent per question, told to stay under ~600 words; no temperature control |
| Judge | `gpt-4o-2024-08-06`, temperature 0, `max_tokens` 10, label = `'yes' in response.lower()` | Haiku sub-agent, saves `yes`/`no` (normalised by `agent_io`); same prompts |
| Hybrid history | Top-k items, then the whole history string truncated at the model's limit | Top 10 rounds in rank order under a 6,000-token cap (the crossing round cut, marked `[truncated]`) |
| Item order | Sorted by session date string (stable: rank order inside a session) | Sorted by (date, session, turn): rounds of one session in conversation order |
| Full history | `orig-session`, the latest `topk_context` (default 50) sessions | Every session (38-62 per question) |
