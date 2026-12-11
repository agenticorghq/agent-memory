# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.27 2.08 2.24

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 169 ms from the code snapshot (file used: yes), 1020 ms from the table (6 of 6 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |
| held-out sentences (1000) | 1600 | 0.9770 | 0.8316 |
| NQ questions (1000) | 1600 | 0.9693 | 0.8080 |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 300 | 23.2 | 34.1 | 47.2 |
| frequent-only (their frequent terms) | 300 | 10.7 | 14.6 | 29.1 |

- warm-up: the store's files (2.8 GB) read once in 2 s

| recall (warm, render none) | calls | p50 ms | p95 ms | p99 ms | vector late |
| --- | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 300 | 21.0 | 32.6 | 45.5 | 0 |
| &nbsp;&nbsp;before embedding | | 0.4 | 0.6 | 0.7 | |
| &nbsp;&nbsp;  spotting | | 0.1 | 0.3 | 0.4 | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.3 | |
| &nbsp;&nbsp;lexical | | 17.1 | 28.0 | 42.0 | |
| &nbsp;&nbsp;graph | | 1.8 | 4.0 | 5.0 | |
| &nbsp;&nbsp;fuse and pack | | 1.1 | 1.5 | 1.8 | |
| full (query embedded) | 300 | 44.3 | 55.0 | 68.4 | 0 |
| &nbsp;&nbsp;before embedding | | 0.5 | 0.8 | 1.0 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.4 | |
| &nbsp;&nbsp;lexical | | 17.5 | 29.8 | 43.2 | |
| &nbsp;&nbsp;graph | | 2.0 | 4.0 | 5.6 | |
| &nbsp;&nbsp;vector search | | 17.2 | 20.8 | 23.0 | |
| &nbsp;&nbsp;wait | | 3.2 | 14.9 | 19.9 | |
| &nbsp;&nbsp;fuse and pack | | 1.7 | 2.5 | 2.9 | |

- fast cross-encoder: /home/user/agent-memory/spikes/rerank/models/tinybert

| full recall, render text | cross-encoder | calls | p50 ms | p95 ms | p99 ms | mean reply bytes |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 30000 tokens, k 200 | none | 300 | 55.3 | 67.6 | 75.5 | 71977 |
| 12000 tokens, k 200 | none | 300 | 54.2 | 74.6 | 89.2 | 71977 |
| 1000 tokens, k 20 | none | 300 | 44.8 | 56.9 | 68.4 | 7054 |
| 30000 tokens, k 200 | fast | 300 | 74.0 | 88.7 | 98.0 | 71977 |
| 12000 tokens, k 200 | fast | 300 | 70.5 | 85.5 | 92.5 | 71977 |
| 1000 tokens, k 20 | fast | 300 | 62.3 | 73.5 | 80.6 | 7054 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 169 ms (<= 1,000) | pass |
| recall@50, held-out sentences | 0.9770 (>= 0.95) | pass |
| recall@50, NQ questions | 0.9693 (>= 0.95) | pass |
| H16 mixed (NQ questions) | p95 34.1 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 14.6 ms (<= 25) | pass |
| recall, lexical + graph | p95 32.6 ms (<= 80) | pass |
| recall, full (query embedded) | p95 55.0 ms (<= 100) | pass |

load at the end 1.42 2.25 2.35
