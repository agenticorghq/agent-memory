Questions scored: 419 (500 minus 30 abstention minus 51 without a user evidence turn, as officially).

### Turn granularity (user turns = the paper's round keys): turn level and turn->session aggregation

| Method | Turn R_all@5 | Turn NDCG@5 | Turn R_all@10 | Turn NDCG@10 | Session R_all@5 | Session NDCG@5 | Session R_all@10 | Session NDCG@10 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Lexical, as designed (FTS5 'complete' shape, list <= 50) | 0.575 | 0.631 | 0.611 | 0.641 | 0.606 | 0.635 | 0.628 | 0.642 |
| Vector, as designed (centred codes k' = 1,600 + exact rerank, 50) | 0.549 | 0.592 | 0.721 | 0.637 | 0.671 | 0.622 | 0.821 | 0.656 |
| **Hybrid, as designed** (RRF k = 60 of the two lists, top 50) | 0.637 | 0.672 | 0.773 | 0.704 | 0.706 | 0.684 | 0.842 | 0.717 |
| Hybrid, frequent-term rule off (RRF of unwindowed lexical 50 + vector 50) | 0.663 | 0.687 | 0.811 | 0.726 | 0.785 | 0.714 | 0.874 | 0.735 |
| Lexical, full ranking (FTS5 BM25, all terms) | 0.644 | 0.684 | 0.764 | 0.718 | 0.711 | 0.696 | 0.807 | 0.724 |
| Vector, full ranking (exact cosine) | 0.549 | 0.592 | 0.721 | 0.637 | 0.671 | 0.622 | 0.821 | 0.656 |
| Hybrid, full ranking (RRF over both full rankings) | 0.663 | 0.687 | 0.809 | 0.726 | 0.783 | 0.713 | 0.888 | 0.739 |
| Official flat-bm25 (rank_bm25 BM25Okapi, whitespace tokens), same data | 0.489 | 0.531 | 0.592 | 0.564 | 0.527 | 0.540 | 0.644 | 0.572 |

### Session granularity (one document per session: its user turns joined)

| Method | R_all@5 | NDCG@5 | R_all@10 | NDCG@10 | R_any@5 | R_any@10 |
| --- | --- | --- | --- | --- | --- | --- |
| Lexical, as designed (FTS5 'complete' shape, list <= 50) | 0.807 | 0.851 | 0.850 | 0.859 | 0.938 | 0.945 |
| Vector, as designed (centred codes k' = 1,600 + exact rerank, 50) | 0.821 | 0.841 | 0.912 | 0.864 | 0.931 | 0.971 |
| **Hybrid, as designed** (RRF k = 60 of the two lists, top 50) | 0.871 | 0.895 | 0.945 | 0.911 | 0.959 | 0.986 |
| Hybrid, frequent-term rule off (RRF of unwindowed lexical 50 + vector 50) | 0.890 | 0.904 | 0.947 | 0.917 | 0.964 | 0.986 |
| Lexical, full ranking (FTS5 BM25, all terms) | 0.869 | 0.888 | 0.926 | 0.900 | 0.957 | 0.974 |
| Vector, full ranking (exact cosine) | 0.821 | 0.841 | 0.912 | 0.864 | 0.931 | 0.971 |
| Hybrid, full ranking (RRF over both full rankings) | 0.890 | 0.904 | 0.947 | 0.917 | 0.964 | 0.986 |
| Official flat-bm25 (rank_bm25 BM25Okapi, whitespace tokens), same data | 0.742 | 0.772 | 0.823 | 0.794 | 0.888 | 0.926 |

### Paper baselines (LongMemEval_M, 500 sessions per history, original data, K = V)

| Retriever | Value | Recall@5 | NDCG@5 | Recall@10 | NDCG@10 |
| --- | --- | --- | --- | --- | --- |
| BM25 (Table 9) | session | 0.634 | 0.516 | 0.710 | 0.540 |
| Contriever (Table 9) | session | 0.723 | 0.634 | 0.823 | 0.663 |
| Stella V5 1.5B (Table 9) | session | 0.720 | 0.594 | 0.794 | 0.615 |
| Stella V5 1.5B (Table 3) | session | 0.706 | 0.617 | 0.783 | 0.638 |
| BM25 (Table 9) | round | 0.472 | 0.352 | 0.538 | 0.372 |
| Contriever (Table 9) | round | 0.589 | 0.454 | 0.747 | 0.495 |
| Stella V5 1.5B (Table 9) | round | 0.660 | 0.498 | 0.784 | 0.528 |
| Stella V5 1.5B (Table 3) | round | 0.582 | 0.481 | 0.692 | 0.512 |

### recall_any@k, turn level

| Method / granularity | @1 | @3 | @5 | @10 | @30 | @50 |
| --- | --- | --- | --- | --- | --- | --- |
| lexical / turn | 0.570 | 0.761 | 0.788 | 0.802 | 0.809 | 0.809 |
| vector / turn | 0.480 | 0.759 | 0.838 | 0.890 | 0.962 | 0.979 |
| hybrid / turn | 0.542 | 0.809 | 0.888 | 0.931 | 0.976 | 0.990 |
| hybrid_unw50 / turn | 0.547 | 0.835 | 0.900 | 0.952 | 0.981 | 0.988 |
| lexical_full / turn | 0.599 | 0.831 | 0.874 | 0.928 | 0.959 | 0.974 |
| vector_full / turn | 0.480 | 0.759 | 0.838 | 0.890 | 0.962 | 0.979 |
| hybrid_full / turn | 0.547 | 0.835 | 0.900 | 0.955 | 0.981 | 0.988 |
| bm25_official / turn | 0.453 | 0.644 | 0.716 | 0.804 | 0.897 | 0.933 |

### recall_all@k, turn level

| Method / granularity | @1 | @3 | @5 | @10 | @30 | @50 |
| --- | --- | --- | --- | --- | --- | --- |
| lexical / turn | 0.153 | 0.508 | 0.575 | 0.611 | 0.621 | 0.621 |
| vector / turn | 0.136 | 0.365 | 0.549 | 0.721 | 0.885 | 0.936 |
| hybrid / turn | 0.153 | 0.513 | 0.637 | 0.773 | 0.914 | 0.950 |
| hybrid_unw50 / turn | 0.146 | 0.504 | 0.663 | 0.811 | 0.926 | 0.962 |
| lexical_full / turn | 0.153 | 0.542 | 0.644 | 0.764 | 0.857 | 0.900 |
| vector_full / turn | 0.136 | 0.365 | 0.549 | 0.721 | 0.885 | 0.936 |
| hybrid_full / turn | 0.146 | 0.504 | 0.663 | 0.809 | 0.940 | 0.964 |
| bm25_official / turn | 0.115 | 0.403 | 0.489 | 0.592 | 0.702 | 0.768 |

### ndcg_any@k, turn level

| Method / granularity | @1 | @3 | @5 | @10 | @30 | @50 |
| --- | --- | --- | --- | --- | --- | --- |
| lexical / turn | 0.570 | 0.610 | 0.631 | 0.641 | 0.643 | 0.643 |
| vector / turn | 0.480 | 0.531 | 0.592 | 0.637 | 0.670 | 0.676 |
| hybrid / turn | 0.542 | 0.621 | 0.672 | 0.704 | 0.732 | 0.737 |
| hybrid_unw50 / turn | 0.547 | 0.630 | 0.687 | 0.726 | 0.745 | 0.749 |
| lexical_full / turn | 0.599 | 0.653 | 0.684 | 0.718 | 0.737 | 0.743 |
| vector_full / turn | 0.480 | 0.531 | 0.592 | 0.637 | 0.670 | 0.676 |
| hybrid_full / turn | 0.547 | 0.630 | 0.687 | 0.726 | 0.747 | 0.750 |
| bm25_official / turn | 0.453 | 0.495 | 0.531 | 0.564 | 0.593 | 0.603 |

### recall_any@k, session level

| Method / granularity | @1 | @3 | @5 | @10 | @30 | @50 |
| --- | --- | --- | --- | --- | --- | --- |
| lexical / turn | 0.570 | 0.771 | 0.795 | 0.804 | 0.809 | 0.809 |
| vector / turn | 0.480 | 0.835 | 0.888 | 0.933 | 0.979 | 0.979 |
| hybrid / turn | 0.542 | 0.840 | 0.907 | 0.955 | 0.990 | 0.990 |
| hybrid_unw50 / turn | 0.547 | 0.883 | 0.945 | 0.962 | 0.988 | 0.988 |
| lexical_full / turn | 0.599 | 0.850 | 0.893 | 0.933 | 0.976 | 1.000 |
| vector_full / turn | 0.480 | 0.835 | 0.888 | 0.933 | 0.986 | 1.000 |
| hybrid_full / turn | 0.547 | 0.883 | 0.943 | 0.974 | 0.990 | 1.000 |
| bm25_official / turn | 0.453 | 0.661 | 0.742 | 0.833 | 0.943 | 1.000 |
| lexical / session | 0.845 | 0.924 | 0.938 | 0.945 | 0.967 | 0.969 |
| vector / session | 0.785 | 0.907 | 0.931 | 0.971 | 0.993 | 1.000 |
| hybrid / session | 0.850 | 0.947 | 0.959 | 0.986 | 1.000 | 1.000 |
| hybrid_unw50 / session | 0.852 | 0.947 | 0.964 | 0.986 | 1.000 | 1.000 |
| lexical_full / session | 0.859 | 0.938 | 0.957 | 0.974 | 0.998 | 1.000 |
| vector_full / session | 0.785 | 0.907 | 0.931 | 0.971 | 0.993 | 1.000 |
| hybrid_full / session | 0.852 | 0.947 | 0.964 | 0.986 | 1.000 | 1.000 |
| bm25_official / session | 0.706 | 0.845 | 0.888 | 0.926 | 0.990 | 1.000 |

### recall_all@k, session level

| Method / granularity | @1 | @3 | @5 | @10 | @30 | @50 |
| --- | --- | --- | --- | --- | --- | --- |
| lexical / turn | 0.160 | 0.544 | 0.606 | 0.628 | 0.635 | 0.635 |
| vector / turn | 0.148 | 0.475 | 0.671 | 0.821 | 0.940 | 0.940 |
| hybrid / turn | 0.160 | 0.570 | 0.706 | 0.842 | 0.955 | 0.955 |
| hybrid_unw50 / turn | 0.153 | 0.582 | 0.785 | 0.874 | 0.964 | 0.964 |
| lexical_full / turn | 0.158 | 0.587 | 0.711 | 0.807 | 0.921 | 1.000 |
| vector_full / turn | 0.148 | 0.475 | 0.671 | 0.821 | 0.964 | 0.998 |
| hybrid_full / turn | 0.153 | 0.582 | 0.783 | 0.888 | 0.979 | 1.000 |
| bm25_official / turn | 0.119 | 0.437 | 0.527 | 0.644 | 0.785 | 0.990 |
| lexical / session | 0.229 | 0.745 | 0.807 | 0.850 | 0.905 | 0.919 |
| vector / session | 0.200 | 0.726 | 0.821 | 0.912 | 0.981 | 1.000 |
| hybrid / session | 0.234 | 0.809 | 0.871 | 0.945 | 0.998 | 1.000 |
| hybrid_unw50 / session | 0.224 | 0.826 | 0.890 | 0.947 | 1.000 | 1.000 |
| lexical_full / session | 0.229 | 0.802 | 0.869 | 0.926 | 0.986 | 1.000 |
| vector_full / session | 0.200 | 0.726 | 0.821 | 0.912 | 0.981 | 1.000 |
| hybrid_full / session | 0.224 | 0.826 | 0.890 | 0.947 | 1.000 | 1.000 |
| bm25_official / session | 0.179 | 0.654 | 0.742 | 0.823 | 0.957 | 1.000 |

### ndcg_any@k, session level

| Method / granularity | @1 | @3 | @5 | @10 | @30 | @50 |
| --- | --- | --- | --- | --- | --- | --- |
| lexical / turn | 0.570 | 0.617 | 0.635 | 0.642 | 0.643 | 0.643 |
| vector / turn | 0.480 | 0.572 | 0.622 | 0.656 | 0.676 | 0.676 |
| hybrid / turn | 0.542 | 0.637 | 0.684 | 0.717 | 0.737 | 0.737 |
| hybrid_unw50 / turn | 0.547 | 0.657 | 0.714 | 0.735 | 0.749 | 0.749 |
| lexical_full / turn | 0.599 | 0.664 | 0.696 | 0.724 | 0.744 | 0.752 |
| vector_full / turn | 0.480 | 0.572 | 0.622 | 0.656 | 0.678 | 0.682 |
| hybrid_full / turn | 0.547 | 0.657 | 0.713 | 0.739 | 0.752 | 0.754 |
| bm25_official / turn | 0.453 | 0.504 | 0.540 | 0.572 | 0.605 | 0.627 |
| lexical / session | 0.845 | 0.837 | 0.851 | 0.859 | 0.868 | 0.870 |
| vector / session | 0.785 | 0.818 | 0.841 | 0.864 | 0.875 | 0.877 |
| hybrid / session | 0.850 | 0.884 | 0.895 | 0.911 | 0.919 | 0.919 |
| hybrid_unw50 / session | 0.852 | 0.892 | 0.904 | 0.917 | 0.925 | 0.925 |
| lexical_full / session | 0.859 | 0.873 | 0.888 | 0.900 | 0.911 | 0.912 |
| vector_full / session | 0.785 | 0.818 | 0.841 | 0.864 | 0.875 | 0.877 |
| hybrid_full / session | 0.852 | 0.892 | 0.904 | 0.917 | 0.925 | 0.925 |
| bm25_official / session | 0.706 | 0.745 | 0.772 | 0.794 | 0.820 | 0.825 |

### Per question type: session-level recall_all@5 / @10 (turn granularity, turn->session)

| Method | single-session-user (n=64) | single-session-assistant (n=5) | single-session-preference (n=30) | multi-session (n=121) | temporal-reasoning (n=127) | knowledge-update (n=72) |
| --- | --- | --- | --- | --- | --- | --- |
| lexical | 0.922 / 0.922 | 0.800 / 0.800 | 0.533 / 0.600 | 0.405 / 0.421 | 0.583 / 0.622 | 0.722 / 0.722 |
| vector | 0.922 / 0.953 | 1.000 / 1.000 | 0.800 / 0.900 | 0.488 / 0.736 | 0.583 / 0.748 | 0.833 / 0.931 |
| hybrid | 0.969 / 1.000 | 0.800 / 1.000 | 0.867 / 0.933 | 0.504 / 0.678 | 0.661 / 0.827 | 0.819 / 0.958 |
| hybrid_unw50 | 0.984 / 1.000 | 1.000 / 1.000 | 0.800 / 0.833 | 0.587 / 0.777 | 0.764 / 0.850 | 0.958 / 0.972 |
| lexical_full | 0.969 / 0.984 | 0.800 / 1.000 | 0.600 / 0.667 | 0.504 / 0.669 | 0.709 / 0.780 | 0.875 / 0.972 |
| vector_full | 0.922 / 0.953 | 1.000 / 1.000 | 0.800 / 0.900 | 0.488 / 0.736 | 0.583 / 0.748 | 0.833 / 0.931 |
| hybrid_full | 0.969 / 1.000 | 1.000 / 1.000 | 0.800 / 0.900 | 0.587 / 0.785 | 0.764 / 0.866 | 0.958 / 0.986 |
| bm25_official | 0.828 / 0.859 | 0.600 / 0.600 | 0.400 / 0.667 | 0.289 / 0.421 | 0.551 / 0.638 | 0.667 / 0.833 |

### Diagnostics

```
{
 "turn_lexical_literal_reading_empty": 5,
 "turn_lexical_class": {
  "mixed": 484,
  "frequent_only": 16
 },
 "turn_lexical_len": {
  "mean": 9.322,
  "p10": 3.0,
  "p50": 8.0,
  "lt5": 106,
  "lt10": 335,
  "lt50": 484
 },
 "turn_lexical_matched": {
  "mean": 215.68,
  "p10": 189.0,
  "p50": 218.0,
  "lt5": 0,
  "lt10": 0,
  "lt50": 0
 },
 "turn_centred_recall50_k50": {
  "mean": 0.68956,
  "min": 0.4
 },
 "turn_sign_recall50_k50": {
  "mean": 0.67752,
  "min": 0.46
 },
 "turn_centred_recall50_k100": {
  "mean": 0.89628,
  "min": 0.68
 },
 "turn_sign_recall50_k100": {
  "mean": 0.8957200000000001,
  "min": 0.62
 },
 "turn_centred_recall50_k200": {
  "mean": 0.9926400000000001,
  "min": 0.88
 },
 "turn_sign_recall50_k200": {
  "mean": 0.9958800000000001,
  "min": 0.9
 },
 "session_lexical_literal_reading_empty": 160,
 "session_lexical_class": {
  "mixed": 109,
  "frequent_only": 391
 },
 "session_lexical_len": {
  "mean": 35.142,
  "p10": 1.0,
  "p50": 44.0,
  "lt5": 109,
  "lt10": 109,
  "lt50": 482
 },
 "session_lexical_matched": {
  "mean": 45.478,
  "p10": 41.0,
  "p50": 45.0,
  "lt5": 0,
  "lt10": 0,
  "lt50": 437
 },
 "session_centred_recall50_k50": {
  "mean": 0.9934400000000001,
  "min": 0.86
 },
 "session_sign_recall50_k50": {
  "mean": 0.9931599999999999,
  "min": 0.86
 },
 "session_centred_recall50_k100": {
  "mean": 1.0,
  "min": 1.0
 },
 "session_sign_recall50_k100": {
  "mean": 1.0,
  "min": 1.0
 },
 "session_centred_recall50_k200": {
  "mean": 1.0,
  "min": 1.0
 },
 "session_sign_recall50_k200": {
  "mean": 1.0,
  "min": 1.0
 }
}
```
