# LongMemEval-S retrieval through the engine

Backend memory, 500 questions (419 scored), engine 8ac4c964a947 (modified), data revision 98d7416c24c7 (file pinned: true). Recall k = 50, max_tokens = 8,000, no `as_of`.

## Turn and session (from turns) metrics, 419 scored questions

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Engine: hybrid | 0.692 | 0.707 | 0.819 | 0.739 | 0.947 | 0.778 | 0.726 | 0.881 | 0.750 | 0.971 |
| Engine: lexical | 0.644 | 0.685 | 0.761 | 0.718 | 0.928 | 0.714 | 0.698 | 0.809 | 0.725 | 0.933 |
| Engine: vector | 0.549 | 0.593 | 0.723 | 0.638 | 0.890 | 0.671 | 0.622 | 0.826 | 0.658 | 0.938 |
| Engine: graph | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| Engine: lexical+vector | 0.692 | 0.707 | 0.819 | 0.739 | 0.947 | 0.778 | 0.726 | 0.881 | 0.750 | 0.971 |
| Engine: lexical_no_floor | 0.568 | 0.631 | 0.606 | 0.640 | 0.800 | 0.601 | 0.635 | 0.625 | 0.642 | 0.804 |
| Engine: hybrid_no_floor | 0.609 | 0.652 | 0.742 | 0.688 | 0.919 | 0.668 | 0.663 | 0.831 | 0.705 | 0.955 |
| Engine: hybrid_e1_weights | 0.663 | 0.689 | 0.809 | 0.726 | 0.947 | 0.785 | 0.716 | 0.876 | 0.736 | 0.962 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.637 | 0.672 | 0.773 | 0.704 | 0.931 | 0.706 | 0.684 | 0.842 | 0.717 | 0.955 |
| Spike: hybrid, frequent-term rule off | 0.663 | 0.687 | 0.811 | 0.726 | 0.952 | 0.785 | 0.714 | 0.874 | 0.735 | 0.962 |
| Spike: lexical as designed | 0.575 | 0.631 | 0.611 | 0.641 | 0.802 | 0.606 | 0.635 | 0.628 | 0.642 | 0.804 |
| Spike: lexical, full FTS5 BM25 | 0.644 | 0.684 | 0.764 | 0.718 | 0.928 | 0.711 | 0.696 | 0.807 | 0.724 | 0.933 |
| Spike: vector | 0.549 | 0.592 | 0.721 | 0.637 | 0.890 | 0.671 | 0.622 | 0.821 | 0.656 | 0.933 |
| Official flat-bm25 (spike) | 0.489 | 0.531 | 0.592 | 0.564 | 0.804 | 0.527 | 0.540 | 0.644 | 0.572 | 0.833 |

## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine: hybrid | 0.984 / 1.000, 0.932 | 1.000 / 1.000, 0.886 | 0.767 / 0.867, 0.564 | 0.587 / 0.769, 0.668 | 0.756 / 0.874, 0.710 | 0.944 / 0.972, 0.801 |
| Engine: lexical | 0.984 / 0.984, 0.941 | 0.800 / 1.000, 0.753 | 0.600 / 0.667, 0.443 | 0.504 / 0.669, 0.637 | 0.709 / 0.787, 0.695 | 0.875 / 0.972, 0.807 |
| Engine: vector | 0.922 / 0.969, 0.825 | 1.000 / 1.000, 0.800 | 0.800 / 0.900, 0.662 | 0.488 / 0.736, 0.584 | 0.583 / 0.756, 0.557 | 0.833 / 0.931, 0.682 |
| Engine: lexical+vector | 0.984 / 1.000, 0.932 | 1.000 / 1.000, 0.886 | 0.767 / 0.867, 0.564 | 0.587 / 0.769, 0.668 | 0.756 / 0.874, 0.710 | 0.944 / 0.972, 0.801 |
| Engine: lexical_no_floor | 0.922 / 0.922, 0.900 | 0.800 / 0.800, 0.677 | 0.533 / 0.600, 0.431 | 0.405 / 0.421, 0.531 | 0.575 / 0.622, 0.626 | 0.708 / 0.708, 0.702 |
| Engine: hybrid_no_floor | 0.969 / 1.000, 0.914 | 0.800 / 1.000, 0.686 | 0.833 / 0.933, 0.605 | 0.430 / 0.653, 0.586 | 0.622 / 0.811, 0.660 | 0.806 / 0.958, 0.743 |
| Engine: hybrid_e1_weights | 0.969 / 1.000, 0.910 | 1.000 / 1.000, 0.886 | 0.800 / 0.867, 0.575 | 0.587 / 0.785, 0.658 | 0.764 / 0.843, 0.693 | 0.972 / 0.972, 0.790 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.969 / 1.000, 0.908 | 0.800 / 1.000, 0.753 | 0.867 / 0.933, 0.641 | 0.504 / 0.678, 0.605 | 0.661 / 0.827, 0.683 | 0.819 / 0.958, 0.749 |
| Spike: hybrid, frequent-term rule off | 0.984 / 1.000, 0.911 | 1.000 / 1.000, 0.886 | 0.800 / 0.833, 0.571 | 0.587 / 0.777, 0.658 | 0.764 / 0.850, 0.694 | 0.958 / 0.972, 0.785 |
| Spike: lexical as designed | 0.922 / 0.922, 0.900 | 0.800 / 0.800, 0.677 | 0.533 / 0.600, 0.431 | 0.405 / 0.421, 0.529 | 0.583 / 0.622, 0.626 | 0.722 / 0.722, 0.709 |
| Spike: lexical, full FTS5 BM25 | 0.969 / 0.984, 0.941 | 0.800 / 1.000, 0.749 | 0.600 / 0.667, 0.442 | 0.504 / 0.669, 0.635 | 0.709 / 0.780, 0.695 | 0.875 / 0.972, 0.812 |
| Spike: vector | 0.922 / 0.953, 0.825 | 1.000 / 1.000, 0.800 | 0.800 / 0.900, 0.661 | 0.488 / 0.736, 0.582 | 0.583 / 0.748, 0.557 | 0.833 / 0.931, 0.682 |
| Official flat-bm25 (spike) | 0.828 / 0.859, 0.766 | 0.600 / 0.600, 0.471 | 0.400 / 0.667, 0.339 | 0.289 / 0.421, 0.429 | 0.551 / 0.638, 0.567 | 0.667 / 0.833, 0.706 |

## Hybrid minus the better single generator (turn NDCG@10; session R_all@10)

| Type | Hybrid | Lexical | Vector | Hybrid - better (NDCG@10) | Hybrid - better (session R_all@10) |
| --- | ---: | ---: | ---: | ---: | ---: |
| all | 0.739 | 0.718 | 0.638 | +0.021 | +0.055 |
| single-session-user | 0.932 | 0.941 | 0.825 | -0.009 | +0.016 |
| single-session-assistant | 0.886 | 0.753 | 0.800 | +0.086 | +0.000 |
| single-session-preference | 0.564 | 0.443 | 0.662 | -0.098 | -0.033 |
| multi-session | 0.668 | 0.637 | 0.584 | +0.031 | +0.033 |
| temporal-reasoning | 0.710 | 0.695 | 0.557 | +0.015 | +0.087 |
| knowledge-update | 0.801 | 0.807 | 0.682 | -0.006 | +0.000 |

## Run facts

```json
{
  "cache": {
    "documents": {
      "embedded": 0,
      "lookups": 124171,
      "memo_hits": 0,
      "table_hit_rate": 1.0,
      "table_hits": 124171
    },
    "queries": {
      "embedded": 0,
      "lookups": 500,
      "memo_hits": 0,
      "table_hit_rate": 1.0,
      "table_hits": 500
    },
    "table_rows": 101707,
    "table_sources": [
      {
        "file": "spikes/lme-baseline/data/work/turns.jsonl",
        "rows": 99053
      },
      {
        "file": "spikes/lme-baseline/data/work/queries.jsonl",
        "rows": 500
      },
      {
        "file": "/home/user/lme-e2/sqlite/embedding_misses.jsonl",
        "rows": 2154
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
      "max": 30.281434,
      "mean": 6.820462077999999,
      "n": 500,
      "p50": 6.38909,
      "p95": 9.777655999999999
    },
    "ingest_s_summed": 3.4102310389999997,
    "memories_per_store": {
      "max": 313.0,
      "mean": 249.274,
      "n": 500,
      "p50": 248.0,
      "p95": 274.0
    },
    "recall_ms": {
      "graph": {
        "max": 0.18055,
        "mean": 0.06078560600000004,
        "n": 500,
        "p50": 0.053177999999999996,
        "p95": 0.116705
      },
      "hybrid": {
        "max": 22.721754999999998,
        "mean": 5.305313216000004,
        "n": 500,
        "p50": 5.017586,
        "p95": 6.904656
      },
      "hybrid_e1_weights": {
        "max": 2.138141,
        "mean": 1.1510479300000005,
        "n": 500,
        "p50": 1.108533,
        "p95": 1.571551
      },
      "hybrid_no_floor": {
        "max": 6.623587000000001,
        "mean": 1.158798366,
        "n": 500,
        "p50": 1.0026499999999998,
        "p95": 1.691908
      },
      "hybrid_repeat": {
        "max": 2.24993,
        "mean": 1.1483912239999994,
        "n": 500,
        "p50": 1.0992039999999998,
        "p95": 1.51781
      },
      "lexical": {
        "max": 2.1827959999999997,
        "mean": 0.8473972860000002,
        "n": 500,
        "p50": 0.810408,
        "p95": 1.138989
      },
      "lexical+vector": {
        "max": 1.768287,
        "mean": 1.1265639039999997,
        "n": 500,
        "p50": 1.087997,
        "p95": 1.484803
      },
      "lexical_no_floor": {
        "max": 5.877519,
        "mean": 0.5326589219999998,
        "n": 500,
        "p50": 0.397414,
        "p95": 0.928316
      },
      "vector": {
        "max": 2.061382,
        "mean": 0.8043884679999992,
        "n": 500,
        "p50": 0.7659579999999999,
        "p95": 1.100109
      }
    },
    "remember_per_s_per_worker": 36547.96363490609,
    "remembers": 124637,
    "settle_ms_per_agent": {
      "max": 26.453274999999998,
      "mean": 7.5967421559999995,
      "n": 500,
      "p50": 7.141419000000001,
      "p95": 10.709781999999999
    },
    "settle_s_summed": 3.7983710779999997,
    "wall_s": 5.451635287,
    "workers": 3
  }
}
```
