# LongMemEval adapter: design

Status: design, 2026-12-02 (the spec gaps of §5 were resolved in round 7 of
[REVIEW.md](../../../../docs/REVIEW.md#round-7-2026-12-02-fixture-findings)). LongMemEval is the first external benchmark of
[evaluation §6](../../../../docs/agent-memory-evaluation.md#6-external-datasets). This note covers the
dataset as published now, how its records map onto agent-memory operations, the metrics and
baselines to report, and what the engine and the specs still lack. External numbers are tracked,
never gates (evaluation §1).

## 1. The dataset (checked 2026-12-02)

| Item | Value | Source |
| --- | --- | --- |
| Paper | Di Wu, Hongwei Wang, Wenhao Yu, Yuwei Zhang, Kai-Wei Chang, Dong Yu. *LongMemEval: Benchmarking Chat Assistants on Long-Term Interactive Memory*. ICLR 2025. arXiv 2410.10813 (v1 2024-10-14, v2 2025-03-04) | [arXiv](https://arxiv.org/abs/2410.10813), [HTML v2](https://arxiv.org/html/2410.10813v2) |
| Code | `xiaowu0162/LongMemEval` on GitHub, **MIT licence** | [GitHub](https://github.com/xiaowu0162/LongMemEval) |
| Data, current | Hugging Face `xiaowu0162/longmemeval-cleaned`, licence tag **mit** (the card text says nothing more). Released 2025-09; it "replaces the original LongMemEval dataset" and "removes noisy history sessions that interfere with the answer correctness" | [HF cleaned](https://huggingface.co/datasets/xiaowu0162/longmemeval-cleaned) |
| Data, original | Hugging Face `xiaowu0162/longmemeval`, licence tag mit, marked **deprecated** in favour of the cleaned set | [HF original](https://huggingface.co/datasets/xiaowu0162/longmemeval) |
| Files | `longmemeval_s_cleaned.json` (S), `longmemeval_m_cleaned.json` (M, 2,737,100,077 bytes), `longmemeval_oracle.json` (evidence sessions only); 500 instances each | GitHub README, HF card |
| Sizes | S: about 115k tokens per history (about 50 sessions; third-party counts say 40 to 48). M: 500 sessions per history, about 1.5M tokens | arXiv HTML v2, GitHub README |
| Questions | 500, manually curated, 5 abilities (information extraction, multi-session reasoning, temporal reasoning, knowledge updates, abstention); `question_type` is one of `single-session-user`, `single-session-assistant`, `single-session-preference`, `temporal-reasoning`, `knowledge-update`, `multi-session`; 30 abstention ("false premise") questions marked by a `question_id` ending in `_abs` | arXiv, GitHub README |
| Filler sessions | Drawn from ShareGPT (25 %), UltraChat (25 %) and simulated self-chat sessions (50 %) | arXiv HTML v2, appendix A.2 |

Licence caveat: the MIT tags cover the release, but a quarter of the filler sessions each come
from ShareGPT and UltraChat, whose own terms we have not verified. We never redistribute the
data: the adapter downloads the files at a pinned Hugging Face revision, checks their sha256, and
keeps them out of the repository. The owner should confirm the filler sources' terms before any
number is published (evaluation §6: "others if licensed").

### 1.1 Record format

Each file is one JSON array of 500 instances (GitHub README):

| Field | Meaning |
| --- | --- |
| `question_id` | Unique id; a `_abs` suffix marks an abstention question |
| `question_type` | One of the six types above |
| `question`, `answer` | The question; the expected answer (a rubric for `single-session-preference`) |
| `question_date` | The date the question is asked |
| `haystack_session_ids` | Session ids; described as sorted by time in S and M, but **211 of the 500 S histories (cleaned release) are not in date order** in the file (checked by the LongMemEval baseline, evaluation §6.1), and oracle is not sorted either: the loader always sorts by parsed `haystack_dates`, ties in file order |
| `haystack_dates` | One timestamp per session, a local-time string such as `2023/05/21 (Sun) 03:53` (seen in sample records; no time zone; the loader must parse and check it) |
| `haystack_sessions` | One list of turns per session; a turn is `{role: "user" \| "assistant", content}`, and evidence turns carry `has_answer: true` |
| `answer_session_ids` | The evidence sessions |

Official retrieval evaluation (`src/retrieval/run_retrieval.py`, `eval_utils.py`): the corpus is
**user turns only**, one document per session (user turns concatenated) or per turn (id
`<session_id>_<1-based index among all turns>`); positives are the ids that contain `answer`
(answer sessions whose user turns carry `has_answer`; other ids in answer sessions are renamed
`noans`); the query is `question` alone; metrics `recall_any@k`, `recall_all@k` and `ndcg_any@k`
(binary relevance, `log2(rank)` discount from rank 2) for k in 1, 3, 5, 10, 30, 50; abstention
questions and questions without a user evidence turn are skipped. `print_retrieval_metrics.py`
reports `recall_all@5`, `ndcg_any@5`, `recall_all@10`, `ndcg_any@10` (and @50 for turns).

Official QA evaluation (`src/evaluation/evaluate_qa.py`): judge `gpt-4o` (or `gpt-4o-mini`,
`llama-3.1-70b-instruct`), temperature 0, `max_tokens` 10, a prompt per question type (off-by-one
day tolerance for `temporal-reasoning`; the updated answer must be present for `knowledge-update`;
a rubric for `single-session-preference`; for `_abs` questions, "yes" if the model says the question
is unanswerable), label = `"yes" in response.lower()`. Input: a JSONL of
`{question_id, hypothesis}`; `print_qa_metrics.py` aggregates.

## 2. Mapping onto agent-memory

**One agent store per question instance.** Each instance carries its own history, so instance
`q` becomes agent `lme-<split>-<question_id>` (500 stores per split; the fleet design handles that,
evaluation §5). One store per user would merge histories that the benchmark keeps separate.

The adapter drives the engine through `agent-memory-bench` with the virtual clock (evaluation §2),
in settle mode, with the per-agent rate limits raised (as the engine-capacity bench does).

### 2.1 Ingestion, P1a form (direct writes)

For each session `i` in time order (sort every file by parsed `haystack_dates`, ties in file order: oracle is unsorted, and so are 211 of the 500 S histories):

1. `clock` = `haystack_dates[i]` read as UTC, plus `j` seconds for the `j`-th turn, so turns keep
   their order and the clock stays monotonic.
2. Each **user** turn becomes one `remember` on an admin connection with
   `content_trust = person` (the user is a person whose words a host relays; access §2.2):
   `{text: content, kind: "event", tags: ["lmes:<h(session_id)>", "lmet:<h(session_id, turn index)>"]}`
   and `meta.session = {id: <h(session_id)>}`, where `h` is a hash spelled in 16 lower-case letters.
   **Tags are opaque** because tags are indexed lexically (`search_extra`): LongMemEval's session ids
   carry ground-truth tokens (`answer_…` for evidence sessions, `…_abs_…`) that BM25 would match, and
   a separator such as `lme:s:` adds the tokens `s` and `t`, which "what's" and "don't" match. Letters
   only, so the redactor's phone rule cannot touch them. The adapter keeps the tag-to-turn map itself.
   Turns under 8 bytes are refused by `remember`'s minimum length (`invalid_input`; 466 references in
   S, none of them evidence) and count as never retrieved.
3. Each **assistant** turn becomes one `remember` with `act_as = agent` (the assistant is the
   agent itself; its words are its own episodic memory) and the same tags. Assistant turns are not
   in the official corpus, so the "official-compatible" variant below leaves them out; the
   "engine-native" variant keeps them, because `single-session-assistant` questions ask about them.
4. The ground truth uses labels, as every fixture does: the evidence of question `q` is the set of
   `lmet:` tags of user turns with `has_answer` in `answer_session_ids` (turn level), and the
   `lmes:` tags of those sessions (session level), mapped back through the adapter's table. Database
   ids never appear in ground truth.

Turns longer than 2,000 bytes become a 300-byte gist plus a detail at intake (model §3.2). Only
the gist is embedded; the detail is searched lexically while it is hot (recall §3.1). The spec's
supported way to make long content findable by meaning is to write it as several memories
([model §3.2](../../../../docs/agent-memory-model.md#32-gist-and-detail)), so the adapter's second
variant splits long turns at sentence boundaries into memories of at most 2,000 bytes (tags keep
the turn id; a turn is "retrieved" at the rank of its best chunk).

### 2.2 Ingestion, P1b form (capture)

The natural mapping is one `capture` call per session with one `episode` event:
`{at: haystack_dates[i], episode: {messages: [{role, source, author, text}, ...]}}`, user messages
with `source: person` and author `{name: "User", kind: "person"}`, assistant messages with
`source: agent`. Episodes are searchable at once and, from P2, extraction turns them into
memories (the paper's "key expansion" with extracted user facts, +9.4 % recall@k, is this
pipeline's analogue). Recall returns the episodes it used as typed `evidence` (episode ref,
message seq, author, time, score; G2, resolved), so this variant is measurable from typed data, but
only shallowly: EVIDENCE holds at most 3 snippets within 20 % of the budget (recall §10), so
episode-level scores stop at k = 3 until extraction turns episodes into memories (P2).

### 2.3 Questions

For each instance, after ingestion and a settle barrier: `clock` = `question_date`; then
`recall {query: question, k: 50, max_tokens: 8000}` (no `as_of`: the question is asked "now";
`as_of` would also switch the vector generator off, recall §3.1). The clock never goes back: 76 S
questions are dated before their last session, so they are asked right after the last write and see
the whole history, as the official protocol ranks it. The ranked list is `RecallOutput.memories`
(`include.memories` defaults to true); each memory maps to its turn and session through its tags. Session ranking: the rank of a session is the rank
of its first memory in the list.

## 3. Metrics and baselines

### 3.1 Retrieval first (no LLM)

Computed by the adapter with the official definitions (and cross-checked by feeding our ranked
lists to `print_retrieval_metrics.py`'s log format):

| Metric | Level | k | Notes |
| --- | --- | --- | --- |
| `recall_any@k`, `recall_all@k` | session, turn | 1, 3, 5, 10, 30, 50 | Headline: session `recall_all@5`, `recall_all@10` |
| `ndcg_any@k` | session, turn | same | Binary relevance as in the official script; our authority-graded NDCG (evaluation §3) does not apply to this dataset |
| Per question type | session | 5, 10 | The temporal and knowledge-update types are where supersession and time matter |

Abstention questions are excluded from retrieval metrics, as officially. Results per split (S,
then M) and per ingestion variant (official-compatible: user turns only; engine-native: both
roles; long-turn splitting on or off).

Baselines, all on the same machine and data revision:

| Baseline | What runs |
| --- | --- |
| Lexical only | agent-memory with the vector and graph generators disabled (FTS5 BM25 over gists, plus details with `deep`) |
| Vector only | agent-memory with only the vector generator (the default embedding model, binary codes plus rerank) |
| Hybrid (P1a) | Lexical + vector + graph, weighted RRF, factors T, C, S, B |
| Full pipeline | From P1b (activation, salience) and P2 (extraction from captured episodes) as they land |
| Official reference | The repository's `flat-bm25` and `flat-gte` retrievers run unchanged, to anchor our numbers to published ones |

Gate-like target to watch (not a gate): hybrid at least as good as the better of lexical-only and
vector-only on session `recall_all@10`, mirroring the S3 paraphrase gate. The first retrieval
baseline of the search layer (outside the engine, evaluation §6.1) met it overall (0.842 against
0.821 for vector alone) but not on multi-session questions (0.678 against 0.736), and found the
frequent-term floor and the absent-term rule missing from the design (storage §10.3). Through the
engine (E2, evaluation §6.2) the calibrated hybrid meets it overall (0.881 against 0.826 for vector
alone) and on multi-session questions; ablations use a bench-only generator switch, since `recall`
offers no generator choice. The calibration objective's NDCG@10 here is the official turn-level
`ndcg_any@10`.

### 3.2 QA accuracy second

- **Reader**: one fixed model, pinned by exact model id, temperature 0, a committed prompt that
  receives the `recall` text (`render: text`, the fenced memory block, `max_tokens` 4,000 and 8,000
  as two runs), the `question_date` and the question, and is told to answer "I don't know" when the
  memories do not contain the answer. No tools.
- **Judge**: the dataset's protocol unchanged: `evaluate_qa.py` with `gpt-4o` pinned to a dated
  snapshot, its per-type prompts, temperature 0, `max_tokens` 10, the `yes` substring rule; inputs
  as the `{question_id, hypothesis}` JSONL it expects.
- **Report**: overall accuracy, per question type, and abstention accuracy separately; the same
  reader on the oracle file (upper bound) and with full context where it fits the reader's window
  (S only), next to every retrieval baseline above (evaluation §6).
- Recorded with every run: data revision and file hashes, engine commit and features, embedding
  model revision, reader and judge model ids, prompts, seeds, token counts and cost.

## 4. What the engine needs, step by step

| Step | Needs | Phase | Status |
| --- | --- | --- | --- |
| Create 500 stores per split | `agent create` (admin) | P0 | Specified |
| Write turns at their historical time | Virtual clock in the bench; `remember` with tags; `meta.session` | P1a | Specified (S1 covers back-dating; the bench owns the clock) |
| Relay user words as `person` and assistant words as the agent's | `content_trust = person`, `act_as = agent` on an admin connection | P1a | Specified |
| Ingest at speed | Rate limits raised; group commit; embedding throughput (about 1,000 tokens/s per thread): S is about 57M tokens of history in total, M about 750M, before gist truncation | P1a | Budget question: M is a multi-day embedding job on one thread; run S first |
| Ranked list with tags | `recall` with `include.memories`, k ≤ 100, `Memory.tags` | P1a | Specified (k ≤ 100 covers k = 50) |
| Settle barrier | Pipeline drain in the bench | P1a | Specified: a bench-only engine control, `PipelineControl` (FX-01) |
| Long turns | Adapter-side splitting into several memories | P1a | Specified as the supported way (model §3.2); chunked detail embedding stays P4 (G1) |
| Episodes as retrieval units | Typed `RecallOutput.evidence` | P1b (capture) | Specified (G2) |
| Extraction (key expansion) | Worker protocol and `episode-extraction/1` | P2 | Specified |
| Abstention | Nothing in the engine: the reader decides | | By design |
| Bulk load | `agent import` of a generated `agent-memory-export/1` stream: records without `stage` enter at `received` and run the whole pipeline (embedding included), without intake rate limits | P1a | Specified (storage §14; G4) |

## 5. Gaps in the specs found while designing this

Resolved in round 7 of [REVIEW.md](../../../../docs/REVIEW.md#round-7-2026-12-02-fixture-findings);
none is open.

| Id | Gap | Resolution |
| --- | --- | --- |
| G1 | Only the gist (≤ 300 bytes for long texts) is embedded, so long chat turns lose most of their content for vector retrieval | **Resolved**: writing long content as several memories is the supported way and is documented in [model §3.2](../../../../docs/agent-memory-model.md#32-gist-and-detail); hot details are also searched lexically by default ([recall §3.1](../../../../docs/agent-memory-recall.md#31-candidate-generators)); chunked detail embedding stays a P4 option. The adapter splits long turns |
| G2 | `RecallOutput` had no typed list of the episodes (EVIDENCE) it used | **Resolved**: `repeated EvidenceSnippet evidence` (episode ref, message seq, author ref, time, score, snippet) in `RecallOutput` ([interfaces §8.2](../../../../docs/agent-memory-interfaces.md#82-recall)) |
| G3 | `meta.session` means an instance of the agent, not a conversation | **Resolved**: [architecture §2](../../../../docs/agent-memory-architecture.md#2-concepts) now says a host may use one session per conversation it relays; the adapter does |
| G4 | `agent import` did not say whether imported memories are re-embedded, linked and consolidated, or whether intake limits apply | **Resolved**: imported memories keep their exported stage; records without `stage` run the whole pipeline; import is an admin bulk path without intake rate limits ([storage §14](../../../../docs/agent-memory-storage.md#14-export-and-import)) |
| G5 | Evaluation §3 defines NDCG with authority grades; LongMemEval's relevance is binary | **Resolved**: external datasets keep their own metric definitions and each report says which it uses ([evaluation §6](../../../../docs/agent-memory-evaluation.md#6-external-datasets)) |
| G6 | `haystack_dates` carry no time zone; the engine stores UTC | Adapter choice, no spec change: read as UTC and recorded with each run |
| G7 | Retrieval cannot "abstain": recall always returns its top k | By design: abstention is a reader property, reported in QA only |

## 6. Running it (shape, not built)

```
agent-memory-bench external longmemeval --split s --revision <hf commit> \
    --variant official|native --split-long-turns on|off \
    --generators lexical|vector|hybrid --out lme-s.json
agent-memory-bench external longmemeval --split s --qa --reader <model id> --judge gpt-4o-<snapshot>
```

The adapter can also emit each instance as a trace in this directory's format (remember steps with
tags, a clock per session, one recall step whose `active` set is the evidence turns), so the same
harness code scores fixtures and the external set; those generated traces are never committed
(size and data terms).
