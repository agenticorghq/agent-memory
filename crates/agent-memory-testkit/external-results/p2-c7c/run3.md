# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 2.64 3.05 2.39

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 268 ms from the code snapshot (one file), 1168 ms from the table (6 of 6 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |
| held-out sentences (1000) | 1600 | 0.9770 | 0.8316 |
| NQ questions (1000) | 1600 | 0.9693 | 0.8080 |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 300 | 27.0 | 45.5 | 65.3 |
| frequent-only (their frequent terms) | 300 | 16.1 | 19.5 | 31.6 |

- warm-up: the store's files (2.8 GB) read once in 2 s

| recall (warm, render none) | calls | p50 ms | p95 ms | p99 ms | vector late |
| --- | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 300 | 22.7 | 36.6 | 44.6 | 0 |
| &nbsp;&nbsp;before embedding | | 0.4 | 0.7 | 1.0 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.3 | 0.5 | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.5 | |
| &nbsp;&nbsp;lexical | | 18.3 | 31.1 | 40.3 | |
| &nbsp;&nbsp;graph | | 2.0 | 4.2 | 5.6 | |
| &nbsp;&nbsp;fuse and pack | | 1.3 | 1.9 | 2.4 | |
| full (query embedded) | 300 | 58.2 | 74.4 | 86.9 | 0 |
| &nbsp;&nbsp;before embedding | | 0.7 | 1.2 | 1.5 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.7 | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 0.7 | |
| &nbsp;&nbsp;lexical | | 21.8 | 40.2 | 51.9 | |
| &nbsp;&nbsp;graph | | 2.6 | 5.9 | 8.1 | |
| &nbsp;&nbsp;vector search | | 22.4 | 28.3 | 33.3 | |
| &nbsp;&nbsp;wait | | 4.6 | 19.4 | 26.8 | |
| &nbsp;&nbsp;fuse and pack | | 2.4 | 3.4 | 4.2 | |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 268 ms (<= 1,000) | pass |
| recall@50, held-out sentences | 0.9770 (>= 0.95) | pass |
| recall@50, NQ questions | 0.9693 (>= 0.95) | pass |
| H16 mixed (NQ questions) | p95 45.5 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 19.5 ms (<= 25) | pass |
| recall, lexical + graph | p95 36.6 ms (<= 80) | pass |
| recall, full (query embedded) | p95 74.4 ms (<= 100) | pass |

load at the end 2.41 3.24 2.70
