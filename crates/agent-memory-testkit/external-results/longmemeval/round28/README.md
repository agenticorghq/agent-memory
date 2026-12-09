# Round 28: a cross-encoder reorders recall's top 20 (LongMemEval-S, free metrics)

No paid run: retrieval and coverage metrics only (the reader is unchanged).

Recall holds two cross-encoders and picks per call (AM-ADR-100): the fast one within the 99 ms
target, the best one when the call's deadline leaves about 400 ms.

**Fast model through the engine** (`results_fast.md`, `coverage_fast.md`; ms-marco-TinyBERT-L2-v2,
`--rerank <dir> --tune rr20:rr=20`): turn NDCG@10 0.736 to **0.787** (fit 0.762 to 0.792, confirm
0.710 to 0.782), turn R_all@5 0.699 to 0.737, session R_all@5 0.802 to 0.823; every evidence turn
in a 6k-token context 81.1 % to 84.0 %. Preference questions drop (0.627 to 0.546): the small model
reads tastes less well.

**Best model through the engine** (`results.md`, `coverage.md`; `--rerank <MiniLM-L6 dir> --tune rr20:rr=20`,
the candle port of `agent-memory-embed::rerank`): turn NDCG@10 0.736 to **0.825** (fit half 0.762
to 0.832, confirm half 0.710 to 0.819), turn R_all@5 0.699 to 0.790, session R_all@5 0.802 to 0.852.
Evidence of every turn in a 10-round, 6k-token context 81.1 % to 85.2 %.

| Type (n) | turn NDCG@10 before | after |
| --- | ---: | ---: |
| single-session-user (64) | 0.915 | 0.985 |
| single-session-assistant (5) | 0.886 | 0.686 |
| single-session-preference (30) | 0.627 | 0.655 |
| multi-session (121) | 0.659 | 0.786 |
| temporal-reasoning (127) | 0.716 | 0.787 |
| knowledge-update (72) | 0.775 | 0.897 |

single-session-assistant (5 questions) drops: the evidence is an assistant turn the question quotes
loosely; MS MARCO cross-encoders favour passages that answer the question.

**Models** (onnxruntime prototype, `spikes/rerank`, the engine's hybrid ranking, top 20 reordered,
pairs cut at 256 tokens). Time for 20 pairs is the candle port on 2 threads of the shared 4-core VM
while the bench ran (about 1.5× the idle time):

| Cross-encoder (license) | Layers × width | turn NDCG@10 | 20 pairs |
| --- | --- | ---: | ---: |
| none | | 0.736 | 0 |
| ms-marco-TinyBERT-L2-v2 (Apache-2.0) | 2 × 128 | 0.786 | 31 ms |
| ms-marco-MiniLM-L2-v2 (Apache-2.0) | 2 × 384 | 0.793 | 75 ms |
| ms-marco-MiniLM-L4-v2 (Apache-2.0) | 4 × 384 | 0.818 | 190 ms |
| ms-marco-MiniLM-L6-v2 (Apache-2.0) | 6 × 384 | 0.824 | 250 to 330 ms |
| bge-reranker-base (MIT, multilingual), top 50, 162 questions | 12 × 768 | as L6 | about 15× L6 |

Depth with MiniLM-L6 (top N reordered): 10: 0.807, 15: 0.820, 20: 0.824, 30: 0.826, 50: 0.825.

Parity: the candle port scores four pairs within 0.001 of onnxruntime (`tests/rerank.rs`).

Reproduce: the round-25 recipe, plus the model directories (`config.json`, `model.safetensors`,
`tokenizer.json` from `cross-encoder/ms-marco-MiniLM-L6-v2` on Hugging Face) and
`agent-memory-bench longmemeval ... --rerank <dir> --tune rr20:rr=20`. The prototype:
`spikes/rerank/rerank.py` then `fuse.py`, scored with `tools/lme_i1_eval.py`.
