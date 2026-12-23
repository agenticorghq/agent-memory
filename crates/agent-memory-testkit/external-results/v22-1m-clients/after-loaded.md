# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 5.81 4.00 3.94

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 224 ms from the code snapshot (file used: yes), 2066 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 39.0 | 55.4 | 90.5 |
| frequent-only (their frequent terms) | 100 | 19.4 | 46.9 | 138.1 |

- warm-up: the store's files (3.1 GB) read once in 3 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 19.4 | 56.6 | 72.1 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 4.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.8 | | |
| &nbsp;&nbsp;lexical | | 13.6 | 32.0 | 55.6 | | |
| &nbsp;&nbsp;graph | | 2.7 | 12.9 | 24.0 | | |
| &nbsp;&nbsp;fuse and pack | | 2.2 | 6.7 | 7.6 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.6 | 5.8 | | |
| full (query embedded) | 100 | 44.1 | 79.9 | 100.3 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 4.3 | 9.1 | 12.0 | | |
| &nbsp;&nbsp;  spotting | | 0.3 | 6.5 | 9.7 | | |
| &nbsp;&nbsp;  rules walk | | 0.4 | 0.5 | 6.6 | | |
| &nbsp;&nbsp;lexical | | 17.2 | 33.6 | 53.2 | | |
| &nbsp;&nbsp;graph | | 4.0 | 12.3 | 18.1 | | |
| &nbsp;&nbsp;vector search | | 14.3 | 24.9 | 31.8 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 3.1 | 7.3 | 12.5 | | |
| &nbsp;&nbsp;  answer check | | 0.6 | 1.7 | 1.9 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 50.1 | 84.5 | 97.3 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 9.4 | 12.3 | | |
| &nbsp;&nbsp;  spotting | | 0.3 | 7.0 | 13.2 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 6.1 | 7.5 | | |
| &nbsp;&nbsp;lexical | | 14.3 | 29.5 | 44.4 | | |
| &nbsp;&nbsp;graph | | 3.1 | 7.8 | 14.0 | | |
| &nbsp;&nbsp;vector search | | 12.6 | 20.1 | 31.2 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 13.6 | 22.5 | 39.3 | | |
| &nbsp;&nbsp;  messages | | 11.2 | 19.3 | 31.4 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.6 | 1.0 | | |
| with messages, answer check | 100 | 78.3 | 103.8 | 122.9 | 0 | 13 |
| &nbsp;&nbsp;before embedding | | 0.3 | 8.3 | 8.6 | | |
| &nbsp;&nbsp;  spotting | | 0.3 | 4.9 | 7.8 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 6.0 | | |
| &nbsp;&nbsp;lexical | | 15.1 | 30.5 | 37.1 | | |
| &nbsp;&nbsp;graph | | 3.2 | 8.8 | 14.1 | | |
| &nbsp;&nbsp;vector search | | 12.6 | 19.2 | 25.5 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 3.1 | | |
| &nbsp;&nbsp;fuse and pack | | 42.4 | 63.0 | 80.2 | | |
| &nbsp;&nbsp;  messages | | 10.7 | 24.3 | 37.4 | | |
| &nbsp;&nbsp;  answer check | | 30.1 | 47.8 | 61.1 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 1.2 | 8.6 |
| background work of one memory | 200 | 96.1 | 155.0 | 326.9 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.3 | 4.6 | 17.4 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 9 | 1165 | 437 | 276 | 290 | 327 |
| warm page cache | 4 | 348 | 95 | 276 | 290 | 327 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 224 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 55.4 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 46.9 ms (<= 25) | FAIL (provisional) |
| recall, lexical + graph | p95 56.6 ms (<= 80) | pass |
| recall, full (query embedded) | p95 79.9 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 84.5 ms (<= 100) | pass |
| recall, with messages, answer check | p95 103.8 ms (<= 100) | FAIL (provisional) |

load at the end 5.82 4.53 4.14
