# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.92 2.32 1.88

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 221 ms from the code snapshot (one file), 1125 ms from the table (6 of 6 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |
| held-out sentences (1000) | 1600 | 0.9770 | 0.8316 |
| NQ questions (1000) | 1600 | 0.9693 | 0.8080 |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 300 | 24.8 | 40.4 | 52.5 |
| frequent-only (their frequent terms) | 300 | 11.1 | 15.3 | 29.5 |

- warm-up: the store's files (2.8 GB) read once in 2 s

| recall (warm, render none) | calls | p50 ms | p95 ms | p99 ms | vector late |
| --- | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 300 | 25.5 | 46.6 | 56.6 | 0 |
| &nbsp;&nbsp;before embedding | | 0.5 | 0.8 | 1.3 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | |
| &nbsp;&nbsp;lexical | | 20.9 | 38.3 | 49.2 | |
| &nbsp;&nbsp;graph | | 2.4 | 5.4 | 7.9 | |
| &nbsp;&nbsp;fuse and pack | | 1.5 | 2.4 | 3.6 | |
| full (query embedded) | 300 | 62.2 | 78.4 | 92.0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.8 | 1.2 | 1.4 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.8 | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 0.5 | |
| &nbsp;&nbsp;lexical | | 22.8 | 40.1 | 54.0 | |
| &nbsp;&nbsp;graph | | 2.8 | 5.9 | 7.6 | |
| &nbsp;&nbsp;vector search | | 25.3 | 30.6 | 33.4 | |
| &nbsp;&nbsp;wait | | 5.7 | 22.2 | 28.7 | |
| &nbsp;&nbsp;fuse and pack | | 2.6 | 3.4 | 3.7 | |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 221 ms (<= 1,000) | pass |
| recall@50, held-out sentences | 0.9770 (>= 0.95) | pass |
| recall@50, NQ questions | 0.9693 (>= 0.95) | pass |
| H16 mixed (NQ questions) | p95 40.4 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 15.3 ms (<= 25) | pass |
| recall, lexical + graph | p95 46.6 ms (<= 80) | pass |
| recall, full (query embedded) | p95 78.4 ms (<= 100) | pass |

load at the end 2.78 3.09 2.39
