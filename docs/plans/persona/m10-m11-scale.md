# M10 and M11 · scale, write capacity and resource use

These tests used Linux on a shared VM with a two-core quota, 8 GiB
of memory and virtual storage. Both engines use SQLite. The earlier
values in this report come from the original M8/M9 run. Use the
[paired trials](m10-m11-performance.md) for a same-session comparison.
The tables below show p50 / p95 / p99 in milliseconds.

## Growing one person's archive

Every cell passed **44/44** checks, including complete evidence in
**17/17** primary retrieval cases at ten. There was one run per cell,
all on the same familiar history. Adding unrelated records tested
interference from a large archive. It introduced no new personal
questions.

| Preload | Vectors | M8/M9 Recall | M10/M11 Recall | Candidate known revision, ms | Candidate harness peak, MiB | Candidate SQLite, MiB |
|---:|---|---:|---:|---:|---:|---:|
| 1k | Off | 2.00 / 3.14 / 3.47 | 1.99 / 2.88 / 3.08 | 9.79 | 32.1 | 6.5 |
| 10k | Off | 2.30 / 3.71 / 3.82 | 2.10 / 3.99 / 4.25 | 38.62 | 74.1 | 23.7 |
| 100k | Off | 3.18 / 14.59 / 19.44 | 3.36 / 9.35 / 10.49 | 41.48 | 405.6 | 314.2 |
| 1k | Granite | 17.65 / 24.83 / 27.61 | 15.64 / 19.97 / 20.74 | 10.93 | 283.4 | 8.6 |
| 10k | Granite | 18.49 / 25.48 / 27.16 | 20.08 / 26.28 / 27.85 | 38.36 | 339.9 | 44.1 |
| 100k | Granite | 42.15 / 69.75 / 81.09 | 25.17 / 50.78 / 53.51 | 38.07 | 793.5 | 785.3 |

Of 31 Recall calls, **23** had no as-of constraint. Their timings use
nearest rank, so p99 is the slowest of 23. The other eight use effective
or knowledge time. The table shows one of these separately, a lookup
at a known revision. The 100k Granite median still exceeded 25 ms.
Differences in this small sample cannot establish a typical speedup.

Peak RSS covers the process growing and querying the store, including
the harness and any model. The SQLite column gives the largest sampled
sum of database, WAL and shared-memory file lengths during the run.
A separate process checked every 750 ms. These are transient logical
sizes. They exclude the model, may miss brief peaks and do not estimate
steady disk usage after checkpointing.

Recreate each cell on a fresh store with the locked release benchmark,
one value of `SIZE` from 1000, 10000 and 100000 and `VECTORS` set to
`on` or `off`. Keep the default settled mode and the pinned model.

```sh
target/release/agent-memory-bench persona --backend sqlite --server \
  --vectors "$VECTORS" --sizes "$SIZE" --out "$SIZE-$VECTORS.json"
```

## One CLI operation at a time

Each cell covers 200 CLI processes calling a warmed daemon over pinned
loopback TLS. New and repeated Recall use the same list in the same
order. Sorted CLI samples use zero-based index `min(n − 1, floor(n × p))`.

| Rows and request | M8/M9 | M10/M11 |
|---|---:|---:|
| 10k new Recall | 26.36 / 36.91 / 86.43 | 33.25 / 50.62 / 104.06 |
| 10k repeated Recall | 9.01 / 12.78 / 18.34 | 12.30 / 20.04 / 58.29 |
| 10k Context | 2.29 / 3.80 / 5.96 | 5.40 / 8.63 / 11.43 |
| 10k small Capture | 5.13 / 12.58 / 31.63 | 5.91 / 13.91 / 40.97 |
| 100k new Recall | 28.34 / 39.89 / 49.80 | 38.09 / 58.21 / 88.76 |
| 100k repeated Recall | 15.47 / 21.39 / 33.68 | 21.17 / 35.49 / 60.27 |
| 100k Context | 2.38 / 3.60 / 6.25 | 3.97 / 6.84 / 11.25 |
| 100k small Capture | 4.14 / 7.33 / 13.76 | 8.48 / 21.44 / 29.61 |

Both sizes missed both new-query latency targets and the Capture p99
target. In each size three new Recall requests exceeded 75 ms. One
repeated request reached 203.05 ms at 100k. Nine and 20 Captures
exceeded 15 ms at 10k and 100k, respectively. All requests completed.
Vectors were late on two new queries at 10k and one at 100k. None
were unavailable. Server-reported medians for new queries were 28
and 33 ms. The CLI alone cannot explain the missed budget.

At 100k the candidate's median repeated-query token estimate was
720.5, with a maximum of 788. Reusing the pinned ETag reduced Context
from 131 to 47 estimated tokens and a brief from 140 to 48 on both
builds. At 100k the candidate's full brief took 5.02 / 8.95 / 15.22 ms.
The same request with the ETag took 3.92 / 8.97 / 15.82 ms.

The daemon's peak RSS moved from 403.7 to 294.6 MiB at 10k and from
502.0 to 385.1 MiB at 100k. The standard CLI memory check lacked GNU
time. A separate Linux `wait4` probe used 50 Recall processes per CLI
build against the same candidate daemon at 100k. Median client peaks
were 2,242 and 2,164 KiB respectively, both with a maximum of 2,264 KiB.

## Durable write throughput

With rate limiting disabled and a commit pool of 64, each load ran
for ten seconds through `Engine::handle`. The disk's bare `fdatasync`
took 0.17 ms at p50 and 0.30 ms at p95.

| Load | Acknowledgments/s | Provisional target | Ack time, ms | Busy / failed |
|---|---:|---:|---:|---:|
| One agent, 16 clients | 5,177 | 2,000 | 2.71 / 6.20 / 7.96 | 0 / 0 |
| 100 agents, one writer each | 2,168 | 10,000 | 41.23 / 89.47 / 113.97 | 0 / 0 |

Single-agent throughput cleared the target. Aggregate throughput across
100 agents reached only 22% of its target. Rerun on the reference NVMe
host and measure queueing and sync time per writer before changing
group commit. Keep FULL synchronization and the same acknowledgment
contract.

For a separate `remember-e2e` test at 100k, time from CLI launch to
acknowledgment was 5.57 / 16.08 / 29.37 ms over a Unix socket and
7.44 / 21.69 / 27.03 ms over loopback TLS. Both completed 100/100
calls. This measures a different request from small Capture.

## Fleet access

The candidate served two clients across 20 stores containing 1,000
memories each, with at most eight stores open. This test used lexical
retrieval and a mix of 90% Recall and 10% Remember. Each distribution
used 1,000 requests. All completed. A higher Zipf exponent concentrates
requests on a few agents.

| Zipf exponent | Hit rate | Opens | Request p50 / p95, ms | Requests/s | RSS, MiB |
|---:|---:|---:|---:|---:|---:|
| 0.8 | 58% | 421 | 8.10 / 37.70 | 144 | 59.3 |
| 1.0 | 66% | 336 | 4.38 / 27.03 | 213 | 72.3 |
| 1.2 | 75% | 251 | 3.15 / 21.58 | 282 | 76.5 |

## Where the read budget goes

* At 10k rows, SQLite lexical p95 was **7.14 ms** for frequent terms
  alone, above its 3 ms budget. Mixed and rare-only queries took 0.75
  and 0.64 ms respectively. Each class used 300 queries.
* On 100,000 NQ passages with 3,452 judged queries, the default lexical
  search took 22 s, with nDCG@10 of .5297 and Recall@10 of .7432.
  Unwindowed BM25 took 224 s for .5335 and .7505. This measures a
  retrieval component and cannot establish how an agent handles a
  personal question.
* With 10k memories and 1,000 entities, the 1,000-token, k = 20 rendered
  path took 17.8 / 25.6 / 69.1 ms without reranking and 34.1 / 44.1 /
  55.2 ms with the fast local cross-encoder. Each had 300 calls.
  Keep reranking optional. The higher median alone exceeds the budget.
* At 100k, fusion and packing medians ranged from 1.24 to 1.99 ms
  across six query classes. The 32-token class had a p99 of 10.05 ms.
  Two of 100 calls in the longest class ran past the 76 ms cutoff.
  The other five classes recorded none.
* In the separate 10k engine test, 500 new requests in the 32-token
  class took 29.6 / 39.9 / 41.7 ms. Repeating them took 5.6 / 6.4 /
  9.7 ms. One vector was late on new requests in this class and two
  in the 64-token class. The model reload probe took 610 ms.

See the [verification commands](verification.md) for the benchmark
entry points and the [evidence checks](m10-m11-checks.md) for quality
and recovery results.
