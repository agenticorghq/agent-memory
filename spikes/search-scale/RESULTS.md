# Spike S-6: search at scale on real data

Status: results of 2026-12-02. Question: do the two answers storage §10.3 gave to S-3's 1M misses
(resident binary codes for vectors, AM-ADR-48; the frequent-term lexical shape, AM-ADR-47) hold on
real text embedded with the default model? Folder `spikes/search-scale/` (standalone Cargo project).

**Update, 2026-12-02 evening (follow-up run on the quiet machine).** The 1M scale set has since
been embedded in full and every 1M vector figure below is now a measurement on the real 1M vectors;
numbers that changed are marked **†**, and the extrapolations they replace are kept in §5.5. The
1M lexical re-time with 300 questions moved the mixed-question p95 from 55 to **65 ms †** (§6.2).
The vector recommendation holds; the lexical re-budget becomes ≤ 70 ms instead of ≤ 60 ms.

**Verdict: neither holds as designed; both have a measured fix, and lexical search at 1M also needs
an owner re-budget for real (mixed) questions.**

| Key result (p50 / p95 where timed) | Measured | Gate / budget |
| --- | --- | --- |
| Binary codes as designed (sign, k' = 8k), recall@50 vs exact | **0.876** at 100k, **0.848 at 1M †** (NQ questions 0.855 / 0.825 †) | ≥ 0.95 at 100k and 1M: **fail** |
| Same, its latency at 1M (POPCNT dispatched; S-3 used software popcount: 28 ms scan) | 13.5 / 17.1 ms † (real vectors) | ≤ 40 ms: pass |
| **Recommended: centred codes, k' = 32k** (same 57 B per memory) | recall **0.989** at 100k, **0.977 at 1M †** (NQ questions 0.985 / **0.969 †**); **4.4 / 5.4 ms** at 100k, **18.6 / 22.7 ms at 1M †** (real vectors) | pass / pass |
| Frequent-term shape as designed, NDCG@10 vs unwindowed (BEIR NQ, 100k passages) | **-8.64 points** (0.441 vs 0.528) | within 1 point: **fail** |
| Frequent-only H16 at 1M, as designed | 30.5 / **54.0 ms** (re-time †: 29.2 / 51.8 ms; `bm25()` counts every match per phrase) | ≤ 25 ms: **fail** |
| Real questions (mixed) H16 at 1M, as designed / unwindowed | **35.7 / 67.7 ms †** (300 questions) / 1,286 / 1,695 ms | ≤ 25 ms: **fail** |
| **Proposed lexical fix "complete"** (frequent terms dropped from the MATCH, added back to the candidates' score in the core) | **-0.35 points** NDCG@10; ≤ 6.7 ms p95 at 100k; at 1M frequent-only 4.4 / 6.3 ms †, **mixed 32.4 / 65.7 ms †** | quality pass; 1M mixed needs a re-budget to ≤ 70 ms † (or a pruning engine) |
| Hybrid (RRF) vs lexical-only, Recall@10 on NQ | +15.7 points (0.740 → 0.897); +20.8 on the paraphrase-like subset | expectation ≥ +10: holds |

Why the vector design fails: granite's embeddings are strongly anisotropic (mean vector norm 0.83,
91 of 384 sign bits ≥ 70 % one value), so raw sign codes waste capacity; centring on a per-model mean
fixes most of it at no memory cost, and 32 candidates per result cover the rest within 23 ms at 1M.
Why the lexical design fails: on real text the terms it drops still carry ranking signal (quality),
and FTS5 pays per match both for the remaining mid-frequency terms and for `bm25()`'s IDF count
(latency). The first run could only extrapolate 1M recall (the shared machine did not let the
embedding finish); the follow-up run measured it, and the extrapolation was within ±0.02 for every
variant (§5.5). Spec changes: §10 of this report.

## 1. Method and environment

| Item | Value |
| --- | --- |
| Machine | Intel Xeon @ 2.10 GHz (family 6, model 207), 4 vCPU (KVM guest, 1 thread per core), 15 GiB RAM, no swap, virtio disk (ext4), Linux 6.18.44. ISA: SSE4.2, **POPCNT**, AVX2, FMA, AVX-512 (F, BW, VL, VNNI, BF16, FP16, **VPOPCNTDQ**), AMX. L2 2 MiB per core, L3 260 MiB (as reported by the VM). Not the reference runner (8 cores, AVX2 or Apple M-series) |
| Shared machine | Three other spikes ran at the same time (a Postgres catalog spike creating thousands of schemas, a durability spike running SQLite benchmarks under LazyFS, and a libsql spike building vector indexes and embedding text); the 1-minute load average was 3-12 for most of the session |
| Load gate | Every timed section waits until the 1-minute load average is < 1.5 (`wait_for_quiet` in `src/lib.rs`, checked every 10 s) and records it (`load1` in `out/*.json`). This spike's own embedding processes were paused with `SIGSTOP` around timed runs, and only when the other spikes used less than 1.2 cores (`timed_queue.sh`, `py/others_cpu.py`); a section that could not get quiet within 5 minutes gave up and was retried later (the lexical runs keep finished query sets) |
| Rust | 1.97.0 stable, release profile (thin LTO, 16 codegen units), **default x86-64 target** (no `target-cpu=native`). The POPCNT instruction is used through runtime dispatch (`is_x86_feature_detected!("popcnt")` + `#[target_feature(enable = "popcnt")]`), as a shipped binary would; the scalar fallback is what the default target compiles `count_ones()` to (S-3 measured that) |
| Crates | `rusqlite =0.43.0` (bundled SQLite 3.54.1, FTS5), `rayon =1.12.0` (recall experiments and HNSW build only; every timed query runs on one thread), `hnsw_rs =0.3.5` (pure Rust, `default-features = false`), `serde_json =1.0.154` |
| Embedding | granite-embedding-97m-multilingual-r2, revision `835ad14087e140460703cf0fae09f97d469d65c2`, `onnx/model.onnx` (f32, sha256 `68e592b1…`) from `spikes/embed-candle/models`, run by onnxruntime 1.32.0 (Python), tokenizers 0.23.3; CLS pooling, L2 normalisation, no prefixes, truncation at 512 tokens. Against the S-2 reference (sentence-transformers, f32) on its 100 fixture texts: **min cosine 0.9999998** (`py/embed.py --check`) |
| Python | 3.13.18 in `.venv` (onnxruntime 1.32.0, tokenizers 0.23.3, numpy 2.5.5, pyarrow 26.0.1); downloaded data in `data/raw/<source>/`, every script run with `python -I`, paths passed as arguments |

## 2. Data

| Set | Source, revision, licence | Construction | Size |
| --- | --- | --- | --- |
| **Quality set** (labels) | BEIR NQ: Hugging Face `BeIR/nq` rev `b7253e6c379163d024ddb1d6948152a91a2e3b46` (corpus 2,681,468 passages, 3,452 test queries) and `BeIR/nq-qrels` rev `519acd4e48bb3e5da22b2b888ce36c614f4f2bc9` (`test.tsv`, 4,201 judgements). Licence: CC BY-SA (dataset card: CC BY-SA 4.0; the text is English Wikipedia, CC BY-SA 3.0) | `py/prep_nq.py`: every passage judged relevant (4,201), hard negatives (30,645: up to 10 other passages of the same Wikipedia article as a relevant passage, nearest by passage id), and 65,154 uniformly random passages; rowid order is a seeded random permutation, so relevance carries no recency signal. Lexical row: `text` = passage, `search_extra` = article title (weights 1.0 / 0.6, recall §3.1); embedded text: `title + " " + passage` | 100,000 passages, median 421 bytes (p90 948), mean 112.8 tokens; 3,452 queries, all judged |
| **Scale set** (memory-like) | Simple English Wikipedia `20231101.simple`: Hugging Face `wikimedia/wikipedia` rev `b04c8d1ceb2f5cd4588862100d08de323dccfbaa`. Licence: CC BY-SA (card tags CC BY-SA 3.0 and GFDL) | `py/prep_wiki.py`: paragraphs split into sentences (end punctuation + space + capital, digit or quote), kept if 45-300 bytes, ≥ 4 words and ending in `.`, `!` or `?`; exact duplicates (case-folded) removed (1,750,365 left); a seeded sample of 1,001,000 kept in dump order (page ids grow roughly with creation time, so rowid order is a plausible time order); 1,000 held out as queries. The 100k store is every 10th row of the 1M store, order kept | 1,000,000 sentences, median 83 bytes (p10 52, p90 153), mean 22.3 tokens; 1,000 held-out sentences as queries |

Downloads are checked by sha256 (`out/sources_sha256.txt`). Query sets used:

- **Vector recall** (scale set): the 1,000 held-out sentences (same distribution as the corpus), and
  as a second set the first 1,000 NQ test questions (question-shaped queries against
  sentence-shaped memories). Ground truth: exact top-100 by cosine (brute force, f32).
- **Lexical latency** (scale set): derived from the real NQ query log (3,452 Google questions),
  tokenised as the core does (lower-cased alphanumeric runs, deduplicated, ≤ 24 terms, quoted and
  OR-ed) and classified against each store's own frequent-term set: *mixed* (the questions as
  they are), *rare-only* (each question's non-frequent terms), *frequent-only, derived* (each
  question's frequent terms when it has two or more: "who is the president of the united states"
  gives `is the of`), and single frequent terms by document-frequency band. No NQ question is
  frequent-only on the scale set (66-68 frequent terms there, almost all function words).
- **Lexical quality** (quality set): all 3,452 NQ test questions with their judgements; classes are
  computed against the quality store (29 questions are frequent-only there, 3,423 mixed).

### 2.1 Embedding time (first run stopped at 180k; the follow-up run completed 1M)

Measured before committing: onnxruntime f32 on this VM gave 161 sentences/s with one process of 4
threads and 59 sentences/s with one process of 1 thread (batches of 2,048 padded tokens), so four
1-thread processes were used (`embed_all.sh`), about 1,320 tokens/s each. Estimate on a quiet
machine: NQ subset (11.3M tokens) 36 min, scale set (22.3M tokens) 70 min, together about 1.8 h, so
the full-length 1M set was started.

The machine was not quiet: other spikes kept 2-4 of the 4 vCPUs busy for most of the session, this
spike's own timed runs had to pause the embedding to get the load under 1.5, and the NQ subset alone
took 2 h 15 min of wall time. By the end of the time-box the scale set had **180,000 embedded rows**
(the 100k store plus the first 80,000 of the other 900,000), not 1M. Consequences, stated where they
apply: recall is measured at 100k and 180k and **estimated** at 1M (§5.1); 1M latency is measured on
the real 100k vectors tiled ten times (scan and rerank costs do not depend on the values); 1M
lexical numbers are complete (they need no embeddings). The embedding resumes where it stopped
(the four `data/wiki/crest.f32.<k>` shards hold their first 20,000 rows each; re-running the
`shards data/wiki/corpus_rest.jsonl text data/wiki/crest.f32` step of `embed_all.sh` and its final
merge takes ~65 min on a quiet machine), after which `vec --corpus data/wiki/c1m.f32 --phases
recall` gives the measured 1M recall.

**Follow-up run †.** Once the other spikes had finished, `resume_1m.sh` resumed the four shards on
the quiet machine (18:05-19:02): 820,000 rows in 56 min, ~61 sentences/s and ~1,470 tokens/s per
1-thread process, which confirms the quiet-machine estimate. `after_1m.sh` then measured recall,
H17 latency and the lexical re-time on the real 1M vectors. Its first attempt was killed by the
kernel at 10.6 GB RSS while another job's embedders started beside it; the cause was in this
spike's ground-truth code (`exact_topk` collected its 100 results in place, which kept each query's
1M-entry scratch buffer, 8 MB, alive: 1,000 queries × 8 MB), plus a second full-size copy when
loading the vectors. Both were fixed (`src/lib.rs`); the rerun peaked at 2.3 GB.

## 3. Vector path (H17): method

`src/bin/vec.rs`. The corpus vectors are loaded into `memory_vectors` exactly as the DDL of storage
§7.4 (rowid table, `rid` primary key, f32 `vec` blob, 48-byte sign `code` blob; the FK to
`memories` is dropped since this spike has no `memories` table there), 10,000 rows per transaction,
then checkpointed. The resident index is built the way the design builds it on open: a sequential
`SELECT rid, code FROM memory_vectors` into a `Vec<u64>` (6 words per code).

Variants (all scored against the exact top-50 by cosine; candidates reranked exactly by the f32
vectors):

| Variant | Resident bytes per memory | What it is |
| --- | --- | --- |
| `sign` (the design) | 57 (48 code + 8 rid + 1 flags) | Sign of each dimension, Hamming distance by popcount, k' smallest distances (counting selection over distances 0-384), then the PK rerank |
| `centred` | 57 (+ 1.5 KB per space: the mean vector) | Sign of `v - mean`, the mean estimated from a 100k sample of the store; same scan |
| `centred_xmean` | 57 | The same with the mean of the *other* corpus (NQ passages for the scale set): a mean fixed per model rather than per store |
| `adc1` | 57 | Asymmetric distance on the centred codes: the f32 query scores each code through 48 byte tables of 256 entries (`q_i · E|v_i - mean_i|` per bit), a full scan of 48 lookups per code |
| `centK1+adc1` | 57 | Two stages on the same codes: centred Hamming top K1, ADC rescoring of those K1, top k', PK rerank |
| `2bit` | 105 (96 + 9) | Two bits per dimension (quartiles of the centred values, level means as reconstruction), ADC full scan with 96 byte tables |
| `centK1+2bit` | 153 (57 + 96) | Centred Hamming top K1, 2-bit ADC rescoring of those K1, top k', PK rerank |
| `centK1+int8` | 441 (57 + 384) | Centred Hamming top K1, int8 (per-dimension scale) dot product in memory, top k', PK rerank (option b) |
| `int8full` | 393 | int8 full scan (reference for option b) |
| HNSW (`hnsw_rs`) | ≈ 4.4 KB measured (own f32 copy + graph) | M = 16, ef_construction = 200, parallel build on 4 threads, ef_search 64-512 (option d) |

Latency (single thread, one query at a time, 100 warm-up queries then 500 timed): the scan, the
selection, and the PK rerank in SQLite (`SELECT rid, vec FROM memory_vectors WHERE rid IN (…)`, exact
dot product in Rust, top 50). Connection: WAL, `cache_size` 32 MiB, `mmap_size` 64 MiB, warm OS page
cache. Recall: mean recall@50 over the query set (and the 5th percentile across queries).

## 4. Lexical path (H16): method

`src/bin/lex.rs`. Each store has a slim `memories` table (`rid`, `status`, `recorded_at`, `text`,
`search_extra`; the columns H16 joins and filters on) and `memory_fts` **exactly as the DDL**:
`fts5(text, search_extra, content = '', contentless_delete = 1, tokenize = 'porter unicode61
remove_diacritics 2')` filled by the `memory_fts_ai` trigger, `rank` set to `bm25(1.0, 0.6)`, and
`memory_fts_vocab USING fts5vocab(memory_fts, row)`. Rows are loaded in rid order, 1,000 per
transaction (as S-3); 1 row in 50 is staged (status 1, filtered out by H16), 1 in 20 has status 3,
the rest status 2. No `optimize`: the index keeps the segments that automerge leaves.

Shapes (all return the top 50 after the status filter):

| Shape | SQL / work |
| --- | --- |
| **Unwindowed** (H16 before §10.3) | `SELECT m.rid, f.rank FROM (SELECT rowid AS rid, rank FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT 200) f JOIN memories m ON m.rid = f.rid WHERE m.status IN (2,3,4) ORDER BY f.rank LIMIT 50`, retried at 800 and 3,200 when fewer than 50 survive and the subquery was full |
| **Windowed** (the design, §10.3) | Frequent terms (stem's document count > 2 % of rows, from fts5vocab, cached per store) dropped when a rarer term remains, then the unwindowed shape; frequent-only queries: `... MATCH ?1 ORDER BY rowid DESC LIMIT 2000` with `rank`, top 200 of those by BM25, then the same join and filter |
| Windowed, core rank | As windowed, but the frequent-only window is ranked in the core: rowids only, then each term's matches inside the window's rowid range, scored by the summed IDF of the terms present (cached document counts) |
| Budget 1 % / 2 % | Terms kept from the rarest up while their summed document counts stay ≤ 1 % (2 %) of rows, unwindowed over those; if even the rarest exceeds it, the core-ranked window |
| **Complete** (proposed fix) | Candidates from the windowed shape's cheap MATCH (rare terms, top 200 by FTS5 BM25; frequent-only: the newest 2,000 by rowid, no `bm25()`), then the dropped frequent terms' BM25 contributions added in the core from the candidates' text (fetched by primary key), with FTS5's formula (k1 = 1.2, b = 0.75, column weights, cached document counts and avgdl); the core tokenises like unicode61 and matches a term by its exact form or a common inflection of its Porter stem |

Term statistics are read once per store (`SELECT term, doc FROM memory_fts_vocab WHERE doc > ?`,
plus `sum(cnt)` for avgdl and a `term = ?` lookup per query term; the design caches these). Query
stems come from FTS5's own tokenizer through a temp FTS5 table, outside the timed path.

## 5. Vector results

### 5.1 Recall@50 against exact cosine

Mean recall@50 over 1,000 queries (5th percentile across queries in brackets). "held-out" = held-out
scale-set sentences; "NQ" = NQ questions against the same store; the last column is the NQ
passage store with NQ questions. k' = candidates before the exact rerank (400 = 8k, the design).
**The 1M columns † are measured** on the real 1M vectors against an exact brute-force top-100 (the
first run only had the 100k and 180k points and extrapolated; §5.5 compares).

| Variant | k' | 100k held-out | 100k NQ | 180k held-out | 180k NQ | **1M held-out** † | **1M NQ** † | NQ passages 100k |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `sign` (design) | 100 (2k) | 0.623 (0.38) | 0.603 (0.36) | 0.617 (0.36) | 0.599 (0.34) | **0.612 (0.32)** | **0.590 (0.30)** | 0.706 |
| `sign` (design) | 200 (4k) | 0.768 (0.52) | 0.745 (0.50) | 0.758 (0.52) | 0.738 (0.48) | **0.745 (0.46)** | **0.721 (0.42)** | 0.828 |
| **`sign` (design)** | 400 (8k) | 0.876 (0.68) | 0.855 (0.64) | 0.865 (0.64) | 0.846 (0.60) | **0.848 (0.60)** | **0.825 (0.56)** | 0.909 |
| `sign` | 800 (16k) | 0.942 (0.80) | 0.928 (0.78) | 0.934 (0.78) | 0.920 (0.74) | **0.916 (0.70)** | **0.899 (0.68)** | 0.958 |
| `sign` | 1600 (32k) | 0.977 (0.90) | 0.971 (0.88) | 0.972 (0.88) | 0.963 (0.86) | **0.958 (0.82)** | **0.946 (0.78)** | 0.984 |
| `sign` | 3200 (64k) | 0.993 (0.96) | 0.990 (0.94) | 0.991 (0.94) | 0.986 (0.94) | **0.982 (0.90)** | **0.974 (0.88)** | 0.995 |
| `centred` | 400 (8k) | 0.916 (0.76) | 0.897 (0.72) | 0.907 (0.74) | 0.891 (0.70) | **0.892 (0.66)** | **0.873 (0.64)** | 0.937 |
| `centred` | 800 (16k) | 0.967 (0.88) | 0.956 (0.84) | 0.960 (0.84) | 0.950 (0.82) | **0.948 (0.78)** | **0.934 (0.76)** | 0.975 |
| **`centred`** | 1600 (32k) | 0.989 (0.94) | 0.985 (0.92) | 0.986 (0.92) | 0.981 (0.92) | **0.977 (0.88)** | **0.969 (0.86)** | 0.992 |
| **`centred`** | 3200 (64k) | 0.997 (0.98) | 0.996 (0.98) | 0.996 (0.98) | 0.994 (0.96) | **0.991 (0.94)** | **0.988 (0.94)** | 0.998 |
| `centred_xmean` (mean of the NQ passages) | 800 (16k) | 0.968 (0.86) | 0.956 (0.84) | 0.961 (0.86) | 0.950 (0.82) | **0.948 (0.80)** | **0.935 (0.76)** | - |
| `centred_xmean` | 1600 (32k) | 0.990 (0.94) | 0.984 (0.92) | 0.987 (0.94) | 0.980 (0.92) | **0.978 (0.88)** | **0.970 (0.86)** | - |
| `adc1` (full scan) | 400 (8k) | 0.917 (0.78) | 0.906 (0.76) | 0.904 (0.74) | 0.895 (0.72) | **0.861 (0.64)** | **0.855 (0.64)** | 0.947 |
| `adc1` (full scan) | 800 (16k) | 0.972 (0.90) | 0.964 (0.88) | 0.961 (0.86) | 0.956 (0.84) | **0.932 (0.78)** | **0.927 (0.76)** | 0.981 |
| `cent4000+adc1` | 400 (8k) | 0.926 (0.80) | 0.917 (0.78) | 0.916 (0.78) | 0.909 (0.76) | **0.884 (0.70)** | **0.879 (0.70)** | 0.952 |
| `2bit` (full scan) | 200 (4k) | 0.974 (0.90) | 0.969 (0.90) | 0.968 (0.90) | 0.965 (0.88) | **0.950 (0.84)** | **0.949 (0.84)** | 0.985 |
| `2bit` (full scan) | 400 (8k) | 0.996 (0.98) | 0.995 (0.96) | 0.994 (0.96) | 0.993 (0.96) | **0.987 (0.94)** | **0.987 (0.94)** | 0.998 |
| `cent2000+2bit` | 200 (4k) | 0.973 (0.90) | 0.967 (0.88) | 0.967 (0.88) | 0.963 (0.86) | **0.950 (0.84)** | **0.946 (0.82)** | 0.984 |
| `cent2000+2bit` | 400 (8k) | 0.991 (0.96) | 0.987 (0.94) | 0.988 (0.94) | 0.984 (0.92) | **0.978 (0.90)** | **0.973 (0.88)** | 0.994 |
| `cent4000+2bit` | 400 (8k) | 0.996 (0.98) | 0.994 (0.96) | 0.994 (0.96) | 0.991 (0.96) | **0.986 (0.92)** | **0.984 (0.92)** | 0.997 |
| `cent1000+int8` | 100 (2k) | 0.977 (0.90) | 0.968 (0.88) | 0.971 (0.88) | 0.962 (0.86) | **0.960 (0.82)** | **0.949 (0.80)** | 0.983 |
| `cent2000+int8` | 100 (2k) | 0.993 (0.96) | 0.989 (0.94) | 0.990 (0.94) | 0.987 (0.94) | **0.982 (0.90)** | **0.977 (0.88)** | 0.995 |
| `cent4000+int8` | 100 (2k) | 0.998 (0.98) | 0.997 (0.98) | 0.998 (0.98) | 0.996 (0.98) | **0.994 (0.96)** | **0.991 (0.94)** | 0.999 |
| `int8full` (int8 order, no f32 rerank) | 50 (1k) | 0.956 (0.92) | 0.957 (0.92) | 0.955 (0.92) | 0.956 (0.92) | **0.952 (0.90)** | **0.953 (0.90)** | 0.965 |

On the NQ quality set (100,000 real passages, 1,000 NQ questions) the same picture: `sign` k' = 400
0.909, 800 0.958, 1,600 0.984; `centred` 400 0.937, 800 0.975, 1,600 0.992; `2bit` 200 0.985;
`cent2000+int8` 100 0.995.

Reading it:

1. **The design fails on real embeddings already at 100k** (0.876, against 1.0 on S-3's synthetic
   vectors), and more at 1M (0.848 †; 0.825 † for questions). The cause is visible in the vectors: granite's embeddings are strongly anisotropic.
   The mean embedding has norm 0.83, the mean pairwise cosine of two unrelated sentences is 0.70,
   one dimension has mean 0.69, and **91 of the 384 sign bits are set in more than 70 % or fewer
   than 30 % of memories** (some in all or none). Those bits carry little or no information, so
   the 384-bit sign code behaves like a much shorter code.
2. **Centring fixes most of it for free**: the sign of `v − mean` balances every bit (47-55 % set)
   and moves recall at k' = 400 from 0.876 to 0.916 and at k' = 800 from 0.942 to 0.967 (1M †: 0.848
   → 0.892 and 0.916 → 0.948), at the same 48 bytes and the same scan. At 1M plain sign codes need
   k' = 3,200 to pass for both query sets (k' = 1,600: 0.958 / **0.946 †**); centred codes pass at
   k' = 1,600 (0.977 / 0.969 †). The mean is a property of the model, not of the store: the mean of
   the NQ passages (cosine 0.997 with the sentence mean) gives the same recall (`centred_xmean`),
   so it can be a constant of the embedding space, computed once from a reference corpus.
3. Asymmetric scoring of the same 1-bit codes (`adc1`) adds almost nothing over centred Hamming
   (0.917 vs 0.916 at 400): the information is lost in the code, not in the distance.
4. More bits per dimension or an int8 second stage reach 0.99+: `2bit` at k' = 200-400
   (0.974-0.996), and `centred` Hamming top 2,000-4,000 reordered by int8 before the exact rerank of
   100 (0.993-0.998). They cost memory: 105 bytes per memory for 2-bit codes alone (153 with the
   1-bit codes in front as the first stage) and 441 for the int8 stage, instead of 57.
5. The shortfall is in the tail of the 50: recall@10 of the design is 0.97 at 100k (0.959 at 1M †), and on the
   NQ judgements its NDCG@10 equals exact search (§7). The gate is about the 50, which feed fusion.

### 5.2 Latency (single thread, p50 / p95 ms)

1M rows (the 100k real vectors tiled ten times, §2.1 and §11), 500 queries after 100 warm-up, one thread, warm page cache; every shape started at a 1-minute load of 1.27-1.49. Budget: H17 ≤ 40 ms p95 at 1M.

| Shape | k' | **Total** | Scan (+ select) | Select | Second stage | PK rerank in SQLite |
| --- | --- | --- | --- | --- | --- | --- |
| sign or centred, Hamming (POPCNT) | 100 | **11.4 / 14.1** | 8.7 / 10.5 | 2.0 / 3.0 | | 0.7 / 0.9 |
| sign or centred, Hamming (POPCNT) | 200 | **12.1 / 15.5** | 8.9 / 11.0 | 2.0 / 3.2 | | 1.1 / 1.5 |
| sign or centred, Hamming (POPCNT) | 400 | **12.4 / 15.3** | 8.5 / 10.2 | 2.0 / 2.9 | | 1.9 / 2.4 |
| sign or centred, Hamming (POPCNT) | 800 | **14.0 / 17.4** | 8.4 / 10.4 | 2.0 / 2.9 | | 3.5 / 4.3 |
| sign or centred, Hamming (POPCNT) | 1600 | **17.3 / 22.3** | 8.6 / 10.8 | 2.2 / 3.3 | | 6.5 / 8.2 |
| sign or centred, Hamming (POPCNT) | 3200 | **22.5 / 29.0** | 8.5 / 10.7 | 2.4 / 3.4 | | 11.5 / 14.7 |
| sign, software popcount (default target, as S-3) | 400 | scan + select 30.3 / 33.3 | 27.9 / 30.8 | | | |
| adc1, full scan | 400 | **33.3 / 52.2** | 26.4 / 43.6 | 4.6 / 6.3 | | 2.2 / 2.7 |
| 2bit, full scan | 400 | **90.6 / 122.0** | 83.0 / 113.8 | 5.2 / 6.7 | | 2.3 / 2.8 |
| centred top 2000 → 2bit | 200 | **12.2 / 16.2** | 10.3 / 13.9 | (incl.) | 0.7 / 1.0 | 1.2 / 1.6 |
| centred top 2000 → 2bit | 400 | **13.1 / 16.0** | 10.2 / 12.9 | (incl.) | 0.7 / 0.9 | 2.1 / 2.5 |
| centred top 2000 → int8 | 200 | **13.1 / 16.7** | 10.8 / 14.0 | (incl.) | 1.1 / 1.4 | 1.2 / 1.5 |
| centred top 2000 → int8 | 400 | **13.8 / 17.2** | 10.7 / 13.5 | (incl.) | 1.0 / 1.4 | 2.1 / 2.7 |
| centred top 4000 → 2bit | 200 | **13.0 / 16.4** | 10.5 / 13.5 | (incl.) | 1.3 / 1.5 | 1.3 / 1.5 |
| centred top 4000 → 2bit | 400 | **13.5 / 17.1** | 10.2 / 13.2 | (incl.) | 1.2 / 1.5 | 2.1 / 2.5 |
| centred top 4000 → int8 | 200 | **13.5 / 17.1** | 10.4 / 13.7 | (incl.) | 1.8 / 2.3 | 1.2 / 1.5 |
| centred top 4000 → int8 | 400 | **13.6 / 17.8** | 9.8 / 13.3 | (incl.) | 1.7 / 2.3 | 2.0 / 2.5 |
| centred top 8000 → 2bit | 200 | **13.2 / 16.7** | 10.0 / 12.9 | (incl.) | 2.1 / 2.6 | 1.1 / 1.4 |
| centred top 8000 → 2bit | 400 | **14.5 / 18.8** | 10.2 / 13.5 | (incl.) | 2.2 / 2.8 | 2.1 / 2.6 |
| centred top 8000 → int8 | 200 | **14.7 / 17.7** | 10.1 / 12.6 | (incl.) | 3.4 / 4.1 | 1.2 / 1.4 |
| centred top 8000 → int8 | 400 | **15.7 / 18.9** | 10.1 / 12.7 | (incl.) | 3.4 / 4.1 | 2.1 / 2.5 |

**On the real 1M vectors †** (`latency2` phase, same protocol, 500 queries after 100 warm-up; load
1.28 at the start, 1.11 at the end), p50 / p95 ms:

| Shape | k' | **Total** | Scan | Select | PK rerank in SQLite | Recall@50 held-out / NQ |
| --- | --- | --- | --- | --- | --- | --- |
| sign (design) | 400 | **13.5 / 17.1** | 8.9 / 11.0 | 2.1 / 3.5 | 2.3 / 3.3 | 0.848 / 0.825 |
| centred | 400 | **13.8 / 16.7** | 9.2 / 10.9 | 2.4 / 3.4 | 2.2 / 2.8 | 0.892 / 0.873 |
| centred | 800 | **14.3 / 18.5** | 8.4 / 10.9 | 2.3 / 3.3 | 3.6 / 4.7 | 0.948 / 0.934 |
| **centred (recommended)** | **1,600** | **18.6 / 22.7** | 8.9 / 11.0 | 2.7 / 3.6 | 6.9 / 8.5 | **0.977 / 0.969** |
| centred | 3,200 | **22.4 / 28.1** | 8.2 / 10.6 | 2.7 / 3.6 | 11.4 / 14.3 | 0.991 / 0.988 |

The real-vector timings match the tiled ones within 1.3 ms at p50 and 1.8 ms at p95, as expected:
the scan and the rerank do not depend on the values.

- **The POPCNT instruction matters more than anything else in the scan**: the same 1M scan takes
  27.9 / 30.8 ms with the default target's software popcount (S-3's 27.8 ms) and 8.5 / 10.2 ms
  with POPCNT through runtime dispatch. A shipped binary must dispatch (or target x86-64-v2); Apple
  Silicon has a native `cnt`.
- The PK rerank grows linearly, ~3.6 ms per 1,000 candidates at 1M (S-3: ~1 ms per 400): k' =
  1,600 costs 6.5 / 8.2 ms, k' = 3,200 costs 11.5 / 14.7 ms. **Every Hamming-first shape is
  within 40 ms at 1M, up to k' = 3,200 (22.5 / 29.0 ms).**
- Full scans with table lookups are not: 1-bit ADC 33 / 53 ms, 2-bit ADC 91 / 122 ms. Used as a
  second stage over the Hamming top 2,000-8,000 they cost 0.7-3.4 ms.
- The counting selection over Hamming distances (0-384) costs 2.0 / 2.9 ms at 1M; a float
  `select_nth` over 1M scores 4.6-5.2 ms.

100k (real vectors, 500 queries, same protocol; budget H17 ≤ 15 ms p95): Hamming scan 0.32 / 0.39 ms
with POPCNT (1.16 / 1.26 ms without), PK rerank 1.06 / 1.20 ms for 400 candidates, 3.7 / 4.5 ms for
1,600 and 7.2 / 8.4 ms for 3,200; totals **1.6 / 1.8 ms (k' = 400), 4.4 / 5.4 ms (1,600), 8.3 / 9.8
ms (3,200)**. (The scan grows 26× from 100k to 1M for 10× the rows: 4.8 MB of codes stay in cache,
57 MB stream from memory at ~6 GB/s on this VM.) Full numbers: `out/vec_wiki_100k.json`.

### 5.3 Build time and memory

Per memory with a vector, resident in the core (the design target is ~57 B, 57 MB per 1M):

| Option | Resident bytes | Per 1M memories | vs the design | What is stored in SQLite | Building the resident index on open (1M) |
| --- | --- | --- | --- | --- | --- |
| Design: sign codes | 57 | 57 MB | — | `code` (48 B) | **0.92 s** warm (sequential `SELECT rid, code`; `memory_vectors` at 1M is 2.07 GB, written in 16 s); **4.6-12.7 s cold †** (real 1M store, page cache not warm) |
| (a) more candidates | 57 | 57 MB | ±0 | unchanged | unchanged |
| (c) centred codes | 57 (+1.5 KB per space: the mean) | 57 MB | ±0 | `code` = sign(v − mean); the mean in `embedding_spaces` | unchanged (0.92 s); recomputing codes from the f32 vectors: 2.1 s per 1M in Rust |
| (c) centred Hamming + 2-bit second stage | 57 + 96 = 153 | 153 MB | +96 B (2.7×) | + a 96 B `code2` column, thresholds and level means per space | ~1.5 s (est. from bytes read); computing 2-bit codes: 2.8 s per 1M |
| (c) 2-bit full scan | 105 | 105 MB | +48 B | `code2` | as above; too slow to scan (§5.2) |
| (b) centred Hamming + int8 second stage | 57 + 384 = 441 | 441 MB | +384 B (7.7×) | + a 384 B `code8` column, scales per space | ~4 s (est.); computing int8: 1.8 s per 1M |
| (d) HNSW (`hnsw_rs`, f32, M = 16) | ≈ 4,400 (RSS +421 MiB for 100k) | ≈ 4.4 GB (est.) | +4.3 KB (≈ 77×) | nothing new (built from `vec`), or its own dump files | 99 s for 100k on 4 threads; ≈ 20-30 min for 1M (est.), unless persisted |

**Cold open †.** Building the resident index reads the whole `memory_vectors` table, not 48 MB: the
48-byte codes share rows (and pages) with the 1.5 KB f32 vectors, so a cold open reads ~2 GB at 1M.
Measured 4.6 s and 12.7 s on the real 1M store when its pages were not cached (0.92 s warm). This
affects the "built on open, lazily, ~1 s at 1M" text of storage §10.3 (§10).

### 5.4 HNSW (option d)

`hnsw_rs` 0.3.5 (pure Rust; built with `default-features = false`, so no SIMD distances), f32
vectors, dot-product distance, M = 16, ef_construction = 200, parallel insert on 4 threads, 100k
scale-set vectors, 500 held-out queries (timed single-thread searches, each started at load < 1.5):

| ef_search | Recall@50 vs exact | Latency p50 / p95 |
| --- | --- | --- |
| 64 | 0.941 | 1.77 / 2.25 ms |
| 128 | 0.977 | 3.04 / 4.00 ms |
| 256 | 0.993 | 5.40 / 7.58 ms |
| 512 | 0.997 | 8.78 / 12.03 ms |

Build 99 s for 100k, RSS +421 MiB (≈ 4.4 KB per vector: its own f32 copy plus the graph and
per-node overhead). HNSW reaches the recall gate at 100k with low latency, but at 1M it would hold
≈ 4.4 GB per agent store (77× the 57 MB budget of the code index, 8× the whole 512 MiB cache budget)
and take tens of minutes to build on open; a persisted graph would need its own durability and
maintenance path. The 1M build was not attempted in the time-box. Not recommended while the
centred code index meets the gate.

### 5.5 Superseded estimates (first run)

The first run extrapolated 1M recall log-linearly in the store size from 100k and 180k (the 180k
set was the 100k store plus the first 80,000 other rows). The real 1M measurement replaces them;
the estimates were within ±0.02 everywhere, slightly pessimistic for the sign codes:

| Variant | k' | Estimated 1M held-out / NQ (log-linear from 100k and 180k) | Measured 1M held-out / NQ | Error of the estimate (held-out) |
| --- | --- | --- | --- | --- |
| `sign` (design) | 100 | 0.60 / 0.59 | 0.612 / 0.590 | +0.015 |
| `sign` (design) | 200 | 0.73 / 0.72 | 0.745 / 0.721 | +0.018 |
| **`sign` (design)** | 400 | 0.83 / 0.82 | 0.848 / 0.825 | +0.016 |
| `sign` | 800 | 0.91 / 0.89 | 0.916 / 0.899 | +0.008 |
| `sign` | 1600 | 0.96 / 0.94 | 0.958 / 0.946 | +0.000 |
| `sign` | 3200 | 0.98 / 0.98 | 0.982 / 0.974 | -0.002 |
| `centred` | 400 | 0.88 / 0.87 | 0.892 / 0.873 | +0.010 |
| `centred` | 800 | 0.94 / 0.93 | 0.948 / 0.934 | +0.008 |
| **`centred`** | 1600 | 0.98 / 0.97 | 0.977 / 0.969 | +0.001 |
| **`centred`** | 3200 | 0.99 / 0.99 | 0.991 / 0.988 | -0.002 |
| `centred_xmean` (mean of the NQ passages) | 800 | 0.94 / 0.93 | 0.948 / 0.935 | +0.006 |
| `centred_xmean` | 1600 | 0.98 / 0.97 | 0.978 / 0.970 | -0.001 |
| `adc1` (full scan) | 400 | 0.87 / 0.87 | 0.861 / 0.855 | -0.004 |
| `adc1` (full scan) | 800 | 0.93 / 0.93 | 0.932 / 0.927 | +0.002 |
| `cent4000+adc1` | 400 | 0.89 / 0.89 | 0.884 / 0.879 | -0.004 |
| `2bit` (full scan) | 200 | 0.95 / 0.95 | 0.950 / 0.949 | -0.000 |
| `2bit` (full scan) | 400 | 0.99 / 0.99 | 0.987 / 0.987 | -0.003 |
| `cent2000+2bit` | 200 | 0.95 / 0.95 | 0.950 / 0.946 | -0.001 |
| `cent2000+2bit` | 400 | 0.98 / 0.98 | 0.978 / 0.973 | -0.001 |
| `cent4000+2bit` | 400 | 0.99 / 0.98 | 0.986 / 0.984 | -0.004 |
| `cent1000+int8` | 100 | 0.96 / 0.95 | 0.960 / 0.949 | +0.004 |
| `cent2000+int8` | 100 | 0.98 / 0.98 | 0.982 / 0.977 | -0.001 |
| `cent4000+int8` | 100 | 1.00 / 0.99 | 0.994 / 0.991 | -0.002 |
| `int8full` (int8 order, no f32 rerank) | 50 | 0.95 / 0.95 | 0.952 / 0.953 | -0.001 |

## 6. Lexical results

### 6.1 What "frequent" means on real data

| Store | Rows | Frequent terms (> 2 % of rows) | Most frequent | Reading the frequent set (`fts5vocab` full scan) | Per-term document count (`term = ?`) |
| --- | --- | --- | --- | --- | --- |
| Scale set 100k (sentences, median 83 B) | 100,000 | 68 | the 62 %, of 39 %, in 37 %, and 36 %, a 30 %, is 25 % | 110 ms | 0.03 ms |
| Scale set 1M | 1,000,000 | 66 | the 62 %, of 39 %, in 37 %, and 36 %, a 31 %, is 25 %; content words: state, american, first, peopl | 10.1 s (first read after the load) | 0.14 ms |
| Quality set 100k (passages, median 421 B) | 100,000 | 454 | many content words cross 2 % in long passages (e.g. episodes, season, song, film, world, war) | — | — |

On short memory-like texts the 2 % cut takes function words and a handful of common content words.
On passage-length texts it also takes hundreds of real content words. Every NQ question is *mixed*
on the scale set (3,438 at 1M, 14 rare-only, none frequent-only): real questions carry function
words (`what`, `is`, `the`, `of`), and with the OR semantics of the design those words match 60-73 %
of all rows.

### 6.2 Latency on the scale set

**Scale set 100k (budget 8 ms)**, p50 / p95 ms (load at start of each set in the last column):

| Query set | n | Median matches (all terms) | Unwindowed | **Windowed (design)** | Windowed, core rank | Budget 1 % | **Complete** | Complete, 0.5 % threshold | Top-10 agreement with unwindowed: windowed / complete | load |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Mixed (real questions) | 500 | 72,079 | 95.0 / 137.1 | **3.1 / 5.8** | 3.0 / 5.6 | 1.1 / 1.7 | **3.6 / 6.7** | - | 0.60 / 0.89 | 1.47 |
| Rare-only | 300 | 2,211 | 3.2 / 6.5 | **2.8 / 5.8** | 2.9 / 6.1 | 1.6 / 2.3 | **3.4 / 6.4** | - | 1.00 / 0.98 | 1.42 |
| Frequent-only (derived) | 500 | 72,430 | 86.9 / 132.8 | **4.3 / 6.4** | 1.4 / 2.0 | 1.3 / 2.1 | **4.2 / 5.9** | - | 0.03 / 0.03 | 1.49 |
| One frequent term, df 2-5 % | 45 | 2,784 | 2.6 / 4.2 | **1.6 / 1.9** | 0.7 / 0.9 | 0.8 / 0.9 | **4.9 / 6.0** | - | 0.62 / 0.60 | 1.44 |
| One term, df 5-10 % | 11 | 7,894 | 6.7 / 9.0 | **2.4 / 2.5** | 1.3 / 1.4 | 0.7 / 0.8 | **4.3 / 4.8** | - | 0.22 / 0.20 | 1.44 |
| One term, df 10-25 % | 7 | 14,817 | 13.0 / 21.0 | **1.9 / 2.0** | 0.7 / 0.8 | 0.9 / 1.0 | **4.2 / 4.5** | - | 0.04 / 0.04 | 1.44 |
| One term, df > 25 % | 5 | 37,174 | 29.6 / 52.8 | **2.4 / 3.5** | 0.8 / 0.8 | 0.8 / 0.8 | **3.8 / 4.0** | - | 0.02 / 0.02 | 1.44 |

The frequent-only window alone (`ORDER BY rowid DESC LIMIT 2000`): rowids only 0.50 / 0.87 ms; with `rank` (bm25) 4.96 / 10.29 ms.

**Scale set 1M (budget 25 ms)**, p50 / p95 ms (load at start of each set in the last column):

| Query set | n | Median matches (all terms) | Unwindowed | **Windowed (design)** | Windowed, core rank | Budget 1 % | **Complete** | Complete, 0.5 % threshold | Top-10 agreement with unwindowed: windowed / complete | load |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Mixed (real questions) | 60 | 710,938 | 1286.5 / 1695.1 | **27.2 / 48.5** | 27.4 / 48.0 | 9.8 / 12.7 | **27.7 / 55.2** | 8.8 / 16.7 | 0.60 / 0.91 | 1.39 |
| Rare-only | 60 | 20,936 | 29.4 / 53.4 | **26.2 / 45.6** | 27.7 / 54.1 | 9.1 / 11.9 | **31.7 / 53.2** | 7.4 / 14.3 | 1.00 / 0.97 | 1.49 |
| Frequent-only (derived) | 200 | 729,515 | 1452.0 / 1906.9 | **30.5 / 54.0** | 1.7 / 2.5 | 1.8 / 2.7 | **4.6 / 6.9** | - | 0.00 / 0.00 | 1.42 |
| One frequent term, df 2-5 % | 43 | 27,996 | 32.0 / 54.6 | **2.6 / 4.1** | 0.8 / 0.9 | 0.8 / 0.9 | **5.2 / 7.4** | 4.9 / 11.6 | 0.03 / 0.03 | 1.26 |
| One term, df 5-10 % | 11 | 79,005 | 85.1 / 102.2 | **3.8 / 4.7** | 0.8 / 0.9 | 0.8 / 0.8 | **4.2 / 4.7** | 4.3 / 4.9 | 0.01 / 0.01 | 1.32 |
| One term, df 10-25 % | 7 | 146,790 | 192.9 / 253.5 | **5.2 / 7.3** | 0.8 / 0.8 | 0.8 / 1.5 | **5.9 / 6.4** | 4.7 / 6.0 | 0.03 / 0.03 | 1.49 |
| One term, df > 25 % | 5 | 372,901 | 447.5 / 967.4 | **10.3 / 17.2** | 0.8 / 1.0 | 1.0 / 8.2 | **3.8 / 3.9** | 3.7 / 3.9 | 0.00 / 0.00 | 1.38 |

The frequent-only window alone (`ORDER BY rowid DESC LIMIT 2000`): rowids only 0.58 / 0.88 ms; with `rank` (bm25) 26.28 / 47.56 ms.

**Re-time at 1M on the quiet machine †** (`--phases retime`, the first 300 questions of each set
instead of 60; load 1.02-1.10 throughout; `out/lex_wiki_1m_quiet.json`), p50 / p95 ms:

| Query set (n = 300) | Windowed (design) | **Complete, 200 candidates** | Complete, 400 | The cheap `MATCH` alone (FTS5 top 200 of the rare terms) |
| --- | --- | --- | --- | --- |
| Mixed (real questions) | 35.7 / 67.7 | **32.4 / 65.7** | 33.5 / 75.6 | 27.9 / 58.1 |
| Rare-only | 33.7 / 68.5 | 33.3 / 68.8 | 29.6 / 58.8 | 28.9 / 60.2 |
| Frequent-only (derived) | 29.2 / 51.8 | **4.4 / 6.3** | 4.4 / 7.4 | — |

The **55 ms p95 of the first run is not confirmed: with 300 questions the mixed-question p95 is
~65 ms †** (two more runs right after: 64.9 ms with 300 questions; 47-64 ms across shapes with the
same 60 questions as before, so 60 questions were too few for a stable p95). The time is FTS5's
BM25 over the rare terms' matches: the cheap `MATCH` alone is 58-65 ms p95, and the completion
adds a few milliseconds. The frequent-only result (4.4 / 6.3 ms) is confirmed.

Reading it:

1. **Real questions are expensive for the old shape at any size**: the function words of a question
   match 60-73 % of all rows under the OR semantics, so the unwindowed shape scores ~72k rows at
   100k (95 / 137 ms) and ~710k at 1M (1.3 / 1.7 s). S-3's single synthetic frequent term (10 % of
   rows, 7.8 ms at 100k, 122 ms at 1M) understated this by an order of magnitude.
2. **At 100k the designed shape meets the 8 ms budget** for every class (p95 ≤ 6.4 ms), and so
   does "complete" (≤ 6.7 ms).
3. **At 1M it does not.** Frequent-only: 30.5 / 54.0 ms, because FTS5's `bm25()` computes each
   phrase's IDF by counting all of its matches (`xQueryPhrase` in `fts5_aux.c`): the window
   returns its 2,000 rowids in 0.6 / 0.9 ms, and `rank` adds 26 / 47 ms. Ranking the window in the
   core instead (rowids only, cached document counts) takes 1.7 / 2.5 ms, and "complete" 4.6 / 6.9 ms.
   **Mixed questions: 27.2 / 48.5 ms (35.7 / 67.7 ms † with 300 questions)** even after the frequent terms are dropped: the remaining
   "rare" terms each match up to 2 % of the store (20,000 rows), a question has 3-5 of them, and
   BM25 scores every match (median 21k rows). That is the class real traffic is made of.
4. Only a much lower threshold brings mixed questions under 25 ms at 1M (0.5 %: 8.8 / 16.7 ms;
   1 %: 19.0 / 39.8 ms), and on the quality set a lower threshold costs NDCG even with completion
   (§6.3: -7.0 points at 0.5 %, -2.4 at 1 %), because more questions become frequent-only and fall
   to the window. FTS5 has no top-k pruning (WAND / block-max), so with BM25 over OR-ed terms the
   work is the posting-list length of the terms that remain; at 1M a question with several mid-
   frequency terms costs 25-65 ms † whatever the shape, unless it gives up quality.

### 6.3 Quality on the quality set (NQ subset, 100k passages)

NDCG@10 and Recall@10 against the NQ judgements; Δ is against the unwindowed shape; "low overlap"
= questions whose relevant passages contain at most half of the question's non-frequent terms (a
paraphrase-like subset).

| Shape | All (3,452): NDCG@10 / R@10 | Δ NDCG@10 (points) | Mixed (3,423) | Frequent-only (29) | Low overlap (1,563) |
| --- | --- | --- | --- | --- | --- |
| Lexical, unwindowed (reference) | 0.5276 / 0.740 | +0.00 | 0.531 / 0.744 | 0.131 / 0.241 | 0.439 / 0.634 |
| **Lexical, windowed as designed** (2 %, window 2,000) | 0.4412 / 0.649 | -8.64 | 0.445 / 0.655 | 0.035 / 0.035 | 0.343 / 0.518 |
| Windowed, window 10,000 | 0.4418 / 0.650 | -8.58 | 0.445 / 0.655 | 0.114 / 0.172 | 0.344 / 0.521 |
| Windowed, frequent-only ranked in the core | 0.4409 / 0.649 | -8.67 | 0.445 / 0.655 | 0.000 / 0.000 | 0.342 / 0.518 |
| Windowed, threshold 5 % | 0.4979 / 0.712 | -2.97 | 0.501 / 0.717 | 0.074 / 0.155 | 0.408 / 0.607 |
| Windowed, threshold 10 % | 0.5192 / 0.732 | -0.84 | 0.523 / 0.737 | 0.105 / 0.224 | 0.428 / 0.627 |
| Windowed; frequent-only: the two rarest terms, unwindowed | 0.4413 / 0.650 | -8.63 | 0.445 / 0.655 | 0.049 / 0.103 | 0.343 / 0.520 |
| Posting budget 1 % | 0.3273 / 0.500 | -20.03 | 0.330 / 0.504 | 0.000 / 0.000 | 0.274 / 0.427 |
| Posting budget 2 % | 0.3924 / 0.586 | -13.52 | 0.396 / 0.591 | 0.000 / 0.000 | 0.311 / 0.476 |
| Posting budget 5 % | 0.4625 / 0.673 | -6.51 | 0.466 / 0.678 | 0.015 / 0.035 | 0.363 / 0.545 |
| Rare candidates (200) + exact FTS5 BM25 over all terms (temp-table tokenizer) | 0.5245 / 0.735 | -0.31 | 0.529 / 0.740 | 0.035 / 0.035 | 0.427 / 0.613 |
| Rare candidates (1,000) + exact BM25 (temp-table tokenizer) | 0.5278 / 0.741 | +0.02 | 0.532 / 0.747 | 0.035 / 0.035 | 0.435 / 0.628 |
| **Complete** (200 candidates, core-side completion) | 0.5241 / 0.734 | -0.35 | 0.528 / 0.740 | 0.035 / 0.035 | 0.425 / 0.611 |
| Complete, 400 candidates | 0.5257 / 0.738 | -0.19 | 0.530 / 0.744 | 0.035 / 0.035 | 0.429 / 0.619 |

"Complete" with a lower frequent-term threshold (more terms left to completion, more questions
frequent-only), same quality set (`--phases quality2`):

| Threshold | Frequent terms | Frequent-only questions | NDCG@10, 200 / 400 candidates | Δ vs unwindowed |
| --- | --- | --- | --- | --- |
| 2 % (design) | 454 | 29 | 0.5241 / 0.5257 | -0.35 / -0.19 |
| 1 % | 990 | 189 | 0.5031 / 0.5075 | -2.45 / -2.01 |
| 0.5 % | 1,769 | 537 | 0.4580 / 0.4626 | -6.96 / -6.50 |

Reading the table:

1. **The designed shape loses 8.6 points of NDCG@10** (0.528 → 0.441) and 9.1 points of Recall@10.
   Almost all of it is in the mixed questions (3,423 of 3,452): leaving the frequent terms out of
   the ranking throws away real evidence. A term in 2 % of rows still has an IDF of
   ln(98,000 / 2,000) ≈ 3.9 (a rare term ~7-9), and in "how many episodes are in chicago fire season
   4" the dropped `episodes` and `season` are exactly what separates the right passage from other
   Chicago Fire passages.
2. The window itself matters little here (29 frequent-only questions; window 2,000 or 10,000 gives
   the same overall score), and frequent-only questions are lost either way: with no recency signal
   in this corpus, the newest 2,000 of ~90,000 matches rarely contain the answer (unwindowed
   0.131, windowed 0.035).
3. Raising the threshold to 10 % brings the shape within 1 point (-0.84), but at 1M that keeps terms
   with up to 100,000 matches in the BM25 MATCH, which is the cost the window was meant to remove.
   A posting budget (keep the rarest terms up to a summed document count) is worse still.
4. **Using the frequent terms for scoring but not for candidate generation recovers the loss**:
   candidates from the cheap MATCH (rare terms only, top 200 by BM25), then the frequent terms'
   BM25 contributions added in the core: **-0.35 points** with 200 candidates, -0.19 with 400, and
   +0.02 with 1,000 candidates and an exact tokenizer. The ranking among candidates is exactly the
   unwindowed one (BM25 is a sum over terms); what is lost is only a relevant row that contains no
   rare term or ranks below 200 on the rare terms alone.

## 7. Hybrid sanity check (quality set)

| Generator | NDCG@10 | Recall@10 | Low-overlap subset R@10 |
| --- | --- | --- | --- |
| Lexical only, unwindowed | 0.528 | 0.740 | 0.634 |
| Lexical only, windowed (design) | 0.441 | 0.649 | 0.518 |
| Vector only, exact | 0.719 | 0.932 | 0.879 |
| Vector only, sign codes k' = 400 + rerank (design) | 0.719 | 0.932 | 0.880 |
| Hybrid (RRF k = 60, w = 1/1): unwindowed lexical + exact vector | 0.671 | 0.897 | 0.842 |
| Hybrid: windowed lexical + sign k' = 400 (design path) | 0.627 | 0.871 | 0.807 |

The design's expectation holds with room to spare: lexical + vector beats lexical-only by **+15.7
points of Recall@10** overall (0.740 → 0.897) and **+20.8 points** on the low-overlap (paraphrase-like)
subset (0.634 → 0.842); along the design path (windowed lexical, binary codes) the gain is +22.2 and
+28.9 points. Two notes for S3 calibration, not gates: on NQ the vector generator alone is better
than the equal-weight fusion (R@10 0.932 vs 0.897; NQ questions are written for dense retrieval and
`granite-embedding` was trained on similar data), so `w_L` and `w_V` deserve tuning on the S3
corpus; and the binary path's recall@50 shortfall (§5.1) does not show at the top 10 on this set
(the missed neighbours sit deep in the 50).

## 8. Verdicts

| Gate (evaluation §4 S3, storage §10.1/§10.3) | Result | Verdict |
| --- | --- | --- |
| Binary-code recall@50 ≥ 0.95 of exact, **100k**, as designed (sign codes, k' = 8k = 400) | 0.876 (held-out sentences), 0.855 (NQ questions), 0.909 (NQ passages) | **Fail** |
| Binary-code recall@50 ≥ 0.95 of exact, **1M**, as designed | **0.848 / 0.825 †** (held-out / NQ questions; measured on the real 1M vectors) | **Fail** |
| Recommended (centred codes, k' = 1,600), 100k / 1M | 0.989 / **0.977 †** (NQ questions 0.985 / **0.969 †**) | **Pass** |
| H17 p95 at 1M ≤ 40 ms | Real vectors †: 17.1 ms (design), **22.7 ms (centred, k' = 1,600)**, 28.1 ms (k' = 3,200); tiled: 15.3-29.0 ms; full 1-bit / 2-bit ADC scans 53 / 122 ms | **Pass** for every Hamming-first shape |
| Frequent-only H16 p95 ≤ 25 ms at 1M, windowed shape as designed | 30.5 / **54.0 ms** (re-time †: 29.2 / 51.8 ms; p50 / p95; FTS5's `bm25()` counts every match of each phrase to get its IDF, so the window does not bound the work) | **Fail** |
| H16 p95 at 1M for real (mixed) questions, windowed shape | **35.7 / 67.7 ms †** (n = 300; first run 27.2 / 48.5 ms with n = 60) | **Fail** |
| Frequent-term shape within 1 point NDCG@10 of the unwindowed shape (quality set) | -8.64 points (0.441 vs 0.528) | **Fail** |
| The proposed lexical fix ("complete"): NDCG@10 | -0.35 points (200 candidates), -0.19 (400) | Pass |
| The proposed lexical fix: p95 at 100k / 1M | 100k: ≤ 6.7 ms for every class. 1M †: frequent-only 6.3 ms; mixed **65.7 ms**, rare-only 68.8 ms (n = 300) | Pass at 100k; **fail at 1M for mixed questions** (re-budget, §9) |
| Hybrid ≥ lexical-only + 10 points Recall@10 (not a gate here) | +15.7 overall, +20.8 on the low-overlap subset | Holds |

## 9. Recommendations

### 9.1 Vector path (H17, H32): centred codes and k' = 32k

**Recommended: keep the resident 1-bit code index and the PK rerank, but (1) centre the codes on a
per-space mean vector and (2) raise `search.code_candidates` from 8 to 32 (k' = 1,600 for k = 50);
dispatch POPCNT at run time.** It keeps the design's 57 bytes per memory (57 MB per 1M) and its
build-on-open (0.92 s at 1M), and moves recall@50 from 0.876 to **0.989 at 100k** and from 0.848 to **0.977 at 1M †** (held-out
sentences; NQ questions 0.985 and **0.969 †**; NQ passages 0.992 at 100k), at **18.6 / 22.7 ms p50 /
p95 at 1M †** on the real vectors (budget 40). **The follow-up run confirms it.** The margin at 1M
is 0.019-0.027 above the gate (5th percentile across queries 0.86-0.88), so k' = 64 per result
(3,200: 0.991 / 0.988 †, 22.4 / 28.1 ms †) stays the documented next step for larger stores or
other models, with no other change.

| Option (a-d as briefed) | Recall@50 100k / 180k / **1M †** (held-out) | 1M p95 | Memory per 1M | Δ vs 57 B | Build on open, 1M | Verdict |
| --- | --- | --- | --- | --- | --- | --- |
| Design: sign, k' = 400 | 0.876 / 0.865 / 0.848 † | 17.1 ms † | 57 MB | — | 0.92 s | Fails recall |
| (a) more candidates, sign, k' = 1,600 / 3,200 | 0.977 / 0.972 / 0.958 †; 0.993 / 0.991 / 0.982 † | 22.3 / 29.0 ms | 57 MB | ±0 | 0.92 s | k' = 1,600 fails for questions at 1M (0.946 †); k' = 3,200 passes |
| **(c) centred codes, k' = 1,600** (3,200 as fallback) | **0.989 / 0.986 / 0.977 †** (0.997 / 0.996 / 0.991 †) | **22.7 ms †** (28.1 †) | **57 MB** (+1.5 KB per space) | **±0** | 0.92 s | **Recommended** |
| (c) centred Hamming 2,000 → 2-bit → 400 | 0.991 / 0.988 / 0.978 † | 16.0 ms | 153 MB | +96 B | ≈ 1.5 s | Passes; worth it only if the PK rerank's reads (1,600 × 1.6 KB per query) hurt under concurrency |
| (c) 2-bit full scan, k' = 400 | 0.996 / 0.994 / 0.987 † | 122 ms | 105 MB | +48 B | ≈ 1.5 s | Fails latency |
| (c) 1-bit ADC full scan | 0.917 / 0.904 / 0.861 † (k' 400) | 53 ms | 57 MB | ±0 | 0.92 s | Fails both |
| (b) centred Hamming 2,000 → int8 → 100 | 0.993 / 0.990 / 0.982 † | 16.7 ms (k' 200) | 441 MB | +384 B (7.7×) | ≈ 4 s | Passes; too much RAM for the 512 MiB cache budget |
| (d) HNSW (`hnsw_rs`, f32, M 16) | 100k: 0.977 (ef 128), 0.993 (ef 256); 1M not measured | 100k: 4.0 / 7.6 ms; 1M not measured | ≈ 4.4 GB | +4.3 KB (≈ 77×) | 99 s per 100k (4 threads); ≈ 20-30 min per 1M | Not needed; 77× the memory budget and minutes to build per open |

Why centring is the right first fix and not just more candidates: the sign bits of granite's
embeddings are unbalanced (§5.1, 91 of 384 bits are ≥ 70 % one value), which wastes code capacity
that centring recovers for free; a mean computed from one corpus works for another (cosine 0.997
between the two means, identical recall), so it is a property of the model and can ship in the
embedding-space manifest instead of being estimated per store (which would force a code rebuild
whenever the estimate moved).

### 9.2 Lexical path (H16): use frequent terms for scoring, not for candidates; re-budget mixed queries at 1M

**Recommended shape ("complete")**: candidates from the cheap `MATCH` (non-frequent terms, top
`4 × limit` by BM25; frequent-only queries: the newest `frequent_term_window` rowids, **without
`bm25()`**), then the core adds the frequent terms' BM25 contributions to each candidate (cached
document counts and average length, the candidate's text which the join fetches anyway, an
FTS5-compatible Porter tokenizer), then filter and order. Measured: **-0.35 points NDCG@10** (-0.19
with 400 candidates) against **-8.64** for the designed shape; p95 ≤ 6.7 ms at 100k; at 1M 6.9 ms
for frequent-only queries.

**What it does not fix**: at 1M, real questions still cost **32.4 / 65.7 ms †** (p50 / p95, 300 questions; 27.7 / 55.2 ms with the first 60), because
the non-frequent terms of a question (each in up to 2 % of rows, 3-5 per question) still have to be
scored over every match (median 21k rows), and FTS5 has no top-k pruning. Lowering the threshold to
0.5 % meets 25 ms (16.7 ms p95 in the first run's 60 questions) but costs 7 points NDCG@10 on the quality set. So either:

- **re-budget H16 at 1M to ≤ 70 ms p95 †** (was ≤ 60 ms before the re-time; and `recall` lexical + graph and full accordingly), keeping
  25 ms as the target for frequent-only and rare-term queries (which the shape meets), or
- plan a lexical engine with top-k pruning for stores above ~300k memories (a core BM25 index with
  block-max WAND, or tantivy, which S-3 measured at 3.6 ms for a frequent-term top-50 at 1M), behind
  the storage port.

The first is enough for P2; the second is a P4 question if 1M-memory agents become common.

## 10. Spec changes needed (described, not edited)

**Storage §10.3, frequent lexical terms**

- Step 1: term statistics come from `fts5vocab` **per term** (`WHERE term = ?`, 0.14 ms per term at
  1M), cached per store; do not read the whole frequent set at once (a full vocabulary scan took
  10 s at 1M). Also cache the store's average row length (`sum(cnt)` / rows) for BM25.
- Step 3 (mixed queries): frequent terms are left out of the `MATCH` (candidate generation) **but
  kept for scoring**: the core adds their BM25 contributions (FTS5's formula: k1 = 1.2, b = 0.75,
  column weights 1.0 / 0.6) to the `4 × limit` candidates before filtering and ordering. The core
  needs a tokenizer equal to `porter unicode61 remove_diacritics 2` (a port of SQLite's
  `fts5_porter`, with a parity test against FTS5 like the embedding tokenizer's).
- Step 4 (frequent-only): `SELECT rowid ... ORDER BY rowid DESC LIMIT window` **without `rank`/`bm25()`**
  (FTS5's `bm25()` counts every match of each phrase for its IDF: 26 / 47 ms of the 30 / 54 ms
  measured at 1M), scored in the core as in step 3.
- Replace "This shape was not measured by S-3 … the P2 bench at 1M gates it" with the S-6 numbers
  above, and the fallback "owner re-budget … with S-3's measured 122 ms p95 as the bound" with
  "re-budget mixed queries at 1M to ≤ 70 ms p95 (S-6: 65.7 ms with 300 real questions †)".
- §10.1 table, H16 row: 1M p95 ≤ 25 ms for frequent-only queries, ≤ 70 ms † for mixed and rare-term
  queries (owner decision; S-6 re-time: 65.7 and 68.8 ms with the fix); 100k stays ≤ 8 ms (S-6:
  ≤ 6.7 ms).
- H16 row of the hot-query table: "Rows touched" for mixed queries at 1M is the posting length of
  the non-frequent terms (median 21k with real questions), not 200-3,200.

**Storage §10.3, vector search** and the DDL

- Codes are the sign of `v − μ`, with `μ` the embedding space's mean vector (384 f32), a constant of
  the space computed once from a reference corpus and shipped in the model manifest (or stored in a
  new `embedding_spaces.code_center BLOB` column). The `memory_vectors.code` comment changes from
  "sign of each dimension" to "sign of each dimension of v − code_center".
- `search.code_candidates` default **32** (k' = 32k = 1,600 for k = 50), "raised to 64 if the gate
  fails"; H17 and H32 "rows touched" become 32k. The text "the PK rerank of 400 candidates took
  about 1 ms at 1M and grows linearly" becomes "~3.6 ms per 1,000 candidates at 1M (S-6): 6.5 / 8.2
  ms for 1,600".
- The scan uses the POPCNT instruction through run-time feature detection (x86-64-v2); without it
  the 1M scan is 28 ms instead of 8.5 ms.
- S-3's "3.7 ms p95 at 100k and 31 ms at 1M" becomes S-6's "17.1 ms (k' = 400) and 22.7 ms (k' =
  1,600) p95 at 1M on real embeddings †" (100k: 1.8 ms for k' = 400, 5.4 ms for k' = 1,600).
- "Built on open, lazily … (S-3: about 1 s at 1M)": the 1 s is a warm page cache; a cold open read
  the whole 2 GB `memory_vectors` table and took 4.6-12.7 s at 1M † because the codes share pages
  with the f32 vectors. Store the codes apart (a `memory_codes (rid PRIMARY KEY, code)` table, or a
  covering index on `(rid, code)`) so the open reads ~60 MB; the degraded `vector_index_loading`
  window then stays near 1 s.
- Memory per store unchanged (about 57 MB at 1M plus 1.5 KB per space).
- If option (c)'s 2-bit second stage is ever needed: a `code2 BLOB` column (96 B) and 96 B per entry
  in the resident index (153 MB per 1M).

**Evaluation §4 (S3)**

- Keep the gate (binary-path recall@50 ≥ 0.95 of exact, 100k and 1M, default model), and add: the
  measured design value it replaces (S-6: sign codes k' = 8k: 0.876 at 100k, 0.848 at 1M †;
  centred codes k' = 32k: 0.989 at 100k, 0.977 at 1M †, 0.969 † for question-shaped queries).
- The 1M measurement needs ~1M real embeddings: ~1.8 h of embedding on a quiet 4-vCPU machine;
  keep them as a fixture of the P2 bench rather than re-embedding per run.
- The frequent-term gate stays "within 1 point NDCG@10 of the unwindowed shape", measured on the S3
  corpus **and** on BEIR NQ (S-6: -0.35 with completion; -8.64 for the shape as first designed),
  because the S3 corpus (2,000 memories per agent) has too few frequent-only and mixed queries to
  show the effect.
- §5 "Vector and lexical at 1M": add mixed (real-question) H16 p95 next to frequent-only H16.

**Budgets** (architecture §8, storage §10.1)

- H16 at 1M: owner re-budget of mixed queries to ≤ 70 ms p95 † (or accept a pruning engine later).
  Architecture §8's `recall` lexical + graph at 1M (≤ 50 ms) cannot hold with H16 at ~66 ms and
  would move to ~80 ms; `recall` full at 1M (≤ 80 ms, excluding the query embedding) only holds if
  the lexical, graph and vector generators run concurrently (H16 ~66 ms, H17 ~23 ms) and is tight
  even then; raise it to ~100 ms.
- H17 at 1M: no change (22.7 ms p95 † with k' = 32k on real vectors). H17 at 100k: no change (5.4 ms p95 with k' = 32k, budget 15).

## 11. Caveats

- **Shared, oversubscribed machine.** Two (at times three) other spikes ran Postgres catalog
  builds, LazyFS durability benchmarks, a vector-index build and their own embedding jobs; the
  1-minute load was 3-12 for most of the session. Every timed section started below 1.5 (`load1` in
  the JSON), but the load can rise during a section that lasts minutes; the 1M frequent-only set
  (200 queries x 6 shapes) is the most exposed. Read ratios more than absolute numbers; this is a
  4-vCPU VM, not the 8-core reference runner.
- **Scale set.** The first run's 1M recall was an extrapolation; the follow-up run measured it on
  the real 1M vectors (§2.1, §5.5). The 1M store is one corpus (Simple English Wikipedia sentences);
  other memory distributions, or another embedding model, may need k' = 64 per result.
- **1M latency on tiled vectors (first run).** The first run's 1M `memory_vectors` table held the
  100k real vectors ten times over. The follow-up run re-timed the recommended shapes on the real 1M
  vectors (§5.2) and found the same numbers within 1.8 ms at p95, as expected.
- **The quality set is not memory-shaped.** NQ passages are ~5x longer than memories (median 421 vs
  83 bytes), which pushes 454 terms over the 2 % threshold (68 on the sentence store) and makes the
  designed shape look worse than it would on gists. The fix ("complete") is robust to this because
  it never drops terms from scoring. The relevance labels exist only for NQ; on the scale set the
  windowed and unwindowed shapes agree on only 60 % of the top 10 for mixed questions (no labels to
  say which is better).
- **Rowid order of the quality set is random** (no recency signal), the worst case for the window;
  agent memories may favour recent rows. Frequent-only questions are rare in both sets (0 of 3,452
  on the sentence store, 29 on the passage store), so their quality numbers rest on 29 queries.
- **Lexical "complete" in the spike** approximates Porter stemming for the dropped terms (exact form
  or a common inflection of the stem). The exact variant (temp FTS5 table as tokenizer) scores
  within 0.04 points of it but is slow (it is a spike shortcut, not a design); the core needs an
  FTS5-compatible Porter tokenizer (SQLite's `fts5_porter` is ~600 lines of C, public domain).
- **Slim `memories` table.** The lexical stores carry only the columns H16 touches; the join cost on
  the full 40-column row (S-3) is a little higher.
- **The follow-up 1M run's first attempt was OOM-killed** (10.6 GB RSS) by a memory bug in this
  spike's ground-truth code, made fatal when another job's embedders started beside it; fixed, the
  rerun peaked at 2.3 GB (§2.1).
- **Shared memory limit.** At 17:29 the kernel's memory cgroup killed the durability spike's `lazyfs` process (3.7 GB); this spike's four embedding processes held ~4 GB at the time and contributed to the pressure.
- `hnsw_rs` was built with `default-features = false` (no SIMD distance); HNSW numbers are for
  100k only and are an order-of-magnitude reference.
- **Process control incident.** For a few minutes around 15:39-15:43 this spike's job queue matched
  processes by the pattern `py/embed.py` and paused (SIGSTOP, then SIGCONT) an embedding process
  belonging to the libsql spike, which used a script of the same name. It was resumed within ~4
  minutes and the match was narrowed to this spike's own working directory. No data of that spike
  was touched.

## 12. Reproduction

Everything runs from `spikes/search-scale/` (standalone Cargo project; `data/`, `.venv/` and
`target/` are git-ignored; `out/` holds the JSON results and logs). `run_all.sh` lists every step:

```sh
cd spikes/search-scale
python3 -m venv .venv && .venv/bin/pip install onnxruntime==1.32.0 tokenizers==0.23.3 numpy==2.5.5 pyarrow==26.0.1
cargo build --release                      # rusqlite =0.43.0 (SQLite 3.54.1), rayon =1.12.0, hnsw_rs =0.3.5
# downloads (revisions pinned, sha256 in out/sources_sha256.txt), corpora, embeddings:
./run_all.sh                               # or step by step, as below
.venv/bin/python -I py/prep_nq.py   data/raw/nq/corpus.parquet data/raw/nq/queries.parquet data/raw/nq-qrels/test.tsv data/nq 100000
.venv/bin/python -I py/prep_wiki.py data/raw/simplewiki/train.parquet data/wiki 1000000 1000
.venv/bin/python -I py/embed.py ../embed-candle/models/granite --check ../embed-candle/inputs.json --ref ../embed-candle/out/ref_st_f32.f32
./embed_all.sh                             # 4 processes x 1 thread; ~1.8 h on a quiet 4-vCPU VM
# lexical stores, timed latency (each timed section waits for load < 1.5), quality + hybrid:
./target/release/lex --set wiki --corpus data/wiki/corpus_100k.jsonl --db data/wiki/lex_100k.db --tag wiki_100k --phases build,latency --nmax 500
./target/release/lex --set wiki --corpus data/wiki/corpus.jsonl      --db data/wiki/lex_1m.db   --tag wiki_1m   --phases build,latency --nmax 200
./target/release/lex --set nq --corpus data/nq/corpus.jsonl --db data/nq/lex.db --tag nq --phases build,quality,quality2 \
    --qrels data/nq/qrels.tsv --vectors data/nq/corpus.f32 --qvectors data/nq/queries.f32
# vectors: recall (untimed), latency and HNSW (timed)
./target/release/vec --corpus data/wiki/c100k.f32 --queries data/wiki/queries.f32 --queries2 data/nq/queries.f32 \
    --xmean data/nq/corpus.f32 --db data/wiki/vec_100k.db --tag wiki_100k --phases build,recall,latency,hnsw --nlat 500
./target/release/vec --corpus data/wiki/c100k.f32 --tile 10 --queries data/wiki/queries.f32 \
    --db data/wiki/vec_1m_tiled.db --tag wiki_1m_tiled --phases build,latency --nlat 500
# real 1M (after the scale-set embedding completed: resume_1m.sh resumes the shards and writes c1m.f32)
./resume_1m.sh
./target/release/vec --corpus data/wiki/c1m.f32 --queries data/wiki/queries.f32 --queries2 data/nq/queries.f32 \
    --xmean data/nq/corpus.f32 --db data/wiki/vec_1m.db --tag wiki_1m --phases build,recall,latency2 --nlat 500
./target/release/lex --set wiki --corpus data/wiki/corpus.jsonl --db data/wiki/lex_1m.db --tag wiki_1m_quiet \
    --phases build,retime --sets mixed,rare_only,frequent_only_derived --nmax 300
# the intermediate 180k point of the first run
.venv/bin/python -I py/assemble_partial.py data/wiki 0   # 100k store + finished rest shards (S-6: 180k)
./target/release/vec --corpus data/wiki/c180k.f32 --queries data/wiki/queries.f32 --queries2 data/nq/queries.f32 \
    --xmean data/nq/corpus.f32 --db data/wiki/vec_180k.db --tag wiki_180k --phases recall
./target/release/vec --corpus data/nq/corpus.f32 --queries data/nq/queries.f32 --db data/nq/vec.db --tag nq --phases recall --nq 1000
python3 -I py/tables.py > out/tables.md    # tables from out/*.json
```

The 1M lexical sets after the frequent-only one were run with `--nmax 60` (and the 100k ones after
the first two with 300) to fit the quiet windows of the shared machine; `n` is in every table.

`resume_1m.sh` and `after_1m.sh` are the follow-up run that completed the 1M set on the quiet machine. `timed_queue.sh` is how the first run's timed sections were scheduled on the shared machine (it pauses this spike's
own embedding while a timed job runs); `after_nq.sh` and `after_wiki.sh` chain the untimed runs
behind the embeddings.

Files: `src/lib.rs` (codes, scans, selection, SQLite shapes, metrics, load gate), `src/bin/vec.rs`,
`src/bin/lex.rs`, `py/prep_nq.py`, `py/prep_wiki.py`, `py/embed.py`, `py/merge.py`,
`py/split_wiki.py`, `py/assemble_partial.py`, `py/others_cpu.py`, `py/tables.py`; results
`out/vec_*.json`, `out/lex_*.json`, `out/run_*.log`, `out/timed_queue.log`, `out/tables.md`. Follow-up run: `out/vec_wiki_1m.json` (real-1M recall in `recall` / `recall_q2`, latency in `latency_real`), `out/run_vec_wiki_1m.log` (with `/usr/bin/time -v`), `out/run_vec_wiki_1m_oom.log` (the killed attempt), `out/lex_wiki_1m_quiet*.json` and `out/run_lex_wiki_1m_quiet.log`.

**Data kept for reuse** (git-ignored, ~2.0 GB, in `spikes/search-scale/data/`): the embeddings
(granite-embedding-97m-multilingual-r2 f32, row-major N × 384, unit norm) of **the full 1M scale
set (`wiki/c1m.f32`, rows in `wiki/corpus.jsonl` order)**, of the 100k store (`wiki/c100k.f32`, every
10th row of the 1M, `wiki/corpus_100k.jsonl` order), of the NQ subset (`nq/corpus.f32`, 100,000
passages in `nq/corpus.jsonl` order; `nq/queries.f32`, 3,452 questions) and of the 1,000 held-out
queries (`wiki/queries.f32`), plus the corpora, qrels and exact top-100 ground truths (`*.gt`, u32;
`wiki/vec_1m.db.gt` and `.gt2` for the 1M store). Deleted: the raw parquet downloads (re-downloadable
at pinned revisions), the SQLite stores (lexical 19-184 MB, vectors up to 2.1 GB), the per-shard and
merged `crest` files (contained in `c1m.f32`) and the 180k assembly.
