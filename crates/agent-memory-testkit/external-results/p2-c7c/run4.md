# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 2.92 3.02 2.83

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 175 ms from the code snapshot (file used: yes), 969 ms from the table (6 of 6 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |
| held-out sentences (1000) | 1600 | 0.9770 | 0.8316 |
| NQ questions (1000) | 1600 | 0.9693 | 0.8080 |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 300 | 27.4 | 42.8 | 62.4 |
| frequent-only (their frequent terms) | 300 | 16.7 | 22.2 | 30.0 |

- warm-up: the store's files (2.8 GB) read once in 2 s

| recall (warm, render none) | calls | p50 ms | p95 ms | p99 ms | vector late |
| --- | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 300 | 22.5 | 37.1 | 51.7 | 0 |
| &nbsp;&nbsp;before embedding | | 0.4 | 0.7 | 0.8 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.3 | 0.5 | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.4 | |
| &nbsp;&nbsp;lexical | | 18.1 | 31.8 | 47.2 | |
| &nbsp;&nbsp;graph | | 1.9 | 4.0 | 5.7 | |
| &nbsp;&nbsp;fuse and pack | | 1.2 | 1.8 | 2.9 | |
| full (query embedded) | 300 | 56.6 | 73.9 | 84.6 | 0 |
| &nbsp;&nbsp;before embedding | | 0.7 | 1.1 | 1.3 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.7 | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | |
| &nbsp;&nbsp;lexical | | 21.0 | 39.6 | 51.2 | |
| &nbsp;&nbsp;graph | | 2.4 | 5.9 | 7.5 | |
| &nbsp;&nbsp;vector search | | 21.0 | 29.1 | 31.4 | |
| &nbsp;&nbsp;wait | | 4.7 | 19.5 | 24.9 | |
| &nbsp;&nbsp;fuse and pack | | 2.2 | 3.2 | 3.6 | |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 175 ms (<= 1,000) | pass |
| recall@50, held-out sentences | 0.9770 (>= 0.95) | pass |
| recall@50, NQ questions | 0.9693 (>= 0.95) | pass |
| H16 mixed (NQ questions) | p95 42.8 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 22.2 ms (<= 25) | pass |
| recall, lexical + graph | p95 37.1 ms (<= 80) | pass |
| recall, full (query embedded) | p95 73.9 ms (<= 100) | pass |

load at the end 2.63 3.26 3.02
