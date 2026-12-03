# LongMemEval-S retrieval through the engine

Backend sqlite, 500 questions (419 scored), engine 8ac4c964a947 (modified), data revision 98d7416c24c7 (file pinned: true). Recall k = 50, max_tokens = 8,000, no `as_of`.

## Turn and session (from turns) metrics, 419 scored questions

| Row | Turn R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 | Session R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Engine: hybrid | 0.663 | 0.690 | 0.807 | 0.727 | 0.947 | 0.785 | 0.716 | 0.874 | 0.737 | 0.959 |
| Engine: lexical | 0.652 | 0.690 | 0.764 | 0.722 | 0.928 | 0.716 | 0.702 | 0.811 | 0.728 | 0.933 |
| Engine: vector | 0.549 | 0.593 | 0.723 | 0.638 | 0.890 | 0.671 | 0.622 | 0.826 | 0.658 | 0.938 |
| Engine: graph | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 |
| Engine: lexical+vector | 0.663 | 0.690 | 0.807 | 0.727 | 0.947 | 0.785 | 0.716 | 0.874 | 0.737 | 0.959 |
| Engine: lexical_no_floor | 0.568 | 0.634 | 0.606 | 0.643 | 0.800 | 0.601 | 0.637 | 0.625 | 0.645 | 0.804 |
| Engine: hybrid_no_floor | 0.625 | 0.666 | 0.776 | 0.701 | 0.931 | 0.702 | 0.680 | 0.845 | 0.714 | 0.957 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.637 | 0.672 | 0.773 | 0.704 | 0.931 | 0.706 | 0.684 | 0.842 | 0.717 | 0.955 |
| Spike: hybrid, frequent-term rule off | 0.663 | 0.687 | 0.811 | 0.726 | 0.952 | 0.785 | 0.714 | 0.874 | 0.735 | 0.962 |
| Spike: lexical as designed | 0.575 | 0.631 | 0.611 | 0.641 | 0.802 | 0.606 | 0.635 | 0.628 | 0.642 | 0.804 |
| Spike: lexical, full FTS5 BM25 | 0.644 | 0.684 | 0.764 | 0.718 | 0.928 | 0.711 | 0.696 | 0.807 | 0.724 | 0.933 |
| Spike: vector | 0.549 | 0.592 | 0.721 | 0.637 | 0.890 | 0.671 | 0.622 | 0.821 | 0.656 | 0.933 |
| Official flat-bm25 (spike) | 0.489 | 0.531 | 0.592 | 0.564 | 0.804 | 0.527 | 0.540 | 0.644 | 0.572 | 0.833 |

## Per question type: session R_all@5 / R_all@10 (from turns), turn NDCG@10

| Row | single-session-user (64) | single-session-assistant (5) | single-session-preference (30) | multi-session (121) | temporal-reasoning (127) | knowledge-update (72) |
| --- | --- | --- | --- | --- | --- | --- |
| Engine: hybrid | 0.969 / 1.000, 0.910 | 1.000 / 1.000, 0.886 | 0.800 / 0.833, 0.585 | 0.595 / 0.785, 0.660 | 0.764 / 0.843, 0.696 | 0.958 / 0.972, 0.778 |
| Engine: lexical | 0.984 / 0.984, 0.941 | 0.800 / 1.000, 0.749 | 0.600 / 0.667, 0.446 | 0.512 / 0.678, 0.638 | 0.709 / 0.787, 0.703 | 0.875 / 0.972, 0.813 |
| Engine: vector | 0.922 / 0.969, 0.825 | 1.000 / 1.000, 0.800 | 0.800 / 0.900, 0.662 | 0.488 / 0.736, 0.584 | 0.583 / 0.756, 0.557 | 0.833 / 0.931, 0.682 |
| Engine: lexical+vector | 0.969 / 1.000, 0.910 | 1.000 / 1.000, 0.886 | 0.800 / 0.833, 0.585 | 0.595 / 0.785, 0.660 | 0.764 / 0.843, 0.696 | 0.958 / 0.972, 0.778 |
| Engine: lexical_no_floor | 0.922 / 0.922, 0.900 | 0.800 / 0.800, 0.671 | 0.533 / 0.600, 0.428 | 0.405 / 0.421, 0.534 | 0.575 / 0.622, 0.631 | 0.708 / 0.708, 0.705 |
| Engine: hybrid_no_floor | 0.969 / 1.000, 0.908 | 0.800 / 1.000, 0.753 | 0.867 / 0.933, 0.647 | 0.496 / 0.686, 0.608 | 0.654 / 0.827, 0.674 | 0.819 / 0.958, 0.742 |
| Spike: hybrid as designed (2 % rule, no floor) | 0.969 / 1.000, 0.908 | 0.800 / 1.000, 0.753 | 0.867 / 0.933, 0.641 | 0.504 / 0.678, 0.605 | 0.661 / 0.827, 0.683 | 0.819 / 0.958, 0.749 |
| Spike: hybrid, frequent-term rule off | 0.984 / 1.000, 0.911 | 1.000 / 1.000, 0.886 | 0.800 / 0.833, 0.571 | 0.587 / 0.777, 0.658 | 0.764 / 0.850, 0.694 | 0.958 / 0.972, 0.785 |
| Spike: lexical as designed | 0.922 / 0.922, 0.900 | 0.800 / 0.800, 0.677 | 0.533 / 0.600, 0.431 | 0.405 / 0.421, 0.529 | 0.583 / 0.622, 0.626 | 0.722 / 0.722, 0.709 |
| Spike: lexical, full FTS5 BM25 | 0.969 / 0.984, 0.941 | 0.800 / 1.000, 0.749 | 0.600 / 0.667, 0.442 | 0.504 / 0.669, 0.635 | 0.709 / 0.780, 0.695 | 0.875 / 0.972, 0.812 |
| Spike: vector | 0.922 / 0.953, 0.825 | 1.000 / 1.000, 0.800 | 0.800 / 0.900, 0.661 | 0.488 / 0.736, 0.582 | 0.583 / 0.748, 0.557 | 0.833 / 0.931, 0.682 |
| Official flat-bm25 (spike) | 0.828 / 0.859, 0.766 | 0.600 / 0.600, 0.471 | 0.400 / 0.667, 0.339 | 0.289 / 0.421, 0.429 | 0.551 / 0.638, 0.567 | 0.667 / 0.833, 0.706 |

## Hybrid minus the better single generator (turn NDCG@10; session R_all@10)

| Type | Hybrid | Lexical | Vector | Hybrid - better (NDCG@10) | Hybrid - better (session R_all@10) |
| --- | ---: | ---: | ---: | ---: | ---: |
| all | 0.727 | 0.722 | 0.638 | +0.005 | +0.048 |
| single-session-user | 0.910 | 0.941 | 0.825 | -0.031 | +0.016 |
| single-session-assistant | 0.886 | 0.749 | 0.800 | +0.086 | +0.000 |
| single-session-preference | 0.585 | 0.446 | 0.662 | -0.077 | -0.067 |
| multi-session | 0.660 | 0.638 | 0.584 | +0.023 | +0.050 |
| temporal-reasoning | 0.696 | 0.703 | 0.557 | -0.007 | +0.055 |
| knowledge-update | 0.778 | 0.813 | 0.682 | -0.035 | +0.000 |

## Calibration (evaluation §4.2, E2-3)

Grid: w_L, w_V, w_G in {0.5, 0.75, 1, 1.5, 2}, k in {20, 60} (251 settings). Objective: macro average over the six question types of turn `ndcg_any@10`. Split seed 20261203: fit 209 questions, confirm 210.

| Setting | Fit | Confirm | Fit (session NDCG@10) | Confirm (session) | All: turn NDCG@10 | All: session R_all@10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| wL=1 wV=0.75 wG=0.5 k=20 (best) | 0.751 | 0.747 | 0.757 | 0.759 | 0.740 | 0.881 |
| wL=1 wV=0.75 wG=0.75 k=20 | 0.751 | 0.747 | 0.757 | 0.759 | 0.740 | 0.881 |
| wL=1 wV=0.75 wG=1 k=20 | 0.751 | 0.747 | 0.757 | 0.759 | 0.740 | 0.881 |
| wL=1 wV=0.75 wG=1.5 k=20 | 0.751 | 0.747 | 0.757 | 0.759 | 0.740 | 0.881 |
| wL=1 wV=0.75 wG=2 k=20 | 0.751 | 0.747 | 0.757 | 0.759 | 0.740 | 0.881 |
| wL=2 wV=1.5 wG=0.5 k=20 | 0.751 | 0.747 | 0.757 | 0.759 | 0.740 | 0.881 |
| wL=2 wV=1.5 wG=0.75 k=20 | 0.751 | 0.747 | 0.757 | 0.759 | 0.740 | 0.881 |
| wL=2 wV=1.5 wG=1 k=20 | 0.751 | 0.747 | 0.757 | 0.759 | 0.740 | 0.881 |
| wL=2 wV=1.5 wG=1.5 k=20 | 0.751 | 0.747 | 0.757 | 0.759 | 0.740 | 0.881 |
| wL=2 wV=1.5 wG=2 k=20 | 0.751 | 0.747 | 0.757 | 0.759 | 0.740 | 0.881 |
| wL=0.75 wV=0.5 wG=0.5 k=20 | 0.751 | 0.748 | 0.757 | 0.757 | 0.741 | 0.876 |
| wL=0.75 wV=0.5 wG=0.75 k=20 | 0.751 | 0.748 | 0.757 | 0.757 | 0.741 | 0.876 |
| wL=1 wV=1 wG=0.8 k=60 (default) | 0.733 | 0.746 | 0.742 | 0.753 | 0.727 | 0.874 |

Default rank on the fit half: 146 of 251. Best on the fit half: wL=1 wV=0.75 wG=0.5 k=20 (fit 0.751 vs default 0.733; confirm 0.747 vs default 0.746). Confirming half improves: true.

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
      "embedded": 0,
      "lookups": 500,
      "memo_hits": 0,
      "table_hit_rate": 1.0,
      "table_hits": 500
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
      "max": 65.118093,
      "mean": 8.936620575601532,
      "n": 125500,
      "p50": 7.677441999999999,
      "p95": 18.113691000000003
    },
    "ingest_ms_per_agent": {
      "max": 6926.640569,
      "mean": 486.4305703040003,
      "n": 500,
      "p50": 461.47206,
      "p95": 634.3840299999999
    },
    "ingest_s_summed": 243.21528515200015,
    "memories_per_store": {
      "max": 313.0,
      "mean": 249.274,
      "n": 500,
      "p50": 248.0,
      "p95": 274.0
    },
    "recall_ms": {
      "graph": {
        "max": 6.008081,
        "mean": 0.2693907939999999,
        "n": 500,
        "p50": 0.18835100000000002,
        "p95": 0.475112
      },
      "hybrid": {
        "max": 287.07320200000004,
        "mean": 16.50741314199999,
        "n": 500,
        "p50": 14.072028,
        "p95": 28.755262000000002
      },
      "hybrid_no_floor": {
        "max": 26.311525999999997,
        "mean": 7.370688904000005,
        "n": 500,
        "p50": 6.3882080000000006,
        "p95": 14.791493
      },
      "hybrid_repeat": {
        "max": 34.698008,
        "mean": 9.079200518000002,
        "n": 500,
        "p50": 7.836589999999999,
        "p95": 18.216635
      },
      "lexical": {
        "max": 25.036874,
        "mean": 7.5399540320000025,
        "n": 500,
        "p50": 6.447174,
        "p95": 16.640464
      },
      "lexical+vector": {
        "max": 31.029039,
        "mean": 9.136704771999998,
        "n": 500,
        "p50": 7.712744,
        "p95": 18.039636
      },
      "lexical_no_floor": {
        "max": 17.582642999999997,
        "mean": 3.9942667160000003,
        "n": 500,
        "p50": 3.055595,
        "p95": 9.778578
      },
      "vector": {
        "max": 14.880838,
        "mean": 4.6775461860000025,
        "n": 500,
        "p50": 4.0938,
        "p95": 8.739583
      }
    },
    "remember_per_s_per_worker": 512.4554565808095,
    "remembers": 124637,
    "settle_ms_per_agent": {
      "max": 42391.047782,
      "mean": 2984.8009807280027,
      "n": 500,
      "p50": 1581.2972009999999,
      "p95": 10784.270779
    },
    "settle_s_summed": 1492.4004903640014,
    "wall_s": 747.087142253,
    "workers": 4
  }
}
```
