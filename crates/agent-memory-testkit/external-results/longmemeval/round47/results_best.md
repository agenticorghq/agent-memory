# LongMemEval-S retrieval through the engine

Backend memory, 500 questions (419 scored), engine b8ff328747e1 (modified), data revision 98d7416c24c7 (file pinned: true). Recall k = 200, max_tokens = 32000, no `as_of`.

## Turn and session (from turns) metrics, 419 scored questions

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Engine: hybrid | 0.697 | 0.703 | 0.831 | 0.737 | 0.957 | 0.804 | 0.725 | 0.881 | 0.745 | 0.974 |
| Engine: p1 | 0.795 | 0.808 | 0.874 | 0.828 | 0.969 | 0.857 | 0.820 | 0.936 | 0.837 | 0.986 |
| Engine: p1x5 | 0.795 | 0.806 | 0.874 | 0.827 | 0.967 | 0.862 | 0.819 | 0.938 | 0.836 | 0.983 |
| Engine: p1x10 | 0.795 | 0.806 | 0.871 | 0.826 | 0.967 | 0.862 | 0.818 | 0.936 | 0.835 | 0.981 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.637 | 0.672 | 0.773 | 0.704 | 0.931 | 0.706 | 0.684 | 0.842 | 0.717 | 0.955 |
| Spike: hybrid, frequent-term rule off | 0.663 | 0.687 | 0.811 | 0.726 | 0.952 | 0.785 | 0.714 | 0.874 | 0.735 | 0.962 |
| Spike: lexical as designed | 0.575 | 0.631 | 0.611 | 0.641 | 0.802 | 0.606 | 0.635 | 0.628 | 0.642 | 0.804 |
| Spike: lexical, full FTS5 BM25 | 0.644 | 0.684 | 0.764 | 0.718 | 0.928 | 0.711 | 0.696 | 0.807 | 0.724 | 0.933 |
| Spike: vector | 0.549 | 0.592 | 0.721 | 0.637 | 0.890 | 0.671 | 0.622 | 0.821 | 0.656 | 0.933 |
| Official flat-bm25 (spike) | 0.489 | 0.531 | 0.592 | 0.564 | 0.804 | 0.527 | 0.540 | 0.644 | 0.572 | 0.833 |

## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine: hybrid | 0.984 / 1.000, 0.909 | 1.000 / 1.000, 0.886 | 0.867 / 0.933, 0.618 | 0.603 / 0.769, 0.655 | 0.787 / 0.858, 0.729 | 0.972 / 0.972, 0.775 |
| Engine: p1 | 1.000 / 1.000, 0.980 | 0.800 / 1.000, 0.686 | 0.833 / 0.933, 0.640 | 0.736 / 0.876, 0.802 | 0.827 / 0.921, 0.787 | 1.000 / 1.000, 0.897 |
| Engine: p1x5 | 1.000 / 1.000, 0.980 | 0.800 / 1.000, 0.677 | 0.833 / 0.933, 0.640 | 0.752 / 0.901, 0.806 | 0.827 / 0.906, 0.781 | 1.000 / 1.000, 0.896 |
| Engine: p1x10 | 1.000 / 1.000, 0.980 | 0.800 / 1.000, 0.677 | 0.833 / 0.933, 0.645 | 0.752 / 0.893, 0.802 | 0.827 / 0.906, 0.782 | 1.000 / 1.000, 0.896 |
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
      "embedded": 2168,
      "lookups": 124171,
      "memo_hits": 931,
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
      "max": 36.257142,
      "mean": 8.864443426000001,
      "n": 500,
      "p50": 7.288212,
      "p95": 16.532394999999998
    },
    "ingest_s_summed": 4.432221713000001,
    "memories_per_store": {
      "max": 313.0,
      "mean": 249.274,
      "n": 500,
      "p50": 248.0,
      "p95": 274.0
    },
    "recall_ms": {
      "hybrid": {
        "max": 145.81213100000002,
        "mean": 11.117245291999998,
        "n": 500,
        "p50": 7.0524819999999995,
        "p95": 41.455
      },
      "p1": {
        "max": 124952.581395,
        "mean": 4808.244208776001,
        "n": 500,
        "p50": 3095.778158,
        "p95": 12263.983766000001
      },
      "p1x10": {
        "max": 53217.009892999995,
        "mean": 4357.907568558002,
        "n": 500,
        "p50": 2892.725253,
        "p95": 12709.706927
      },
      "p1x5": {
        "max": 50854.273502,
        "mean": 4630.670431472,
        "n": 500,
        "p50": 3283.242379,
        "p95": 12767.772357
      }
    },
    "remember_per_s_per_worker": 28120.660037026442,
    "remembers": 124637,
    "settle_ms_per_agent": {
      "max": 22196.090928,
      "mean": 2079.4312831219995,
      "n": 500,
      "p50": 1381.406488,
      "p95": 6859.986671
    },
    "settle_s_summed": 1039.7156415609998,
    "wall_s": 1992.773075287,
    "workers": 4
  }
}
```
