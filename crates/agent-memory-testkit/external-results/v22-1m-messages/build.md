# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.44 2.65 3.52

- 1000000 memories with vectors in 105 s
- 100000 entities (the most frequent capitalised names; the last appears 2 times), 1221395 mentions, in 48 s
- cold code index: 1000000 codes read and indexed in 169 ms from the code snapshot (file used: yes), 1153 ms from the table (6 of 6 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |
| held-out sentences (1000) | 1600 | 0.9775 | 0.8368 |
| NQ questions (1000) | 1600 | 0.9687 | 0.8092 |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 20.7 | 29.8 | 45.1 |
| frequent-only (their frequent terms) | 100 | 14.1 | 21.1 | 67.6 |

- warm-up: the store's files (2.9 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 17.5 | 24.1 | 34.9 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;lexical | | 12.0 | 18.3 | 30.2 | | |
| &nbsp;&nbsp;graph | | 2.3 | 5.6 | 7.2 | | |
| &nbsp;&nbsp;fuse and pack | | 1.9 | 2.7 | 2.9 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.3 | 1.4 | | |
| full (query embedded) | 100 | 30.9 | 42.8 | 64.5 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.4 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.8 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 13.6 | 21.5 | 46.2 | | |
| &nbsp;&nbsp;graph | | 3.1 | 6.4 | 8.4 | | |
| &nbsp;&nbsp;vector search | | 10.3 | 13.3 | 13.8 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.6 | | |
| &nbsp;&nbsp;fuse and pack | | 2.7 | 4.1 | 4.8 | | |
| &nbsp;&nbsp;  answer check | | 0.6 | 1.6 | 2.0 | | |

- 1000000 captured messages added in 58 s

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 41.7 | 53.1 | 63.3 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 13.2 | 22.5 | 33.0 | | |
| &nbsp;&nbsp;graph | | 2.8 | 6.1 | 7.8 | | |
| &nbsp;&nbsp;vector search | | 10.2 | 11.8 | 12.6 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 1.6 | | |
| &nbsp;&nbsp;fuse and pack | | 13.1 | 19.0 | 20.4 | | |
| &nbsp;&nbsp;  messages | | 10.9 | 16.8 | 18.0 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 0.6 | | |
| with messages, answer check | 100 | 69.1 | 92.5 | 116.4 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.3 | 0.5 | 0.9 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 0.6 | | |
| &nbsp;&nbsp;lexical | | 14.1 | 24.1 | 35.5 | | |
| &nbsp;&nbsp;graph | | 3.2 | 6.2 | 10.3 | | |
| &nbsp;&nbsp;vector search | | 10.5 | 13.2 | 14.8 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 39.6 | 62.1 | 80.4 | | |
| &nbsp;&nbsp;  messages | | 10.7 | 16.1 | 19.1 | | |
| &nbsp;&nbsp;  answer check | | 26.9 | 50.6 | 72.1 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.6 | 6.7 |
| background work of one memory | 200 | 58.8 | 94.3 | 107.7 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.3 | 0.8 | 10.4 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 5 | 638 | 229 | 275 | 288 | 326 |
| warm page cache | 3 | 264 | 61 | 275 | 288 | 327 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 169 ms (<= 1,000) | pass |
| recall@50, held-out sentences | 0.9775 (>= 0.95) | pass |
| recall@50, NQ questions | 0.9687 (>= 0.95) | pass |
| H16 mixed (NQ questions) | p95 29.8 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 21.1 ms (<= 25) | pass |
| recall, lexical + graph | p95 24.1 ms (<= 80) | pass |
| recall, full (query embedded) | p95 42.8 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 53.1 ms (<= 100) | pass |
| recall, with messages, answer check | p95 92.5 ms (<= 100) | pass |

load at the end 2.16 2.57 3.12
