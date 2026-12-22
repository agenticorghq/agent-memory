# LongMemEval-S retrieval through the engine

Backend memory, 500 questions (419 scored), engine a942c1e84795 (modified), data revision 98d7416c24c7 (file pinned: true). Recall k = 200, max_tokens = 32000, no `as_of`.

## Turn and session (from turns) metrics, 419 scored questions

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Engine: hybrid | 0.332 | 0.486 | 0.332 | 0.486 | 0.671 | 0.348 | 0.486 | 0.348 | 0.486 | 0.671 |
| Engine: p1fx5 | 0.339 | 0.496 | 0.339 | 0.496 | 0.683 | 0.358 | 0.496 | 0.358 | 0.496 | 0.683 |

## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine: hybrid | 0.875 / 0.875, 0.875 | 0.600 / 0.600, 0.600 | 0.433 / 0.433, 0.355 | 0.091 / 0.091, 0.318 | 0.173 / 0.173, 0.343 | 0.569 / 0.569, 0.722 |
| Engine: p1fx5 | 0.906 / 0.906, 0.906 | 0.600 / 0.600, 0.600 | 0.400 / 0.400, 0.286 | 0.107 / 0.107, 0.339 | 0.189 / 0.189, 0.357 | 0.556 / 0.556, 0.721 |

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
      "max": 61.623073,
      "mean": 13.544079436,
      "n": 500,
      "p50": 10.722650999999999,
      "p95": 29.655395000000002
    },
    "ingest_s_summed": 6.772039718,
    "memories_per_store": {
      "max": 313.0,
      "mean": 249.274,
      "n": 500,
      "p50": 248.0,
      "p95": 274.0
    },
    "recall_ms": {
      "hybrid": {
        "max": 977.7019409999999,
        "mean": 313.3560812559999,
        "n": 500,
        "p50": 280.368037,
        "p95": 579.6345819999999
      },
      "p1fx5": {
        "max": 796.3253689999999,
        "mean": 225.31708244799987,
        "n": 500,
        "p50": 184.72546400000002,
        "p95": 517.478739
      }
    },
    "remember_per_s_per_worker": 18404.64692915435,
    "remembers": 124637,
    "settle_ms_per_agent": {
      "max": 47168.433571999994,
      "mean": 7575.817115988005,
      "n": 500,
      "p50": 6032.403216,
      "p95": 22370.909499
    },
    "settle_s_summed": 3787.9085579940024,
    "wall_s": 1022.48609632,
    "workers": 4
  }
}
```
