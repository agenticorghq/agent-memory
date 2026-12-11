# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.46 2.03 2.21

- 1000000 memories with vectors in 80 s
- 100000 entities (the most frequent capitalised names; the last appears 2 times), 1221395 mentions, in 45 s
- cold code index: 1000000 codes read and indexed in 169 ms from the code snapshot (file used: yes), 960 ms from the table (6 of 6 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |
| held-out sentences (1000) | 1600 | 0.9770 | 0.8316 |
| NQ questions (1000) | 1600 | 0.9693 | 0.8080 |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 300 | 23.4 | 35.4 | 54.9 |
| frequent-only (their frequent terms) | 300 | 11.1 | 15.9 | 33.0 |

- warm-up: the store's files (2.8 GB) read once in 1 s

| recall (warm, render none) | calls | p50 ms | p95 ms | p99 ms | vector late |
| --- | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 300 | 21.8 | 33.5 | 44.7 | 0 |
| &nbsp;&nbsp;before embedding | | 0.4 | 0.5 | 0.6 | |
| &nbsp;&nbsp;  spotting | | 0.1 | 0.3 | 0.4 | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.3 | |
| &nbsp;&nbsp;lexical | | 17.7 | 28.6 | 41.3 | |
| &nbsp;&nbsp;graph | | 2.0 | 4.2 | 4.9 | |
| &nbsp;&nbsp;fuse and pack | | 1.1 | 1.4 | 1.5 | |
| full (query embedded) | 300 | 62.4 | 85.6 | 100.4 | 0 |
| &nbsp;&nbsp;before embedding | | 0.6 | 1.1 | 1.2 | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.7 | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | |
| &nbsp;&nbsp;lexical | | 20.1 | 37.3 | 53.6 | |
| &nbsp;&nbsp;graph | | 2.4 | 4.9 | 6.8 | |
| &nbsp;&nbsp;vector search | | 30.5 | 46.3 | 51.8 | |
| &nbsp;&nbsp;wait | | 4.9 | 17.5 | 22.6 | |
| &nbsp;&nbsp;fuse and pack | | 2.1 | 3.1 | 3.6 | |

- fast cross-encoder: /home/user/agent-memory/spikes/rerank/models/tinybert

| full recall, render text | cross-encoder | calls | p50 ms | p95 ms | p99 ms | mean reply bytes |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1000 tokens, k 20 | none | 300 | 51.5 | 68.1 | 88.7 | 7054 |
| 1000 tokens, k 50 | none | 300 | 51.3 | 66.7 | 77.4 | 10007 |
| 12000 tokens, k 200 | none | 300 | 63.1 | 84.5 | 101.1 | 71977 |
| 30000 tokens, k 200 | none | 300 | 63.6 | 84.2 | 95.2 | 71977 |
| 1000 tokens, k 20 | fast | 300 | 69.6 | 85.3 | 93.7 | 7054 |
| 1000 tokens, k 50 | fast | 300 | 67.1 | 81.9 | 87.7 | 10007 |
| 12000 tokens, k 200 | fast | 300 | 73.9 | 88.8 | 94.5 | 71977 |
| 30000 tokens, k 200 | fast | 300 | 93.2 | 164.6 | 230.1 | 71977 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 169 ms (<= 1,000) | pass |
| recall@50, held-out sentences | 0.9770 (>= 0.95) | pass |
| recall@50, NQ questions | 0.9693 (>= 0.95) | pass |
| H16 mixed (NQ questions) | p95 35.4 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 15.9 ms (<= 25) | pass |
| recall, lexical + graph | p95 33.5 ms (<= 80) | pass |
| recall, full (query embedded) | p95 85.6 ms (<= 100) | pass |

load at the end 1.80 2.24 2.29
