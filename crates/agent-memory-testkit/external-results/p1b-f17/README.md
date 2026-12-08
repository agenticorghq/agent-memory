# F17: S3 with and without `R` and `I` (round 23)

A1b-2's gate: "S3 with `R` and `I` >= without - 1 point" on the S3 corpus (`s03_retrieval_p1a`,
`s03_retrieval_p1b`, and the vector gate's real-embedder run, which is the same suite with the
embedder loaded). Run by the bench's release build, real embedder (granite), `ni=1` / `nr=1` as
`--tune` keys:

```
agent-memory-bench run --suite S3 --backend memory|sqlite [--tune ni=1,nr=1] --out s3-<backend>-<name>.json
```

| Condition | `s03_retrieval_p1a` recall@k | ndcg@k | `s03_retrieval_p1b` recall@k / ndcg@k | p1b steps |
| --- | ---: | ---: | ---: | --- |
| with `R` and `I` (defaults) | 0.861 | 0.733 | 1.000 / 1.000 | 13 pass |
| without both (`ni=1,nr=1`) | 0.866 | 0.750 | 1.000 / 1.000 | 12 pass, 1 fail |
| without `I` (`ni=1`) | 0.866 | 0.750 | 1.000 / 1.000 | 13 pass |
| without `R` (`nr=1`) | 0.861 | 0.739 | 1.000 / 1.000 | 12 pass, 1 fail |

The memory and SQLite backends give the same numbers (files `s3-memory-*` and `s3-sqlite-*`).

**Verdict: the gate fails on `s03_retrieval_p1a`'s NDCG@k**: with is 1.7 points below without (limit 1.0);
recall@k is 0.5 below (within the limit); the P1b trace is equal on both (1.000), and its one failing
step without the factors is the trace's own `R` check, which is what the factors are for.
The loss is `I` (salience): without `I` alone the NDCG is 0.750, without `R` alone 0.739.
By subset (NDCG@k, with minus without): said/hybrid -3.7, multilingual/lexical -3.5, entity/hybrid
-2.6, paraphrase/hybrid -2.2, lexical/lexical -2.1, said/vector -1.6; the P1a corpus carries no
outcomes, feedback or use events, so `I` reorders memories by their novelty-only salience.
Defaults are not changed (round 23 brief); the decision is the architect's.
