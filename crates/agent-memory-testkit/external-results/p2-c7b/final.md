# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.64 2.77 2.82

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 1372 ms (5 of 5 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |
| held-out sentences (1000) | 1600 | 0.9770 | 0.8316 |
| NQ questions (1000) | 1600 | 0.9693 | 0.8080 |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 300 | 22.5 | 35.2 | 56.7 |
| frequent-only (their frequent terms) | 300 | 10.7 | 14.0 | 26.2 |

| recall (warm, render none) | calls | p50 ms | p95 ms | p99 ms | vector late |
| --- | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 300 | 25.3 | 38.9 | 49.6 | 0 |
| &nbsp;&nbsp;before embedding | | 0.5 | 0.8 | 1.1 | |
| &nbsp;&nbsp;  spotting | | 0.3 | 0.6 | 0.8 | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.3 | |
| &nbsp;&nbsp;lexical | | 18.9 | 30.7 | 43.5 | |
| &nbsp;&nbsp;graph | | 3.3 | 6.2 | 8.5 | |
| &nbsp;&nbsp;fuse and pack | | 1.9 | 3.0 | 4.0 | |
| full (query embedded) | 300 | 81.0 | 124.2 | 134.7 | 0 |
| &nbsp;&nbsp;before embedding | | 0.6 | 0.9 | 1.3 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.7 | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.4 | 0.5 | |
| &nbsp;&nbsp;lexical | | 20.9 | 36.6 | 47.3 | |
| &nbsp;&nbsp;graph | | 2.4 | 4.5 | 6.0 | |
| &nbsp;&nbsp;vector search | | 50.6 | 87.9 | 103.7 | |
| &nbsp;&nbsp;wait | | 2.4 | 15.8 | 20.1 | |
| &nbsp;&nbsp;fuse and pack | | 2.2 | 3.3 | 3.8 | |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 1372 ms (<= 1,000) | FAIL (provisional) |
| recall@50, held-out sentences | 0.9770 (>= 0.95) | pass |
| recall@50, NQ questions | 0.9693 (>= 0.95) | pass |
| H16 mixed (NQ questions) | p95 35.2 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 14.0 ms (<= 25) | pass |
| recall, lexical + graph | p95 38.9 ms (<= 80) | pass |
| recall, full (query embedded) | p95 124.2 ms (<= 100) | FAIL (provisional) |

load at the end 2.42 3.04 2.96
