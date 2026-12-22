# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 2.07 2.54 3.11

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 190 ms from the code snapshot (file used: yes), 1327 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 19.3 | 28.5 | 37.7 |
| frequent-only (their frequent terms) | 100 | 13.9 | 17.8 | 56.5 |

- warm-up: the store's files (3.1 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 17.6 | 24.6 | 35.3 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 12.0 | 19.0 | 30.5 | | |
| &nbsp;&nbsp;graph | | 2.3 | 5.6 | 7.3 | | |
| &nbsp;&nbsp;fuse and pack | | 2.0 | 2.7 | 2.9 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 1.3 | 1.6 | | |
| full (query embedded) | 100 | 29.1 | 39.8 | 46.4 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 12.6 | 20.0 | 30.3 | | |
| &nbsp;&nbsp;graph | | 2.8 | 6.2 | 10.3 | | |
| &nbsp;&nbsp;vector search | | 10.0 | 11.4 | 13.7 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 2.5 | 3.3 | 3.7 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.4 | 1.5 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 41.1 | 54.0 | 63.2 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.5 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.7 | | |
| &nbsp;&nbsp;lexical | | 12.5 | 18.9 | 31.4 | | |
| &nbsp;&nbsp;graph | | 3.1 | 6.2 | 6.8 | | |
| &nbsp;&nbsp;vector search | | 10.1 | 12.3 | 17.5 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 13.5 | 19.7 | 24.3 | | |
| &nbsp;&nbsp;  messages | | 11.1 | 17.3 | 21.9 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 1.0 | | |
| with messages, answer check | 100 | 64.7 | 84.5 | 124.4 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 13.6 | 21.0 | 31.7 | | |
| &nbsp;&nbsp;graph | | 2.9 | 6.6 | 8.1 | | |
| &nbsp;&nbsp;vector search | | 10.8 | 13.1 | 14.6 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 36.1 | 53.2 | 88.3 | | |
| &nbsp;&nbsp;  messages | | 10.5 | 15.5 | 16.9 | | |
| &nbsp;&nbsp;  answer check | | 22.9 | 40.4 | 80.8 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.7 | 6.0 |
| background work of one memory | 200 | 62.7 | 103.7 | 132.5 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.3 | 1.0 | 9.2 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 6 | 679 | 253 | 275 | 289 | 327 |
| warm page cache | 3 | 280 | 61 | 275 | 289 | 327 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 190 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 28.5 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 17.8 ms (<= 25) | pass |
| recall, lexical + graph | p95 24.6 ms (<= 80) | pass |
| recall, full (query embedded) | p95 39.8 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 54.0 ms (<= 100) | pass |
| recall, with messages, answer check | p95 84.5 ms (<= 100) | pass |

load at the end 1.61 2.31 2.99
