# LongMemEval-S retrieval through the engine

Backend memory, 500 questions (419 scored), engine 4d137458f6b5 (modified), data revision 98d7416c24c7 (file pinned: true). Recall k = 50, max_tokens = 8,000, no `as_of`.

## Turn and session (from turns) metrics, 419 scored questions

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Engine: hybrid | 0.704 | 0.721 | 0.828 | 0.753 | 0.957 | 0.792 | 0.739 | 0.883 | 0.762 | 0.974 |
| Engine: b30 | 0.792 | 0.807 | 0.874 | 0.828 | 0.967 | 0.854 | 0.819 | 0.933 | 0.838 | 0.986 |
| Engine: b50 | 0.797 | 0.807 | 0.874 | 0.827 | 0.969 | 0.857 | 0.818 | 0.943 | 0.837 | 0.983 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.637 | 0.672 | 0.773 | 0.704 | 0.931 | 0.706 | 0.684 | 0.842 | 0.717 | 0.955 |
| Spike: hybrid, frequent-term rule off | 0.663 | 0.687 | 0.811 | 0.726 | 0.952 | 0.785 | 0.714 | 0.874 | 0.735 | 0.962 |
| Spike: lexical as designed | 0.575 | 0.631 | 0.611 | 0.641 | 0.802 | 0.606 | 0.635 | 0.628 | 0.642 | 0.804 |
| Spike: lexical, full FTS5 BM25 | 0.644 | 0.684 | 0.764 | 0.718 | 0.928 | 0.711 | 0.696 | 0.807 | 0.724 | 0.933 |
| Spike: vector | 0.549 | 0.592 | 0.721 | 0.637 | 0.890 | 0.671 | 0.622 | 0.821 | 0.656 | 0.933 |
| Official flat-bm25 (spike) | 0.489 | 0.531 | 0.592 | 0.564 | 0.804 | 0.527 | 0.540 | 0.644 | 0.572 | 0.833 |

## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine: hybrid | 0.984 / 1.000, 0.927 | 1.000 / 1.000, 0.886 | 0.833 / 0.933, 0.643 | 0.603 / 0.777, 0.677 | 0.772 / 0.858, 0.732 | 0.944 / 0.972, 0.802 |
| Engine: b30 | 1.000 / 1.000, 0.980 | 0.800 / 1.000, 0.686 | 0.800 / 0.967, 0.636 | 0.744 / 0.868, 0.802 | 0.819 / 0.913, 0.789 | 1.000 / 1.000, 0.897 |
| Engine: b50 | 1.000 / 1.000, 0.980 | 0.800 / 1.000, 0.686 | 0.800 / 0.933, 0.628 | 0.752 / 0.909, 0.806 | 0.819 / 0.913, 0.785 | 1.000 / 1.000, 0.896 |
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
      "embedded": 4081,
      "lookups": 217164,
      "memo_hits": 1753,
      "table_hit_rate": 0.9731355104897681,
      "table_hits": 211330
    },
    "queries": {
      "embedded": 26,
      "lookups": 500,
      "memo_hits": 0,
      "table_hit_rate": 0.948,
      "table_hits": 474
    },
    "table_rows": 168889,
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
        "file": "/tmp/lme/aside_all.jsonl",
        "rows": 69336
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
      "max": 189.849739,
      "mean": 15.126868985999987,
      "n": 500,
      "p50": 12.634638,
      "p95": 31.697103
    },
    "ingest_s_summed": 7.563434492999994,
    "memories_per_store": {
      "max": 313.0,
      "mean": 249.274,
      "n": 500,
      "p50": 248.0,
      "p95": 274.0
    },
    "recall_ms": {
      "b30": {
        "max": 22463.170305,
        "mean": 4354.694377346002,
        "n": 500,
        "p50": 3418.01483,
        "p95": 10821.076065
      },
      "b50": {
        "max": 22847.332384,
        "mean": 4382.037991403996,
        "n": 500,
        "p50": 3543.590799,
        "p95": 9993.749097
      },
      "hybrid": {
        "max": 134.14178099999998,
        "mean": 14.220592778000004,
        "n": 500,
        "p50": 9.813054999999999,
        "p95": 47.654097
      }
    },
    "remember_per_s_per_worker": 16478.889334647152,
    "remembers": 124637,
    "settle_ms_per_agent": {
      "max": 67108.73975699999,
      "mean": 7392.746032868001,
      "n": 500,
      "p50": 4178.687311,
      "p95": 24850.761222999998
    },
    "settle_s_summed": 3696.3730164340004,
    "wall_s": 2700.060119151,
    "workers": 3
  }
}
```
