# agent-memory-bench: suite S3 on the memory backend

The real embedder ran: the vector generator is on.

Steps are counted once per mode; `unsupported` means an operation this engine milestone does not build yet (not a failure); `skipped` steps belong to a later phase.

| Suite | Pass | Fail | Unsupported | Skipped |
| --- | ---: | ---: | ---: | ---: |
| S3 | 378 | 1 | 0 | 0 |
| **All** | **378** | **1** | **0** | **0** |

| File | Modes | Pass | Fail | Unsupported | Skipped | Schema |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| s03_retrieval_p1a | settle | 366 | 0 | 0 | 0 | valid |
| s03_retrieval_p1b | settle | 12 | 1 | 0 | 0 | valid |

## Metrics (evaluation §3)

| File | Metric | Value | Baseline | Delta | Gate | Verdict |
| --- | --- | ---: | --- | --- | --- | --- |
| s03_retrieval_p1a | recall@k | 0.861 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k | 0.739 | - | - | - | reported |
| s03_retrieval_p1a | contradiction_leakage | 0.000 | - | - | <= 0 | pass |
| s03_retrieval_p1a | rule_recall | 1.000 | - | - | >= 1 | pass |
| s03_retrieval_p1a | recall_steps_without_vectors | 0.000 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/entity/hybrid | 0.937 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/entity/hybrid | 0.959 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/entity/lexical | 0.920 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/entity/lexical | 0.908 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/entity/vector | 0.866 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/entity/vector | 0.922 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/entity/lexical+vector | 0.917 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/entity/lexical+vector | 0.940 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/lexical/hybrid | 1.000 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/lexical/hybrid | 0.887 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/lexical/lexical | 1.000 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/lexical/lexical | 0.951 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/lexical/vector | 1.000 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/lexical/vector | 0.970 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/lexical/lexical+vector | 1.000 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/lexical/lexical+vector | 0.972 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/multilingual/hybrid | 0.870 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/multilingual/hybrid | 0.709 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/multilingual/lexical | 0.695 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/multilingual/lexical | 0.571 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/multilingual/vector | 0.910 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/multilingual/vector | 0.780 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/multilingual/lexical+vector | 0.770 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/multilingual/lexical+vector | 0.698 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/paraphrase/hybrid | 0.511 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/paraphrase/hybrid | 0.315 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/paraphrase/lexical | 0.214 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/paraphrase/lexical | 0.154 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/paraphrase/vector | 0.650 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/paraphrase/vector | 0.506 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/paraphrase/lexical+vector | 0.418 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/paraphrase/lexical+vector | 0.311 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/said/hybrid | 1.000 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/said/hybrid | 0.830 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/said/lexical | 1.000 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/said/lexical | 0.791 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/said/vector | 1.000 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/said/vector | 0.874 | - | - | - | reported |
| s03_retrieval_p1a | recall@k/said/lexical+vector | 1.000 | - | - | - | reported |
| s03_retrieval_p1a | ndcg@k/said/lexical+vector | 0.816 | - | - | - | reported |
| s03_retrieval_p1a | paraphrase_recall@k_hybrid_minus_lexical | 0.296 | - | - | >= 0.1 | pass |
| s03_retrieval_p1a | lexical_ndcg@k_shape_minus_unwindowed | 0.000 | - | - | >= -0.01 | pass |
| s03_retrieval_p1a | small_store_cases_lx17_lx18 | 1.000 | - | - | >= 1 | pass |
| s03_retrieval_p1b | recall@k | 1.000 | - | - | - | reported |
| s03_retrieval_p1b | ndcg@k | 1.000 | - | - | - | reported |
| s03_retrieval_p1b | recall_steps_without_vectors | 0.000 | - | - | - | reported |
| s03_retrieval_p1b | recall@k/lexical/hybrid | 1.000 | - | - | - | reported |
| s03_retrieval_p1b | ndcg@k/lexical/hybrid | 1.000 | - | - | - | reported |
| s03_retrieval_p1b | recall@k/lexical/lexical | 1.000 | - | - | - | reported |
| s03_retrieval_p1b | ndcg@k/lexical/lexical | 1.000 | - | - | - | reported |
| s03_retrieval_p1b | recall@k/lexical/vector | 1.000 | - | - | - | reported |
| s03_retrieval_p1b | ndcg@k/lexical/vector | 1.000 | - | - | - | reported |
| s03_retrieval_p1b | recall@k/lexical/lexical+vector | 1.000 | - | - | - | reported |
| s03_retrieval_p1b | ndcg@k/lexical/lexical+vector | 1.000 | - | - | - | reported |
| s03_retrieval_p1b | lexical_ndcg@k_shape_minus_unwindowed | 0.000 | - | - | >= -0.01 | pass |

Metrics without data (every step that feeds them is unsupported or skipped) are omitted.

## Gates (evaluation §4; E1 exit: A1a-2, A1a-3, E1-1)

| Gate | Value | Threshold | Verdict | Note |
| --- | ---: | --- | --- | --- |
| rule recall (S1-S4, S11) | 1.000 | >= 1 | pass |  |
| contradiction leakage, settle mode | 0.000 | <= 0 | pass |  |
| conflict precision (S2) | - | >= 1 | n/a |  |
| conflict recall (S2) | - | >= 1 | n/a |  |
| unresolved honesty (S2) | - | >= 1 | n/a |  |
| check completeness (S2 high fan-out) | - | >= 1 | n/a |  |
| S3: hybrid - lexical-only Recall@10, paraphrases | 0.296 | >= 0.1 | pass |  |
| S3: frequent-term shape - unwindowed NDCG@10 | 0.000 | >= -0.01 | pass | this store is below the 500-row floor, so the shape is plain BM25 here; the 2 % rule without the floor: -0.140 |
| S3: small-store cases lx17, lx18 | 1.000 | >= 1 | pass |  |
| S3: binary-code recall@50 >= 0.95 of exact at 100k | - |  | n/a | not run: needs the 100k bench corpus (moved to A1a-8) |
| S3: frequent-term shape on the pinned BEIR NQ subset | - |  | n/a | not run: the NQ subset is rebuilt by script on the bench runner, not committed |

## Failing steps (1)

- s03_retrieval_p1b:13 [settle] recall r_used_first: data.memories[0].ref: expected twin_b (m-15084c2961), got "m-5964a1b1e3"
