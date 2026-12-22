# LongMemEval-S retrieval through the engine

Backend memory, 500 questions (419 scored), engine a942c1e84795 (modified), data revision 98d7416c24c7 (file pinned: true). Recall k = 200, max_tokens = 32000, no `as_of`.

## Turn and session (from turns) metrics, 419 scored questions

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Engine: hybrid | 0.678 | 0.686 | 0.811 | 0.721 | 0.952 | 0.797 | 0.712 | 0.890 | 0.735 | 0.971 |
| Engine: p1fx5 | 0.740 | 0.759 | 0.859 | 0.789 | 0.959 | 0.835 | 0.778 | 0.912 | 0.796 | 0.974 |

## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine: hybrid | 0.984 / 1.000, 0.886 | 1.000 / 1.000, 0.886 | 0.867 / 0.900, 0.633 | 0.612 / 0.793, 0.640 | 0.772 / 0.874, 0.704 | 0.944 / 0.972, 0.764 |
| Engine: p1fx5 | 0.984 / 1.000, 0.935 | 0.800 / 1.000, 0.700 | 0.800 / 0.933, 0.573 | 0.711 / 0.851, 0.760 | 0.811 / 0.874, 0.765 | 0.972 / 0.986, 0.845 |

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
      "max": 18.117614,
      "mean": 9.551245958000004,
      "n": 500,
      "p50": 9.381024,
      "p95": 13.254399
    },
    "ingest_s_summed": 4.775622979000002,
    "memories_per_store": {
      "max": 313.0,
      "mean": 249.274,
      "n": 500,
      "p50": 248.0,
      "p95": 274.0
    },
    "recall_ms": {
      "hybrid": {
        "max": 57.648089,
        "mean": 11.536473367999998,
        "n": 500,
        "p50": 10.61137,
        "p95": 28.670799
      },
      "p1fx5": {
        "max": 204.71007999999998,
        "mean": 73.17449836999992,
        "n": 500,
        "p50": 67.121978,
        "p95": 111.01493799999999
      }
    },
    "remember_per_s_per_worker": 26098.584529823693,
    "remembers": 124637,
    "settle_ms_per_agent": {
      "max": 40487.726135000004,
      "mean": 7439.3546671239965,
      "n": 500,
      "p50": 5792.985294,
      "p95": 22143.343799
    },
    "settle_s_summed": 3719.6773335619982,
    "wall_s": 949.05633966,
    "workers": 4
  }
}
```
