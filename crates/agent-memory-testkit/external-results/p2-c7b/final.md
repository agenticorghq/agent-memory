# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 2.98 2.75 2.84

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 1228 ms (5 of 5 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |
| held-out sentences (1000) | 1600 | 0.9770 | 0.8316 |
| NQ questions (1000) | 1600 | 0.9693 | 0.8080 |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 300 | 22.9 | 35.1 | 44.3 |
| frequent-only (their frequent terms) | 300 | 11.3 | 14.6 | 33.3 |

| recall (warm, render none) | calls | p50 ms | p95 ms | p99 ms | vector late |
| --- | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 300 | 26.1 | 42.9 | 53.7 | 0 |
| &nbsp;&nbsp;before embedding | | 0.5 | 1.1 | 1.3 | |
| &nbsp;&nbsp;  spotting | | 0.3 | 0.8 | 1.1 | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.4 | |
| &nbsp;&nbsp;lexical | | 19.6 | 33.0 | 44.5 | |
| &nbsp;&nbsp;graph | | 3.4 | 7.4 | 10.7 | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | |
| &nbsp;&nbsp;fuse and pack | | 2.0 | 3.4 | 5.0 | |
| full (query embedded) | 300 | 82.4 | 107.2 | 122.2 | 0 |
| &nbsp;&nbsp;before embedding | | 0.6 | 0.9 | 1.0 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.4 | |
| &nbsp;&nbsp;lexical | | 19.6 | 32.8 | 46.3 | |
| &nbsp;&nbsp;graph | | 2.2 | 4.6 | 5.9 | |
| &nbsp;&nbsp;vector search | | 51.8 | 76.4 | 83.6 | |
| &nbsp;&nbsp;wait | | 2.7 | 15.0 | 22.0 | |
| &nbsp;&nbsp;fuse and pack | | 2.1 | 3.2 | 4.1 | |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 1228 ms (<= 1,000) | FAIL (provisional) |
| recall@50, held-out sentences | 0.9770 (>= 0.95) | pass |
| recall@50, NQ questions | 0.9693 (>= 0.95) | pass |
| H16 mixed (NQ questions) | p95 35.1 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 14.6 ms (<= 25) | pass |
| recall, lexical + graph | p95 42.9 ms (<= 80) | pass |
| recall, full (query embedded) | p95 107.2 ms (<= 100) | FAIL (provisional) |

load at the end 2.12 2.94 2.94
