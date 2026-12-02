# LongMemEval-S baseline: the agent-memory search layer

Status: retrieval results of 2026-12-02; QA pending Haiku runs. Question: how well does the search
layer prototyped in the spikes (FTS5 lexical shape of storage §10.3, centred binary codes with
k' = 1,600 and an exact rerank, RRF fusion of recall §3.2) retrieve LongMemEval-S evidence under the
benchmark's official retrieval protocol, next to the paper's published retrievers? And are the
reader and judge batches for the QA step ready and proven? Folder `spikes/lme-baseline/`
(standalone Python project); how to rerun everything and the sub-agent instructions:
[README.md](README.md).

**Verdict: the designed hybrid retrieves well on S and beats both of its generators on the
headline metric, but one rule of the lexical design misfires on small stores; the QA batches are
built and the dry run passes.**

| Key result (LongMemEval-S cleaned, 419 scored questions, official metrics) | Value |
| --- | --- |
| **Hybrid as designed** (FTS5 shape + centred codes k' = 1,600 + RRF k = 60), turn granularity: turn R_all@5 / @10, NDCG@10 | **0.637 / 0.773**, 0.704 |
| Same, session level (official turn->session aggregation): R_all@5 / @10, R_any@10 | **0.706 / 0.842**, 0.955 |
| Hybrid as designed, session granularity (one document per session): R_all@5 / @10 | **0.871 / 0.945** (vector 0.821 / 0.912, lexical 0.807 / 0.850) |
| Vector alone (granite 97M; codes = exact search at this store size) / lexical alone as designed, session R_all@10 | 0.821 / 0.628 |
| Hybrid >= the better generator on session R_all@10 (longmemeval.md §3.1 target) | Holds overall (+2.1 points over vector); fails on multi-session questions (0.678 vs 0.736) |
| Frequent-term rule (2 % of rows, storage §10.3) on 200-300-row stores | Lexical lists median 8 items; costs the hybrid 7.9 points @5 and 3.2 @10 (rule off: 0.785 / 0.874) |
| Official `flat-bm25` on the same data, session R_all@10 | 0.644 (FTS5 BM25 with Porter: 0.807) |
| Paper baselines (LongMemEval_M, not S): Stella V5 1.5B / Contriever / BM25, R@10 round; session | 0.784 / 0.747 / 0.538; 0.794 / 0.823 / 0.710 (Table 9); not directly comparable (§4.4) |
| QA batches | hybrid 20 files (2.76M tokens), oracle 20 (3.51M), fullctx_sample 2 (3.88M); dry run PASS; est. ~$2.8 at Haiku 5.5 list prices for one call per question |
| QA accuracy | Pending the Haiku runs |


## 1. Method and environment

| Item | Value |
| --- | --- |
| Data | Hugging Face `xiaowu0162/longmemeval-cleaned` at revision `98d7416c24c778c2fee6e6f3006e7a073259d48f` (2025-09-19): `longmemeval_s_cleaned.json` sha256 `d6f21ea9d60a0d56f34a05b609c79c88a451d2ae03597821ea3d5a9678c3a442` (277,383,467 bytes), `longmemeval_oracle.json` sha256 `821a2034d219ab45846873dd14c14f12cfe7776e73527a483f9dac095d38620c` (15,388,478 bytes); both equal the LFS oids. Licence tag MIT; the ShareGPT and UltraChat filler sessions' own terms are not verified (longmemeval.md §1). Kept in `data/` (git-ignored), never redistributed |
| Official code | `xiaowu0162/LongMemEval` at commit `9e0b455f4ef0e2ab8f2e582289761153549043fc` (2026-05-11), MIT. Read, not run: `run_retrieval.py` and `eval_utils.py` (protocol, ported line by line to `py/common.py`), `run_generation.py` (reader template), `evaluate_qa.py` (judge prompts). The validator parses the two template files with `ast` to check the copies |
| Embedding | granite-embedding-97m-multilingual-r2, revision `835ad14087e140460703cf0fae09f97d469d65c2`, `onnx/model.onnx` f32 (sha256 `68e592b1…`) from `spikes/embed-candle/models`, onnxruntime 1.32.0, tokenizers 0.23.3; CLS pooling, L2 normalisation, no prefixes, truncation at 512 tokens. Parity with the sentence-transformers reference on S-2's 100 texts: min cosine 0.9999998 |
| Lexical | SQLite 3.53.1 (Python 3.13.18 `sqlite3`; S-6 used the bundled 3.54.1, same FTS5 tokenizer and `bm25()`), FTS5 `porter unicode61 remove_diacritics 2`, contentless, `rank` = `bm25(1.0, 0.6)` |
| Python | 3.13.18, numpy 2.5.5, onnxruntime 1.32.0, tokenizers 0.23.3, rank_bm25 0.2.2 (`requirements.txt`) |
| Machine | Intel Xeon @ 2.10 GHz, 4 vCPU, 15 GiB, shared with spike S-6's 1M run (the embedding here started niced when S-6's embedding finished; see §6 for the memory incident it caused). No timing is reported, so the load does not affect any number |

## 2. Data and stores

| Fact | Value |
| --- | --- |
| Questions | 500: multi-session 133, temporal-reasoning 133, knowledge-update 78, single-session-user 70, single-session-assistant 56, single-session-preference 30; 30 abstention (`_abs`) |
| Retrieval-scored questions | **419** = 500 - 30 abstention - 51 without a user evidence turn (official skip rules; all 51 are single-session-assistant questions, whose evidence is an assistant turn; 5 single-session-assistant questions do have a user evidence turn and are scored) |
| History per question | 38-62 sessions (median 48); 197-305 user turns (median 243) |
| Deduplication | 23,867 session references -> **19,195 unique session ids**; identical content and identical `has_answer` labels wherever an id repeats (checked), so each unique session is embedded once: **99,053 unique user turns** (of 122,416 references) and 19,195 session documents |
| Tokens embedded (granite tokenizer) | user turns 4.78M after truncation (5.31M before; 542 turns over 512 tokens), session documents 4.49M (5.15M; 1,010 over 512), questions 9.9k |
| Dates | `haystack_dates` parse as `YYYY/MM/DD (Day) HH:MM`, weekday consistent; **211 of 500 S histories are not in date order in the file** (longmemeval.md §1.1 says S is sorted): stores and prompts sort by parsed date, ties in file order |

Stores: one per question, holding only that question's history, rows in chronological order
(rowid = time order, so the frequent-only window's "newest" is meaningful). Corpus and ids exactly
as `run_retrieval.py`: user turns only; turn granularity with ids `<session>_<1-based index among
all turns>` (`answer` -> `noans` for turns without `has_answer` in evidence sessions), scored at
turn level and with `evaluate_retrieval_turn2session` at session level; session granularity with one
document per session (user turns joined by a space). Query: the question alone. Metrics:
`recall_any@k`, `recall_all@k`, `ndcg_any@k` (binary relevance, the repository's DCG that discounts
rank 2 by log2(2) = 1) for k = 1, 3, 5, 10, 30, 50, averaged over the 419 questions.

Centring mean for the codes: **S-6's**, the mean granite vector of S-6's 100k scale store
(`spikes/search-scale/data/wiki/c100k.f32`, all rows, as S-6's `Space::fit`; norm 0.834, cosine
0.997 with the NQ-passage mean), saved in `out/granite_mean_s6.json`: a per-model constant, as
storage §10.3 specifies, not a per-corpus estimate.

## 3. Retrieval: what runs

| Row | What it is |
| --- | --- |
| **Lexical, as designed** | FTS5 BM25 with the frequent-term shape of storage §10.3 / recall §3.1: query terms lower-cased, quoted, OR-ed (<= 24); a term in more than 2 % of the store's rows is left out of the `MATCH` when a rarer term remains, the top 4 x 50 = 200 candidates are then scored by BM25 over **all** query terms (taken from FTS5 itself: the exact version of the core-side completion), frequent-only queries take the newest 2,000 matches; returns at most 50. Terms absent from the store are dropped first (see finding 2) |
| **Vector, as designed** | granite query embedding; centred 1-bit codes (sign of v - mu, mu = S-6's mean), Hamming top k' = 32 x 50 = 1,600, exact f32 rerank, top 50 |
| **Hybrid, as designed** | Weighted RRF of those two lists, k = 60, w_L = w_V = 1.0 (recall §3.2; no graph generator, no multipliers: every memory would score T = C = S = 1 here), cut at recall's k = 50 |
| Hybrid, frequent-term rule off | The same with the lexical list = the unwindowed FTS5 BM25 top 50 |
| Full-ranking references | The official protocol ranks every store item: FTS5 BM25 over all terms (matched rows by score, then the rest newest first), exact cosine, RRF over both full rankings |
| Official flat-bm25, same data | `run_retrieval.py`'s `flat-bm25` reproduced exactly: `rank_bm25.BM25Okapi` over `doc.split(" ")`, query `question.split(" ")`, `np.argsort(scores)[::-1]` |

The "as designed" rows are scored on the list the generator returns (at most 50 items; a shorter
list counts the missing ranks as misses), which is what `recall` would hand a reader
(longmemeval.md §2.3). Turn level and k <= 50 is where they are comparable to the full-ranking rows;
session level @30/@50 is near-trivial on S anyway (a history has 38-62 sessions, so a full ranking
reaches recall 1.0 at @50).

## 4. Retrieval results

Means over the 419 scored questions. "Session (from turns)" is the official turn->session
aggregation of the turn ranking (`evaluate_retrieval_turn2session`). All metrics for every k,
level and row, per type, and the diagnostics: `out/retrieval.md` and `out/retrieval.json`.

### 4.1 Turn granularity (user turns, the paper's round keys)

| Row | Turn R_all@5 | Turn NDCG@5 | Turn R_all@10 | Turn NDCG@10 | Session (from turns) R_all@5 | NDCG@5 | R_all@10 | NDCG@10 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Lexical, as designed | 0.575 | 0.631 | 0.611 | 0.641 | 0.606 | 0.635 | 0.628 | 0.642 |
| Vector, as designed | 0.549 | 0.592 | 0.721 | 0.637 | 0.671 | 0.622 | 0.821 | 0.656 |
| **Hybrid, as designed** | **0.637** | **0.672** | **0.773** | **0.704** | **0.706** | **0.684** | **0.842** | **0.717** |
| Hybrid, frequent-term rule off | 0.663 | 0.687 | 0.811 | 0.726 | 0.785 | 0.714 | 0.874 | 0.735 |
| Lexical, full ranking (FTS5 BM25) | 0.644 | 0.684 | 0.764 | 0.718 | 0.711 | 0.696 | 0.807 | 0.724 |
| Vector, full ranking (exact) | 0.549 | 0.592 | 0.721 | 0.637 | 0.671 | 0.622 | 0.821 | 0.656 |
| Hybrid, full ranking | 0.663 | 0.687 | 0.809 | 0.726 | 0.783 | 0.713 | 0.888 | 0.739 |
| Official flat-bm25, same data (S cleaned) | 0.489 | 0.531 | 0.592 | 0.564 | 0.527 | 0.540 | 0.644 | 0.572 |
| *Paper, LongMemEval_M, Value = round, K = V:* | | | | | | | | |
| BM25 (Table 9) | 0.472 | 0.352 | 0.538 | 0.372 | | | | |
| Contriever (Table 9) | 0.589 | 0.454 | 0.747 | 0.495 | | | | |
| Stella V5 1.5B (Table 9) | 0.660 | 0.498 | 0.784 | 0.528 | | | | |
| Stella V5 1.5B (Table 3, same setting) | 0.582 | 0.481 | 0.692 | 0.512 | | | | |

recall_any (at least one evidence item retrieved), same rows: turn R_any@5 / @10: lexical 0.788 /
0.802, vector 0.838 / 0.890, **hybrid 0.888 / 0.931**, rule off 0.900 / 0.952, official BM25 0.716 /
0.804; session (from turns) R_any@5 / @10: hybrid **0.907 / 0.955**, vector 0.888 / 0.933.

### 4.2 Session granularity (one document per session)

| Row | R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@5 | R_any@10 |
| --- | --- | --- | --- | --- | --- | --- |
| Lexical, as designed | 0.807 | 0.851 | 0.850 | 0.859 | 0.938 | 0.945 |
| Vector, as designed | 0.821 | 0.841 | 0.912 | 0.864 | 0.931 | 0.971 |
| **Hybrid, as designed** | **0.871** | **0.895** | **0.945** | **0.911** | **0.959** | **0.986** |
| Hybrid, frequent-term rule off | 0.890 | 0.904 | 0.947 | 0.917 | 0.964 | 0.986 |
| Lexical, full ranking (FTS5 BM25) | 0.869 | 0.888 | 0.926 | 0.900 | 0.957 | 0.974 |
| Vector, full ranking (exact) | 0.821 | 0.841 | 0.912 | 0.864 | 0.931 | 0.971 |
| Hybrid, full ranking | 0.890 | 0.904 | 0.947 | 0.917 | 0.964 | 0.986 |
| Official flat-bm25, same data (S cleaned) | 0.742 | 0.772 | 0.823 | 0.794 | 0.888 | 0.926 |
| *Paper, LongMemEval_M, Value = session, K = V:* | | | | | | |
| BM25 (Table 9) | 0.634 | 0.516 | 0.710 | 0.540 | | |
| Contriever (Table 9) | 0.723 | 0.634 | 0.823 | 0.663 | | |
| Stella V5 1.5B (Table 9) | 0.720 | 0.594 | 0.794 | 0.615 | | |
| Stella V5 1.5B (Table 3, same setting) | 0.706 | 0.617 | 0.783 | 0.638 | | |

Paper source: Di Wu et al., *LongMemEval*, ICLR 2025, arXiv 2410.10813v2
([HTML](https://arxiv.org/html/2410.10813v2)), Table 9 (appendix E.2, "A comparison between three
retrievers", K = V rows) and Table 3 (Stella V5, K = V rows). The two tables disagree on Stella's
K = V rows (round R@5 0.660 vs 0.582; their K = V + fact rows agree), so both are listed.

At session granularity the frequent-term rule costs little (0.945 vs 0.947 @10): with 38-62 rows
per store most queries become frequent-only and the window holds every match (finding 2). Here too
the hybrid beats both generators (R_all@10 0.945 vs 0.912 vector, 0.926 full FTS5 BM25).

### 4.3 Per question type (session level from the turn ranking, R_all@5 / R_all@10)

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Lexical, as designed | 0.922 / 0.922 | 0.800 / 0.800 | 0.533 / 0.600 | 0.405 / 0.421 | 0.583 / 0.622 | 0.722 / 0.722 |
| Vector, as designed | 0.922 / 0.953 | 1.000 / 1.000 | 0.800 / 0.900 | 0.488 / 0.736 | 0.583 / 0.748 | 0.833 / 0.931 |
| **Hybrid, as designed** | 0.969 / 1.000 | 0.800 / 1.000 | 0.867 / 0.933 | 0.504 / **0.678** | 0.661 / 0.827 | 0.819 / 0.958 |
| Hybrid, frequent-term rule off | 0.984 / 1.000 | 1.000 / 1.000 | 0.800 / 0.833 | 0.587 / 0.777 | 0.764 / 0.850 | 0.958 / 0.972 |
| Lexical, full ranking | 0.969 / 0.984 | 0.800 / 1.000 | 0.600 / 0.667 | 0.504 / 0.669 | 0.709 / 0.780 | 0.875 / 0.972 |
| Official flat-bm25 | 0.828 / 0.859 | 0.600 / 0.600 | 0.400 / 0.667 | 0.289 / 0.421 | 0.551 / 0.638 | 0.667 / 0.833 |

### 4.4 Findings

1. **The hybrid does what the design expects on the headline.** Session R_all@10 (from turns)
   0.842 against 0.821 for vector alone and 0.628 for lexical as designed (0.807 for full FTS5
   BM25), so longmemeval.md §3.1's "gate-like target" (hybrid at least as good as the better single
   generator on session `recall_all@10`) holds; at turn level the gain is larger (R_all@5 0.637
   against 0.575 / 0.549). It is not uniform: on **multi-session questions the designed hybrid is
   below vector alone** (0.678 vs 0.736 @10), because the lexical list it fuses is short and noisy
   (finding 2): a lexical-only item at rank 5 (1/65) outranks a vector-only item at rank 10 (1/70).
2. **The frequent-term rule misfires on small stores (a design finding).** Storage §10.3 calls a
   term frequent above 2 % of the store's rows, with no floor. A LongMemEval store holds 197-305 user
   turns, so "frequent" means "in more than 4-6 rows", which covers most content words of a
   question; candidates then come only from the rarest terms. The designed lexical list has a
   median of **8 items** (mean 9.3; under 10 for 335 of 500 questions, under 5 for 106), against a
   median of 218 matching rows. Cost: lexical session R_all@10 0.628 vs 0.807 unwindowed (-17.9
   points), and in the hybrid -3.2 points @10 and **-7.9 points @5** (0.706 vs 0.785), -9.9 on
   multi-session @10. With one document per session (38-62 rows) the threshold is 0 or 1 row: 391
   of 500 queries become frequent-only (harmless: the window holds every match) and the other 109
   return 1-4 rows. A second edge: a query term absent from the store has a document count of 0,
   which the literal rule counts as "non-frequent", making the query "mixed" with a `MATCH` over
   absent terms only: an empty list for 5 questions at turn level and 160 at session level. This
   spike drops absent terms first (the sensible reading); the spec should say so. The 2 % rule was
   sized for 100k-1M stores (S-6), where the unwindowed query costs 95 ms p50 at 100k (~72k matched
   rows, ~1.3 us per match); at that rate a store of a few thousand rows runs the plain query
   within the 8 ms budget. Suggested (for the owner, not edited here): a floor on the frequent
   threshold (e.g. `max(2 % of rows, N)` documents, so small stores run the plain query) and
   "terms absent from the store are ignored".
3. **The vector path is exact here, by construction.** k' = 1,600 exceeds every per-question store
   (at most 305 turns), so the centred codes select the whole store and the rerank is exact cosine;
   the run asserts that the code path's top 50 equals exact search for all 500 stores. The S-6
   question (code recall at 100k-1M) does not arise per question at S size. For scale: with k' =
   100 (a third of a store) code recall@50 against exact is 0.896 centred and 0.896 uncentred; k' =
   200: 0.993 / 0.996. Centring buys nothing at these sizes (k' is a third of the store or more);
   its gain is where k' is a small fraction of a large store (S-6: 100k-1M rows).
4. **granite (97M) is the weaker generator at the top ranks.** Vector alone trails full FTS5 BM25 at
   turn R_all@5 (0.549 vs 0.644) and NDCG@5 (0.592 vs 0.684), and only overtakes on the deeper
   session-level recall (R_all@10 0.821 vs 0.807; R_any@10 0.933 = 0.933). LongMemEval questions
   reuse the user's own words, which favours BM25; the paper finds the opposite ordering for
   Contriever and Stella against BM25 on M.
5. **FTS5 tokenization matters.** The official `flat-bm25` (whitespace tokens, punctuation attached,
   no stemming) is far below FTS5's BM25 on the same stores: turn R_all@10 0.592 vs 0.764, session
   granularity R_all@10 0.823 vs 0.926.
6. **Against the paper.** The published retrieval numbers are on **LongMemEval_M** (500 sessions,
   about 1.5M tokens per history, original data); none are published for S. Running the official
   BM25 on S cleaned gives turn R_all@5 / @10 0.489 / 0.592 against the paper's M round numbers
   0.472 / 0.538, and session-granularity 0.742 / 0.823 against 0.634 / 0.710: S is easier, by
   2-5 points at round level and about 11 points at session level for BM25, and more where
   distractor count matters more. Within that caveat: our designed hybrid on S (turn R_all@5 / @10
   0.637 / 0.773) is in the range of Stella V5 1.5B and Contriever on M at round level (0.582-0.660
   / 0.692-0.784), and granite alone (0.549 / 0.721) is below them. At session granularity the
   designed hybrid (0.871 / 0.945) and granite alone (0.821 / 0.912) are both above the paper's M
   numbers (Stella 0.720 / 0.794, Contriever 0.723 / 0.823) by more than the ~11-point BM25 shift;
   whether that is our layer or M's 10x larger haystack weighing more on dense retrievers than on
   BM25 cannot be told from these runs. NDCG is much higher here than in the paper for every
   retriever, the official BM25 included (0.531 vs 0.352 @5 at round level), which also points at
   the haystack size rather than at the retrievers. A like-for-like comparison
   needs the same split: running `flat-contriever` / `flat-stella` on S (GPU; not done here) or our
   layer on M (750M tokens to embed: a multi-day CPU job, longmemeval.md §4).

### 4.5 Protocol differences from the paper (and from run_retrieval.py)

| Item | Paper / official | Here |
| --- | --- | --- |
| Split and data | LongMemEval_M, original release (2024) | LongMemEval_S, cleaned release (2025-09; noisy sessions removed) |
| Metric definitions | `eval_utils.py` | Same functions, ported line by line (only `np.asfarray`, removed in NumPy 2, replaced); hand-checked on a toy case |
| "Recall" in the paper's tables | Not defined in the paper; the repository's `print_retrieval_metrics.py` reports `recall_all@k` and `ndcg_any@k` | Compared as `recall_all@k`; our `recall_any@k` is in §4.1 and `out/retrieval.md` |
| Round vs turn | Paper's "round" value; the official retrieval corpus is the user turn (keys keep user-side utterances only, §5.1) | User turns; turn-level metrics compared with the paper's round rows (assumed to be turn-level) |
| Ranking length | Full ranking of the store | Full for the reference rows; the designed generators return <= 50 (lexical often fewer), scored as returned |
| Encoders | Contriever (110M), Stella V5 (1.5B), gte-Qwen2 (7B), 512-token truncation (Stella, Contriever) | granite-embedding-97m-multilingual-r2, 512-token truncation, no query instruction |
| Official BM25 tie order | NumPy 1.x `argsort` | NumPy 2.5.5 `argsort` (same call; only ties, mostly zero-score rows, can order differently) |
| Abstention and no-target questions | Skipped | Skipped (30 + 51), 419 scored |


## 5. QA: pending Haiku runs

Nothing in this spike calls a model. The batches are built and proven; accuracy goes here once
the reader and judge sub-agents have run (`py/score.py` writes `out/qa_scores.md`).

### 5.1 Reader prompts

All three conditions use the **official reader template**, copied verbatim from
`src/generation/run_generation.py` at commit `9e0b455f` (`prepare_prompt`, retrieval branch, no key
expansion, `cot=True`: the repository's default reading method "con" and the paper's default
"Chain-of-Note + JSON format", §5.1/§5.5), with the history in the official JSON session format
(`### Session i:` / `Session Date:` / `Session Content:` / `json.dumps` of the turns, `has_answer`
removed), items sorted by date, then `Current Date: <question_date>` and the question. The prompt
ends with `Answer (step by step):`.

| Condition | History | Why |
| --- | --- | --- |
| `hybrid` | Our designed hybrid ranking at turn level; each retrieved user turn expanded to its **round** (the turn and the assistant reply after it, as the official `flat-turn` reader does); the **top 10** rounds, added in rank order under a **6,000-token** history cap (4 chars/token): the round that crosses the cap is cut to fit (assistant text first, marked `[truncated]`) and filling stops | The paper finds rounds the better value granularity for RAG (§5.2, Figure 5) and top-10 better than top-5 for round values with K = V (Table 3: GPT-4o 0.670 vs 0.615 on M); GPT-4o keeps improving past 20k retrieved tokens, Llama 8B degrades past 3k, so ~6k is a middle budget for Haiku. Mean 9.48 rounds; 363 questions get all 10; 179 have one cut round |
| `oracle` | The evidence sessions only (`longmemeval_oracle.json`; identical to the S file's evidence sessions), whole sessions, both roles | Upper bound: perfect retrieval |
| `fullctx_sample` | The whole S history (every session, both roles; 126k-134k tokens) for 30 questions drawn with `random.Random(20261202).sample(sorted ids, 30)`: 9 multi-session, 8 knowledge-update, 5 single-session-assistant, 4 single-session-user, 4 temporal-reasoning, 0 preference; 3 abstention | No-memory long-context baseline |

Evidence actually inside the `hybrid` prompts (the 419 retrieval-scored questions): at least one
evidence turn for **93.1 %**, all evidence turns for 75.9 %, all evidence sessions touched for
77.8 %. QA accuracy on `hybrid` is bounded by that, and `oracle` shows the reader's ceiling.

### 5.2 Batches (`batches/manifest.json`)

| Condition | Questions | Files | Approx. tokens per file (min / mean / max) | Tokens per prompt (median, max) | Input tokens, total | Output tokens (planning: 350 per answer) | Est. cost, one call per question |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `hybrid` | 500 | 20 (`hybrid_01`-`hybrid_20`) | 116k / 138k / 147k | 5.9k, 6.1k | **2.76M** | 175k (max 400k at 800 each) | $0.36 |
| `oracle` | 500 | 20 (`oracle_01`-`oracle_20`) | 36k / 176k / 319k | 6.9k, 28.4k | **3.51M** | 175k | $0.44 |
| `fullctx_sample` | 30 | 2 (25 + 5) | 641k and 3,240k | 130k, 134k | **3.88M** | 10.5k | $1.97 |
| Judge pass (all three) | 1,030 items | 21 (50 each) | ~26k | ~0.5k | **0.54M** (est.) | ~10k | $0.06 |
| **Total** | | | | | **10.7M** | ~0.37M | **~$2.83** |

Tokens are characters / 4 (the owner's rule; Claude's tokenizer will count somewhat more on the
JSON-heavy text). Prices: Claude Haiku 5.5 (`claude-haiku-5-5`) list prices from the claude-api
reference (cached 2026-11-03): $0.10 / $0.50 per MTok in / out for prompts up to 100K tokens,
$0.50 / $2.50 beyond (every `fullctx_sample` prompt is beyond). They assume one model call per
question, as the official runner makes. **A sub-agent harness re-sends its context on every tool
call**, so the input it bills is larger: with ~20k tokens of harness context per sub-agent and one
call per 20,000-character page, about **35M (hybrid), 39M (oracle) and 75M (fullctx) input tokens
with one sub-agent per question**, and about 4x that (132M, 175M) with one sub-agent per batch file,
before prompt caching (`est_agent_input_tokens` in the manifest). Hence the README recommends one
reader sub-agent per question: cheaper, and each question is answered in isolation as officially.
Claude Haiku 4.5 (200K context) would also fit every prompt, but `fullctx_sample` prompts plus
harness context come close to its limit.

### 5.3 Dry run (no LLM): `py/validate_pipeline.py` -> PASS (`out/dry_run.json`)

| Check | Result |
| --- | --- |
| Templates | The reader template and the judge prompts of all 6 question types and the abstention variant are string literals of the pinned `run_generation.py` / `evaluate_qa.py` (parsed with `ast`) |
| Batch files | 42 files parse; 25 rows each (remainders 25 and 5 for `fullctx_sample`); ids unique and exactly the condition's set (500 / 500 / the recomputed seeded 30); token counts equal the manifest; hybrid history <= 6,000 tokens; every prompt within the reader's context |
| Prompts (1,030) | Exactly the template around a history that parses block by block into **verbatim dataset turns** of that question (S file; oracle file for `oracle`), dates and chronological order checked; hybrid blocks are rounds of the top-10 ranked turns (179 cut rounds, at most one per prompt); oracle = exactly the evidence sessions; fullctx = exactly the whole history. No `has_answer` or other label field; **no gold answer in the prompt outside the history** (0 cases). The gold answer string does appear inside the history of 451 prompts, as evidence the user or assistant actually wrote (it is the answer's source) |
| Negative controls | A planted `has_answer` flag, a gold answer added to the frame, an edited turn and a wrong question date are each caught |
| Resume and status | With 10 of 25 answers of one batch saved, a malformed answer file and a stray temp file planted, `status.py` reports partial 10/25, malformed, the temp file, missing for the rest, exit code 1; after completing only what was missing it reports all done, exit 0 |
| Synthetic run | Answers: gold for every other question, "I don't know." for the rest (saved through `agent_io.py`, one batch through the CLI); `make_judge_batches.py` builds the official judge prompt for each of the 1,030 items (abstention template for `_abs`); synthetic labels (yes = gold answer on a normal question or "I don't know." on an abstention question) through `agent_io.py`; `score.py` reproduces the expected accuracies exactly: hybrid 250/500, oracle 250/500, fullctx_sample 14/30, abstention 15/30, 15/30, 1/3, per type too; Cohen's kappa against a second label set with every 7th label flipped: 0.714557 expected and scored (n = 1,030, 147 flipped) |

### 5.4 Results

Pending the Haiku reader and judge runs (README "QA runs with Haiku sub-agents"). `py/score.py`
writes overall, per-type, task-averaged and abstention accuracy per condition with 95 % Wilson
intervals, and Cohen's kappa between two judge runs, to `out/qa_scores.json` / `.md`; the table
goes here. For reference, the paper (Figure 3b, original data, GPT-4o judge) with Chain-of-Note:
GPT-4o 0.924 with the evidence sessions only (oracle) and 0.640 with the whole S history; Llama 3.1
8B 0.710 / 0.420 (without Chain-of-Note: GPT-4o 0.870 / 0.606).

## 6. Problems and caveats

- **Not the paper's split.** All published retrieval baselines are on LongMemEval_M with the
  original data; ours are on S cleaned. The official BM25 run on S anchors the shift (§4.4,
  finding 6); no dense baseline (Contriever, Stella) was run on S (needs a GPU or hours of CPU).
- **The paper's tables disagree** on Stella's K = V rows (Table 3 vs Table 9); its "Recall" is
  undefined (taken as `recall_all`, as the repository's print script reports).
- **The dataset card's claim that S histories are time-sorted does not hold for 211 of 500**
  (cleaned release); everything here sorts by parsed date. longmemeval.md §1.1 should say so.
- **The design's frequent-term rule** needs a small-store floor and an explicit rule for absent
  terms (finding 2); the "as designed" lexical and hybrid rows measure the rule as written (with
  absent terms dropped).
- **Haiku sub-agents are not the official runner**: no temperature control, a harness system
  prompt, answers read page by page through a tool, the reader told to stay under ~600 words
  instead of `max_tokens` 800, and a Haiku judge instead of `gpt-4o-2024-08-06`. Judge agreement
  (kappa between two runs) is built in; agreement with GPT-4o is not measured.
- **Data terms.** MIT tag on the release; the ShareGPT and UltraChat filler sessions' terms are
  unverified, so no number here should be published before the owner checks them
  (longmemeval.md §1). Nothing from the dataset is committed: batches, answers and judge files are
  git-ignored.
- **Shared machine, and an incident.** S-6's 1M run shared the machine. The embedding here waited
  for S-6's embedding to finish, ran niced and was set to pause during S-6's timed sections, but it
  did not check memory: at 19:08:49 the session's shared memory cgroup ran out, the kernel's OOM
  killer (invoked by one of this spike's four ~1 GB embedding processes) **killed S-6's `vec` 1M
  recall run** (10.6 GB resident) right after its build phase, and S-6's `after_1m.sh` stopped
  there (its timed latency and lexical re-time did not run). S-6's data is intact; the coordinator
  was told at once, and `after_1m.sh` can simply be re-run now that this spike's embedding is done
  (S-6's `vec` needs about 11 GB and should run alone). No number here depends on timing, so the
  load affects none of them.


## 7. Reproduction

See [README.md](README.md): `download.sh`, `py/prep.py`, `py/s6_mean.py`, `embed_all.sh`, `py/retrieve.py`,
`py/tables.py`, `py/make_batches.py`, `py/validate_pipeline.py`, then the sub-agent runs, `py/status.py`,
`py/make_judge_batches.py` and `py/score.py`. Results: `out/data.json` (data facts),
`out/retrieval.json` and `out/retrieval.md` (every metric, per type, diagnostics),
`out/granite_mean_s6.json`, `out/dry_run.json`. Kept for reruns (git-ignored): the downloads
(`data/raw`, 280 MB, needed by the judge and scoring steps for the gold answers), the official code
checkout, the work files (69 MB) and the embeddings (`data/emb/{queries,turns,sessions}.f32`, 174 MB).
Deleted: the embedding shards, scratch batches and the dry-run directory (recreated by the
validator).
