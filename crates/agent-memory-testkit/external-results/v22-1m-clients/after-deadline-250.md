# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.67 3.37 3.91

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 187 ms from the code snapshot (file used: yes), 1094 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 17.3 | 25.0 | 34.8 |
| frequent-only (their frequent terms) | 100 | 12.9 | 17.5 | 54.3 |

- warm-up: the store's files (3.1 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 16.7 | 24.3 | 34.0 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;lexical | | 11.5 | 19.0 | 29.4 | | |
| &nbsp;&nbsp;graph | | 2.2 | 4.8 | 7.0 | | |
| &nbsp;&nbsp;fuse and pack | | 1.8 | 2.6 | 3.0 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 1.3 | 1.4 | | |
| full (query embedded) | 100 | 28.2 | 35.5 | 45.0 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.8 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 12.0 | 19.1 | 28.7 | | |
| &nbsp;&nbsp;graph | | 2.7 | 5.9 | 6.3 | | |
| &nbsp;&nbsp;vector search | | 9.8 | 11.7 | 12.6 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 2.4 | 3.4 | 6.3 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.3 | 4.8 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 37.8 | 45.9 | 56.9 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.2 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 11.8 | 18.3 | 29.8 | | |
| &nbsp;&nbsp;graph | | 2.5 | 5.7 | 6.2 | | |
| &nbsp;&nbsp;vector search | | 9.4 | 10.3 | 11.3 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 12.5 | 17.6 | 18.8 | | |
| &nbsp;&nbsp;  messages | | 10.4 | 15.6 | 16.8 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 0.5 | | |
| with messages, no answer check, 4 clients at once (0 calls refused) | 95 | 68.4 | 107.7 | 115.5 | 0 | 0 |
| with messages, no answer check, 8 clients at once (0 calls refused) | 95 | 124.9 | 214.8 | 255.0 | 0 | 0 |
| with messages, answer check | 100 | 53.2 | 67.1 | 76.6 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.2 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 11.9 | 17.8 | 28.5 | | |
| &nbsp;&nbsp;graph | | 2.7 | 5.6 | 6.7 | | |
| &nbsp;&nbsp;vector search | | 9.4 | 10.1 | 12.2 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 27.9 | 38.0 | 41.7 | | |
| &nbsp;&nbsp;  messages | | 9.9 | 14.4 | 15.6 | | |
| &nbsp;&nbsp;  answer check | | 17.2 | 25.7 | 29.6 | | |
| with messages, answer check, 4 clients at once (0 calls refused) | 95 | 128.1 | 181.6 | 206.5 | 0 | 8 |
| with messages, answer check, 8 clients at once (0 calls refused) | 95 | 206.4 | 299.6 | 509.5 | 0 | 31 |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.5 | 5.5 |
| background work of one memory | 200 | 49.2 | 75.4 | 151.5 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.3 | 0.8 | 8.4 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 5 | 614 | 270 | 276 | 290 | 327 |
| warm page cache | 3 | 250 | 58 | 276 | 290 | 327 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 187 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 25.0 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 17.5 ms (<= 25) | pass |
| recall, lexical + graph | p95 24.3 ms (<= 80) | pass |
| recall, full (query embedded) | p95 35.5 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 45.9 ms (<= 100) | pass |
| recall, with messages, answer check | p95 67.1 ms (<= 100) | pass |

load at the end 1.46 2.94 3.71
