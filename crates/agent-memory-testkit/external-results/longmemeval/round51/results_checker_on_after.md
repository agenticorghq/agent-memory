# LongMemEval-S retrieval through the engine

Backend memory, 500 questions (419 scored), engine a942c1e84795 (modified), data revision 98d7416c24c7 (file pinned: true). Recall k = 200, max_tokens = 32000, no `as_of`.

## Turn and session (from turns) metrics, 419 scored questions

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Engine: hybrid | 0.678 | 0.686 | 0.811 | 0.721 | 0.952 | 0.797 | 0.712 | 0.890 | 0.735 | 0.971 |
| Engine: p1x5 | 0.795 | 0.806 | 0.874 | 0.827 | 0.967 | 0.862 | 0.819 | 0.938 | 0.836 | 0.983 |

## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine: hybrid | 0.984 / 1.000, 0.886 | 1.000 / 1.000, 0.886 | 0.867 / 0.900, 0.633 | 0.612 / 0.793, 0.640 | 0.772 / 0.874, 0.704 | 0.944 / 0.972, 0.764 |
| Engine: p1x5 | 1.000 / 1.000, 0.980 | 0.800 / 1.000, 0.677 | 0.833 / 0.933, 0.640 | 0.752 / 0.901, 0.806 | 0.827 / 0.906, 0.781 | 1.000 / 1.000, 0.896 |

## Run facts

```json
{
  "cache": {
    "documents": {
      "embedded": 2159,
      "lookups": 124171,
      "memo_hits": 940,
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
        "file": "/home/user/work/lme/data/work/turns.jsonl",
        "rows": 99053
      },
      {
        "file": "/home/user/work/lme/data/work/queries.jsonl",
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
      "mean_cosine": 0.9999999999997307,
      "min_cosine": 0.9999999999991909,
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
      "max": 43.928231,
      "mean": 10.914051794,
      "n": 500,
      "p50": 10.083606,
      "p95": 19.011695
    },
    "ingest_s_summed": 5.457025897,
    "memories_per_store": {
      "max": 313.0,
      "mean": 249.274,
      "n": 500,
      "p50": 248.0,
      "p95": 274.0
    },
    "recall_ms": {
      "hybrid": {
        "max": 82.176334,
        "mean": 13.145655217999995,
        "n": 500,
        "p50": 10.982713,
        "p95": 34.188851
      },
      "p1x5": {
        "max": 47474.679073,
        "mean": 4490.772383940001,
        "n": 500,
        "p50": 3099.638182,
        "p95": 12080.045355
      }
    },
    "remember_per_s_per_worker": 22839.73034991811,
    "remembers": 124637,
    "settle_ms_per_agent": {
      "max": 32311.38749,
      "mean": 4542.898836510002,
      "n": 500,
      "p50": 3200.7248329999998,
      "p95": 15514.676497
    },
    "settle_s_summed": 2271.449418255001,
    "wall_s": 1138.863367945,
    "workers": 4
  }
}
```
