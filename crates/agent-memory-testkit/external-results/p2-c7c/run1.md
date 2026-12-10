# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.17 0.79 1.28

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 240 ms from the code snapshot (one file), 1338 ms from the table (6 of 4 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |
| held-out sentences (1000) | 1600 | 0.9770 | 0.8316 |
| NQ questions (1000) | 1600 | 0.9693 | 0.8080 |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 300 | 24.7 | 42.7 | 50.3 |
| frequent-only (their frequent terms) | 300 | 12.2 | 18.0 | 33.2 |

- warm-up: the store's files (2.8 GB) read once in 2 s

| recall (warm, render none) | calls | p50 ms | p95 ms | p99 ms | vector late |
| --- | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 300 | 25.2 | 45.4 | 60.0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.5 | 0.9 | 1.1 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | |
| &nbsp;&nbsp;lexical | | 20.6 | 38.3 | 51.0 | |
| &nbsp;&nbsp;graph | | 2.3 | 4.8 | 6.5 | |
| &nbsp;&nbsp;fuse and pack | | 1.5 | 2.2 | 2.5 | |
| full (query embedded) | 300 | 64.8 | 82.5 | 98.1 | 0 |
| &nbsp;&nbsp;before embedding | | 0.8 | 1.3 | 1.6 | |
| &nbsp;&nbsp;  spotting | | 0.3 | 0.6 | 1.0 | |
| &nbsp;&nbsp;  rules walk | | 0.4 | 0.5 | 0.6 | |
| &nbsp;&nbsp;lexical | | 23.9 | 43.0 | 60.5 | |
| &nbsp;&nbsp;graph | | 3.1 | 6.9 | 9.5 | |
| &nbsp;&nbsp;vector search | | 26.1 | 30.6 | 32.5 | |
| &nbsp;&nbsp;wait | | 5.5 | 21.6 | 27.7 | |
| &nbsp;&nbsp;fuse and pack | | 2.8 | 3.9 | 4.4 | |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 240 ms (<= 1,000) | pass |
| recall@50, held-out sentences | 0.9770 (>= 0.95) | pass |
| recall@50, NQ questions | 0.9693 (>= 0.95) | pass |
| H16 mixed (NQ questions) | p95 42.7 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 18.0 ms (<= 25) | pass |
| recall, lexical + graph | p95 45.4 ms (<= 80) | pass |
| recall, full (query embedded) | p95 82.5 ms (<= 100) | pass |

load at the end 2.46 2.45 1.91
