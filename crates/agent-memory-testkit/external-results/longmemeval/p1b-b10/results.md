# LongMemEval-S retrieval through the engine

Backend sqlite-normal, 500 questions (419 scored), engine 5ce11487f2a5, data revision 98d7416c24c7 (file pinned: true). Recall k = 50, max_tokens = 8,000, no `as_of`.

## Turn and session (from turns) metrics, 419 scored questions

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Engine: hybrid | 0.680 | 0.699 | 0.821 | 0.735 | 0.947 | 0.788 | 0.721 | 0.881 | 0.745 | 0.971 |
| Engine: noir | 0.692 | 0.707 | 0.821 | 0.740 | 0.947 | 0.778 | 0.726 | 0.878 | 0.750 | 0.971 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.637 | 0.672 | 0.773 | 0.704 | 0.931 | 0.706 | 0.684 | 0.842 | 0.717 | 0.955 |
| Spike: hybrid, frequent-term rule off | 0.663 | 0.687 | 0.811 | 0.726 | 0.952 | 0.785 | 0.714 | 0.874 | 0.735 | 0.962 |
| Spike: lexical as designed | 0.575 | 0.631 | 0.611 | 0.641 | 0.802 | 0.606 | 0.635 | 0.628 | 0.642 | 0.804 |
| Spike: lexical, full FTS5 BM25 | 0.644 | 0.684 | 0.764 | 0.718 | 0.928 | 0.711 | 0.696 | 0.807 | 0.724 | 0.933 |
| Spike: vector | 0.549 | 0.592 | 0.721 | 0.637 | 0.890 | 0.671 | 0.622 | 0.821 | 0.656 | 0.933 |
| Official flat-bm25 (spike) | 0.489 | 0.531 | 0.592 | 0.564 | 0.804 | 0.527 | 0.540 | 0.644 | 0.572 | 0.833 |

## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine: hybrid | 0.984 / 1.000, 0.926 | 1.000 / 1.000, 0.886 | 0.733 / 0.900, 0.573 | 0.595 / 0.769, 0.660 | 0.780 / 0.866, 0.719 | 0.958 / 0.972, 0.775 |
| Engine: noir | 0.984 / 1.000, 0.932 | 1.000 / 1.000, 0.886 | 0.733 / 0.867, 0.567 | 0.587 / 0.769, 0.669 | 0.764 / 0.866, 0.714 | 0.944 / 0.972, 0.794 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.969 / 1.000, 0.908 | 0.800 / 1.000, 0.753 | 0.867 / 0.933, 0.641 | 0.504 / 0.678, 0.605 | 0.661 / 0.827, 0.683 | 0.819 / 0.958, 0.749 |
| Spike: hybrid, frequent-term rule off | 0.984 / 1.000, 0.911 | 1.000 / 1.000, 0.886 | 0.800 / 0.833, 0.571 | 0.587 / 0.777, 0.658 | 0.764 / 0.850, 0.694 | 0.958 / 0.972, 0.785 |
| Spike: lexical as designed | 0.922 / 0.922, 0.900 | 0.800 / 0.800, 0.677 | 0.533 / 0.600, 0.431 | 0.405 / 0.421, 0.529 | 0.583 / 0.622, 0.626 | 0.722 / 0.722, 0.709 |
| Spike: lexical, full FTS5 BM25 | 0.969 / 0.984, 0.941 | 0.800 / 1.000, 0.749 | 0.600 / 0.667, 0.442 | 0.504 / 0.669, 0.635 | 0.709 / 0.780, 0.695 | 0.875 / 0.972, 0.812 |
| Spike: vector | 0.922 / 0.953, 0.825 | 1.000 / 1.000, 0.800 | 0.800 / 0.900, 0.661 | 0.488 / 0.736, 0.582 | 0.583 / 0.748, 0.557 | 0.833 / 0.931, 0.682 |
| Official flat-bm25 (spike) | 0.828 / 0.859, 0.766 | 0.600 / 0.600, 0.471 | 0.400 / 0.667, 0.339 | 0.289 / 0.421, 0.429 | 0.551 / 0.638, 0.567 | 0.667 / 0.833, 0.706 |

## Calibration (evaluation §4.2, E2-3)

Grid: w_L, w_V, w_G in {0.5, 0.75, 1, 1.5, 2}, k in {20, 60} (251 settings). Objective: macro average over the six question types of turn `ndcg_any@10`. Split: stratified by question type, seed 20261203: fit 208 questions, confirm 211.

| Setting | Fit | Confirm | Fit (session NDCG@10) | Confirm (session) | All: turn NDCG@10 | All: session R_all@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| wL=1 wV=0.75 wG=0.5 k=20 | 0.751 | 0.752 | 0.759 | 0.763 | 0.735 | 0.881 |
| wL=1 wV=0.75 wG=0.75 k=20 (best; the engine's defaults) | 0.751 | 0.752 | 0.759 | 0.763 | 0.735 | 0.881 |
| wL=1 wV=0.75 wG=1 k=20 | 0.751 | 0.752 | 0.759 | 0.763 | 0.735 | 0.881 |
| wL=1 wV=0.75 wG=1.5 k=20 | 0.751 | 0.752 | 0.759 | 0.763 | 0.735 | 0.881 |
| wL=1 wV=0.75 wG=2 k=20 | 0.751 | 0.752 | 0.759 | 0.763 | 0.735 | 0.881 |
| wL=2 wV=1.5 wG=0.5 k=20 | 0.751 | 0.752 | 0.759 | 0.763 | 0.735 | 0.881 |
| wL=2 wV=1.5 wG=0.75 k=20 | 0.751 | 0.752 | 0.759 | 0.763 | 0.735 | 0.881 |
| wL=2 wV=1.5 wG=1 k=20 | 0.751 | 0.752 | 0.759 | 0.763 | 0.735 | 0.881 |
| wL=2 wV=1.5 wG=1.5 k=20 | 0.751 | 0.752 | 0.759 | 0.763 | 0.735 | 0.881 |
| wL=2 wV=1.5 wG=2 k=20 | 0.751 | 0.752 | 0.759 | 0.763 | 0.735 | 0.881 |
| wL=0.75 wV=0.5 wG=0.5 k=20 | 0.751 | 0.758 | 0.758 | 0.764 | 0.737 | 0.876 |
| wL=0.75 wV=0.5 wG=0.75 k=20 | 0.751 | 0.758 | 0.758 | 0.764 | 0.737 | 0.876 |
| wL=1 wV=1 wG=0.8 k=60 (E1 weights) | 0.735 | 0.726 | 0.742 | 0.734 | 0.706 | 0.869 |

E1 weights' rank on the fit half: 181 of 251. Best on the fit half: wL=1 wV=0.75 wG=0.75 k=20 (fit 0.751 vs E1 weights 0.735; confirm 0.752 vs E1 weights 0.726). Confirming half improves: true.

The plain seeded half (not stratified): best wL=1 wV=0.5 wG=0.75 k=20 (fit 0.752 vs E1 weights 0.714; confirm 0.747 vs E1 weights 0.727).

## Run facts

```json
{
  "cache": {
    "documents": {
      "embedded": 2162,
      "lookups": 124171,
      "memo_hits": 937,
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
        "file": "/home/user/agent-memory/spikes/lme-baseline/data/work/turns.jsonl",
        "rows": 99053
      },
      {
        "file": "/home/user/agent-memory/spikes/lme-baseline/data/work/queries.jsonl",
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
      "max": 67.131185,
      "mean": 9.05661453043028,
      "n": 125500,
      "p50": 7.8714,
      "p95": 19.575717
    },
    "ingest_ms_per_agent": {
      "max": 2072.192024,
      "mean": 518.8192171819996,
      "n": 500,
      "p50": 493.44154499999996,
      "p95": 817.315159
    },
    "ingest_s_summed": 259.4096085909998,
    "memories_per_store": {
      "max": 313.0,
      "mean": 249.274,
      "n": 500,
      "p50": 248.0,
      "p95": 274.0
    },
    "recall_ms": {
      "hybrid": {
        "max": 407.467174,
        "mean": 21.317653868000004,
        "n": 500,
        "p50": 15.052671,
        "p95": 59.594001
      },
      "noir": {
        "max": 45.41917,
        "mean": 10.572588979999992,
        "n": 500,
        "p50": 8.810781,
        "p95": 22.115709000000003
      }
    },
    "remember_per_s_per_worker": 480.46408410611303,
    "remembers": 124637,
    "settle_ms_per_agent": {
      "max": 39958.614675,
      "mean": 4865.268386222003,
      "n": 500,
      "p50": 2790.443196,
      "p95": 16486.824478
    },
    "settle_s_summed": 2432.6341931110014,
    "wall_s": 1330.14071953,
    "workers": 3
  }
}
```
