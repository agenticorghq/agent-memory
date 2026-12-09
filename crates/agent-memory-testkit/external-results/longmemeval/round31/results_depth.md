# LongMemEval-S retrieval through the engine

Backend memory, 500 questions (419 scored), engine 8cca0895c69b (modified), data revision 98d7416c24c7 (file pinned: true). Recall k = 50, max_tokens = 8,000, no `as_of`.

## Turn and session (from turns) metrics, 419 scored questions

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Engine: hybrid | 0.699 | 0.703 | 0.826 | 0.736 | 0.955 | 0.802 | 0.724 | 0.883 | 0.745 | 0.974 |
| Engine: b20 | 0.790 | 0.807 | 0.854 | 0.825 | 0.969 | 0.852 | 0.819 | 0.895 | 0.830 | 0.976 |
| Engine: b30 | 0.795 | 0.808 | 0.874 | 0.828 | 0.969 | 0.854 | 0.819 | 0.928 | 0.835 | 0.979 |
| Engine: b50 | 0.792 | 0.805 | 0.871 | 0.826 | 0.969 | 0.854 | 0.817 | 0.936 | 0.834 | 0.979 |
| Engine: b30nr | 0.795 | 0.808 | 0.869 | 0.828 | 0.969 | 0.852 | 0.819 | 0.924 | 0.835 | 0.979 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.637 | 0.672 | 0.773 | 0.704 | 0.931 | 0.706 | 0.684 | 0.842 | 0.717 | 0.955 |
| Spike: hybrid, frequent-term rule off | 0.663 | 0.687 | 0.811 | 0.726 | 0.952 | 0.785 | 0.714 | 0.874 | 0.735 | 0.962 |
| Spike: lexical as designed | 0.575 | 0.631 | 0.611 | 0.641 | 0.802 | 0.606 | 0.635 | 0.628 | 0.642 | 0.804 |
| Spike: lexical, full FTS5 BM25 | 0.644 | 0.684 | 0.764 | 0.718 | 0.928 | 0.711 | 0.696 | 0.807 | 0.724 | 0.933 |
| Spike: vector | 0.549 | 0.592 | 0.721 | 0.637 | 0.890 | 0.671 | 0.622 | 0.821 | 0.656 | 0.933 |
| Official flat-bm25 (spike) | 0.489 | 0.531 | 0.592 | 0.564 | 0.804 | 0.527 | 0.540 | 0.644 | 0.572 | 0.833 |

## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine: hybrid | 0.984 / 1.000, 0.915 | 1.000 / 1.000, 0.886 | 0.867 / 0.933, 0.627 | 0.603 / 0.769, 0.659 | 0.780 / 0.866, 0.716 | 0.972 / 0.972, 0.775 |
| Engine: b20 | 1.000 / 1.000, 0.985 | 1.000 / 1.000, 0.686 | 0.833 / 0.933, 0.655 | 0.702 / 0.793, 0.786 | 0.835 / 0.866, 0.787 | 1.000 / 1.000, 0.897 |
| Engine: b30 | 1.000 / 1.000, 0.980 | 0.800 / 1.000, 0.686 | 0.833 / 0.933, 0.637 | 0.736 / 0.876, 0.802 | 0.819 / 0.898, 0.787 | 1.000 / 1.000, 0.897 |
| Engine: b50 | 1.000 / 1.000, 0.980 | 0.800 / 1.000, 0.677 | 0.800 / 0.900, 0.629 | 0.744 / 0.901, 0.803 | 0.819 / 0.906, 0.783 | 1.000 / 1.000, 0.896 |
| Engine: b30nr | 1.000 / 1.000, 0.985 | 0.800 / 1.000, 0.686 | 0.833 / 0.933, 0.637 | 0.727 / 0.860, 0.799 | 0.819 / 0.898, 0.787 | 1.000 / 1.000, 0.897 |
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
      "embedded": 2165,
      "lookups": 124171,
      "memo_hits": 934,
      "table_hit_rate": 0.9750424817388923,
      "table_hits": 121072
    },
    "queries": {
      "embedded": 26,
      "lookups": 500,
      "memo_hits": 0,
      "table_hit_rate": 0.948,
      "table_hits": 474
    },
    "table_rows": 99553,
    "table_sources": [
      {
        "file": "spikes/lme-baseline/data/work/turns.jsonl",
        "rows": 99053
      },
      {
        "file": "spikes/lme-baseline/data/work/queries.jsonl",
        "rows": 500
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
      "max": 321.83453099999997,
      "mean": 14.793347466000002,
      "n": 500,
      "p50": 11.246029,
      "p95": 24.092119
    },
    "ingest_s_summed": 7.396673733000001,
    "memories_per_store": {
      "max": 313.0,
      "mean": 249.274,
      "n": 500,
      "p50": 248.0,
      "p95": 274.0
    },
    "recall_ms": {
      "b20": {
        "max": 42559.947619,
        "mean": 2945.7703151099977,
        "n": 500,
        "p50": 1854.197877,
        "p95": 8264.602388
      },
      "b30": {
        "max": 40536.750912999996,
        "mean": 4873.740395219999,
        "n": 500,
        "p50": 3505.426661,
        "p95": 13429.319844
      },
      "b30nr": {
        "max": 37447.547709,
        "mean": 4873.269281293996,
        "n": 500,
        "p50": 3582.972835,
        "p95": 12784.918009
      },
      "b50": {
        "max": 30050.652083999998,
        "mean": 4476.766724719999,
        "n": 500,
        "p50": 3603.183035,
        "p95": 10866.542298
      },
      "hybrid": {
        "max": 195.152722,
        "mean": 13.250136773999994,
        "n": 500,
        "p50": 7.918467000000001,
        "p95": 56.67486
      }
    },
    "remember_per_s_per_worker": 16850.4120228984,
    "remembers": 124637,
    "settle_ms_per_agent": {
      "max": 36549.923282,
      "mean": 3074.8747327800024,
      "n": 500,
      "p50": 1887.757271,
      "p95": 9449.288721
    },
    "settle_s_summed": 1537.4373663900012,
    "wall_s": 3384.299697613,
    "workers": 3
  }
}
```
