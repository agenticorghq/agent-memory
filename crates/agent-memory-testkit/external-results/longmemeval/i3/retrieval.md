# LongMemEval-S retrieval through the engine

Backend memory, 500 questions (419 scored), engine b57dcc132acc (modified), data revision 98d7416c24c7 (file pinned: true). Recall k = 50, max_tokens = 8,000, no `as_of`.

## Turn and session (from turns) metrics, 419 scored questions

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Engine: hybrid | 0.742 | 0.777 | 0.847 | 0.806 | 0.962 | 0.816 | 0.792 | 0.895 | 0.812 | 0.969 |
| Engine: best | 0.754 | 0.784 | 0.854 | 0.812 | 0.976 | 0.831 | 0.801 | 0.902 | 0.818 | 0.979 |
| Engine: bestfg | 0.754 | 0.784 | 0.854 | 0.812 | 0.976 | 0.831 | 0.801 | 0.902 | 0.818 | 0.979 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.637 | 0.672 | 0.773 | 0.704 | 0.931 | 0.706 | 0.684 | 0.842 | 0.717 | 0.955 |
| Spike: hybrid, frequent-term rule off | 0.663 | 0.687 | 0.811 | 0.726 | 0.952 | 0.785 | 0.714 | 0.874 | 0.735 | 0.962 |
| Spike: lexical as designed | 0.575 | 0.631 | 0.611 | 0.641 | 0.802 | 0.606 | 0.635 | 0.628 | 0.642 | 0.804 |
| Spike: lexical, full FTS5 BM25 | 0.644 | 0.684 | 0.764 | 0.718 | 0.928 | 0.711 | 0.696 | 0.807 | 0.724 | 0.933 |
| Spike: vector | 0.549 | 0.592 | 0.721 | 0.637 | 0.890 | 0.671 | 0.622 | 0.821 | 0.656 | 0.933 |
| Official flat-bm25 (spike) | 0.489 | 0.531 | 0.592 | 0.564 | 0.804 | 0.527 | 0.540 | 0.644 | 0.572 | 0.833 |

## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine: hybrid | 0.969 / 1.000, 0.963 | 1.000 / 1.000, 0.886 | 0.733 / 0.833, 0.523 | 0.669 / 0.793, 0.736 | 0.803 / 0.890, 0.801 | 0.972 / 1.000, 0.906 |
| Engine: best | 0.969 / 1.000, 0.955 | 1.000 / 1.000, 0.886 | 0.867 / 0.933, 0.623 | 0.669 / 0.793, 0.729 | 0.819 / 0.890, 0.809 | 0.972 / 1.000, 0.906 |
| Engine: bestfg | 0.969 / 1.000, 0.955 | 1.000 / 1.000, 0.886 | 0.867 / 0.933, 0.623 | 0.669 / 0.793, 0.729 | 0.819 / 0.890, 0.809 | 0.972 / 1.000, 0.906 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.969 / 1.000, 0.908 | 0.800 / 1.000, 0.753 | 0.867 / 0.933, 0.641 | 0.504 / 0.678, 0.605 | 0.661 / 0.827, 0.683 | 0.819 / 0.958, 0.749 |
| Spike: hybrid, frequent-term rule off | 0.984 / 1.000, 0.911 | 1.000 / 1.000, 0.886 | 0.800 / 0.833, 0.571 | 0.587 / 0.777, 0.658 | 0.764 / 0.850, 0.694 | 0.958 / 0.972, 0.785 |
| Spike: lexical as designed | 0.922 / 0.922, 0.900 | 0.800 / 0.800, 0.677 | 0.533 / 0.600, 0.431 | 0.405 / 0.421, 0.529 | 0.583 / 0.622, 0.626 | 0.722 / 0.722, 0.709 |
| Spike: lexical, full FTS5 BM25 | 0.969 / 0.984, 0.941 | 0.800 / 1.000, 0.749 | 0.600 / 0.667, 0.442 | 0.504 / 0.669, 0.635 | 0.709 / 0.780, 0.695 | 0.875 / 0.972, 0.812 |
| Spike: vector | 0.922 / 0.953, 0.825 | 1.000 / 1.000, 0.800 | 0.800 / 0.900, 0.661 | 0.488 / 0.736, 0.582 | 0.583 / 0.748, 0.557 | 0.833 / 0.931, 0.682 |
| Official flat-bm25 (spike) | 0.828 / 0.859, 0.766 | 0.600 / 0.600, 0.471 | 0.400 / 0.667, 0.339 | 0.289 / 0.421, 0.429 | 0.551 / 0.638, 0.567 | 0.667 / 0.833, 0.706 |

## Run facts

```json
{
  "cache": {
    "documents": {
      "embedded": 0,
      "lookups": 261567,
      "memo_hits": 0,
      "table_hit_rate": 1.0,
      "table_hits": 261567
    },
    "queries": {
      "embedded": 0,
      "lookups": 500,
      "memo_hits": 0,
      "table_hit_rate": 1.0,
      "table_hits": 500
    },
    "table_rows": 207324,
    "table_sources": [
      {
        "file": "/home/user/agent-memory/spikes/lme-baseline/data/work/turns.jsonl",
        "rows": 99053
      },
      {
        "file": "/home/user/agent-memory/spikes/lme-baseline/data/work/queries.jsonl",
        "rows": 500
      },
      {
        "file": "/home/user/lme-e2/i2/run1/embedding_misses.jsonl",
        "rows": 107771
      }
    ]
  },
  "data": {
    "chunked_turns": 832,
    "dropped_pieces": 0,
    "hybrid_repeat_differs": 0,
    "question_dated_before_last_session": 76,
    "questions": 500,
    "ref_mismatches": 0,
    "refused_remembers": 466,
    "remembers": 124637,
    "scored": 419,
    "tag_misses": 0,
    "unsorted_histories_in_file": 211,
    "user_turns": 122416
  },
  "embedding": {
    "cache": "on",
    "parity": {
      "mean_cosine": 0.9999999999997881,
      "min_cosine": 0.9999999999993492,
      "n": 313,
      "worst_text_bytes": 69
    },
    "parity_min_required": 0.9999
  },
  "timings": {
    "agents_ingested": 500,
    "grid_recall_ms": {
      "max": 0.0,
      "mean": 0.0,
      "n": 0,
      "p50": 0.0,
      "p95": 0.0
    },
    "ingest_ms_per_agent": {
      "max": 738.440668,
      "mean": 593.327162158,
      "n": 500,
      "p50": 591.618638,
      "p95": 651.861308
    },
    "ingest_s_summed": 296.663581079,
    "memories_per_store": {
      "max": 313.0,
      "mean": 249.274,
      "n": 500,
      "p50": 248.0,
      "p95": 274.0
    },
    "recall_ms": {
      "best": {
        "max": 31.222689,
        "mean": 20.121953773999994,
        "n": 500,
        "p50": 20.084397,
        "p95": 24.794359
      },
      "bestfg": {
        "max": 50.26465,
        "mean": 23.471827895999986,
        "n": 500,
        "p50": 23.21221,
        "p95": 28.176074
      },
      "hybrid": {
        "max": 87.04235400000002,
        "mean": 54.362663570000024,
        "n": 500,
        "p50": 53.90836,
        "p95": 62.371649
      }
    },
    "remember_per_s_per_worker": 420.12908880382525,
    "remembers": 124637,
    "settle_ms_per_agent": {
      "max": 240.00166000000002,
      "mean": 148.36875472399998,
      "n": 500,
      "p50": 145.815933,
      "p95": 178.96415800000003
    },
    "settle_s_summed": 74.18437736199999,
    "wall_s": 144.759618676,
    "workers": 3
  }
}
```
