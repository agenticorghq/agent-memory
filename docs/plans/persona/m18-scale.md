# M18 · Archive scale and local component timings

[Results](m18-results.md) · [Service trials](m18-service.md) ·
[Memory trace](m18-memory.md) · [Verification](m18-verification.md)

All measurements below ran on the 2-vCPU ARM64 Linux 6.18.58 container
(`8 GiB` RAM, Rust `1.100.1`, no AVX-512) using the frozen Linux M18
(`a416015`) and M17 (`59fc8f2`) binaries.

## Scaling one settled history (1k / 10k / 100k)

All six SQLite server configurations passed `44/44` on both M17 and M18
with zero residual temporary files. Times report nearest-rank
`p50 / p95 / p99` in milliseconds across the 31 Recall requests per run.

| Records | Vectors | Peak RSS MiB M17 / M18 | M17 Recall (ms) | M18 Recall (ms) |
| ---: | --- | ---: | ---: | ---: |
| 1k | Off | 31.3 / 31.5 | 1.84 / 23.19 / 28.88 | 2.08 / 21.36 / 21.72 |
| 10k | Off | 61.3 / 60.4 | 1.60 / 21.44 / 51.95 | 1.44 / 28.48 / 40.90 |
| 100k | Off | 346.1 / **177.0** | 2.66 / 21.52 / 49.48 | **1.81 / 17.81 / 47.68** |
| 1k | On | 286.7 / 287.5 | 20.74 / 30.00 / 32.90 | **8.50 / 21.34 / 24.35** |
| 10k | On | 294.9 / 287.3 | 18.14 / 29.74 / 39.78 | **12.27 / 22.62 / 47.45** |
| 100k | On | 736.9 / **297.5** | 22.91 / 53.59 / 68.00 | **15.33 / 40.26 / 45.62** |

At 100k with real vectors enabled, M18 cut Recall median latency by
`33.1%` (`22.91 → 15.33 ms`) and p99 by `32.9%` (`68.00 → 45.62 ms`)
while reducing peak process RSS by `439.4 MiB` (`736.9 → 297.5 MiB`).

## Query length and encoder cost (10k memories)

From `recall_latency_by_query_length` (`500` calls per cell, `6,000`
total calls, engine time from call read to `Result`). Every class had
**`0 / 500` late vectors** (`0.0%`).

| Input tokens | M18 cold p50 / p95 / p99 (ms) | M18 warm p50 / p95 / p99 (ms) | Late |
| ---: | ---: | ---: | ---: |
| ≤8 | 13.7 / 19.4 / 25.8 | 3.8 / 7.2 / 9.5 | 0/500 |
| 16 | 19.0 / 26.6 / 35.8 | 4.0 / 7.1 / 10.7 | 0/500 |
| 32 | 28.8 / 36.8 / 41.4 | 5.2 / 7.4 / 9.5 | 0/500 |
| 64 | 30.3 / 38.6 / 48.2 | 5.1 / 9.5 / 11.9 | 0/500 |
| 128 | 31.3 / 40.7 / 48.1 | 5.9 / 9.5 / 11.2 | 0/500 |
| 512 | 31.0 / 40.5 / 48.8 | 8.1 / 12.5 / 15.8 | 0/500 |

In the separate 70-call `recall_branch_timing` probe (`10,000` memories):

| Tokens | Standalone embed p50 / p95 | `embed_first` total p50 / p95 | Lexical p50 / p95 | Vector search p50 / p95 | Reader wait |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | — | 12.8 / 17.6 ms | 0.8 / 1.6 ms | 2.7 / 3.6 ms | 0.0 / 0.0 ms |
| 16 | 13.0 / 17.0 ms | 17.0 / 22.4 ms | 1.3 / 2.2 ms | 2.8 / 3.8 ms | 0.0 / 0.0 ms |
| 32 | 25.7 / 32.5 ms | 37.9 / 77.8 ms | 3.1 / 10.2 ms | 3.6 / 5.3 ms | 0.0 / 0.0 ms |

## Local component probes

* **CLI budgets (`budgets.rs`, Linux ARM64):** stripped `agent-memory`
  size **`1,446,720` bytes** (identical SHA-256 to M17 Linux CLI);
  process exec floor `0.39 / 0.99 ms` (p50 / p95), Unix socket
  `0.56 / 1.57 ms`, loopback TLS `0.85 / 1.99 ms`, peak RSS `2,464 KiB`
  (`2.41 MiB`).
* **Verifier cost (`report_verification_cost`, SQLite, 200 calls/row,
  p50 / p95 / p99 in µs):**
  - Direct: `21 / 27 / 55 µs`
  - Nominal: `26 / 42 / 85 µs`
  - Missing: `20 / 24 / 40 µs`
  - Pair: `24 / 70 / 99 µs`
* **Cross-encoder (`rerank::speed_report`):** `20` pairs in `334.0 ms`
  on `/models/rerank-best`.
* **SQLite lexical (`lexical --rows 10000 --queries 300`, p50 / p95 / p99 ms):**
  - M17: frequent-only `5.93 / 8.63 / 10.66`, mixed `0.41 / 0.59 / 1.40`, rare-only `0.37 / 0.67 / 1.42`.
  - M18: frequent-only `6.29 / 9.00 / 11.21` (above `3 ms` p95 budget, unchanged from M17), mixed `0.44 / 0.62 / 1.08` (pass), rare-only `0.38 / 0.64 / 1.03` (pass).
* **Unavailable external corpus benchmarks (disclosed open checks):**
  `CORPORA_DIR` (`s3-real` BEIR NQ / codes and 10k corpus `scale` with
  fast reranker) and `LME_DATA` (`LongMemEval-S`) were not present on
  this host and were not fabricated or substituted.
