# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, stand-in vectors: see README), load at start 3.07 4.74 8.78

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 220 ms from the code snapshot (file used: yes), 1333 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 20.1 | 29.7 | 35.3 |
| frequent-only (their frequent terms) | 100 | 14.2 | 23.2 | 47.6 |

- warm-up: the store's files (3.1 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 18.5 | 25.2 | 35.8 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 13.0 | 19.5 | 31.0 | | |
| &nbsp;&nbsp;graph | | 2.5 | 5.9 | 9.8 | | |
| &nbsp;&nbsp;fuse and pack | | 2.1 | 3.0 | 4.4 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.4 | 2.0 | | |
| full (query embedded) | 100 | 31.3 | 39.3 | 50.0 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 13.0 | 20.5 | 31.4 | | |
| &nbsp;&nbsp;graph | | 3.1 | 5.8 | 8.9 | | |
| &nbsp;&nbsp;vector search | | 11.3 | 12.6 | 13.3 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.6 | | |
| &nbsp;&nbsp;fuse and pack | | 2.7 | 3.5 | 3.9 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.4 | 1.6 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 42.8 | 55.0 | 65.5 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 13.1 | 20.2 | 31.6 | | |
| &nbsp;&nbsp;graph | | 3.1 | 7.3 | 8.7 | | |
| &nbsp;&nbsp;vector search | | 11.5 | 14.2 | 17.0 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 1.7 | | |
| &nbsp;&nbsp;fuse and pack | | 13.8 | 20.2 | 24.0 | | |
| &nbsp;&nbsp;  messages | | 11.9 | 18.1 | 19.7 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 0.9 | | |
| with messages, answer check | 100 | 68.6 | 96.3 | 111.2 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.7 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 0.6 | | |
| &nbsp;&nbsp;lexical | | 13.7 | 23.6 | 31.4 | | |
| &nbsp;&nbsp;graph | | 3.3 | 6.8 | 9.7 | | |
| &nbsp;&nbsp;vector search | | 11.1 | 13.1 | 14.1 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 2.2 | | |
| &nbsp;&nbsp;fuse and pack | | 38.6 | 57.3 | 74.4 | | |
| &nbsp;&nbsp;  messages | | 10.6 | 15.7 | 17.4 | | |
| &nbsp;&nbsp;  answer check | | 26.1 | 47.0 | 58.9 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.7 | 6.0 |
| background work of one memory | 200 | 70.9 | 116.2 | 145.8 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.5 | 1.1 | 8.4 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 8 | 732 | 300 | 275 | 289 | 327 |
| warm page cache | 5 | 267 | 62 | 275 | 289 | 327 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 220 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 29.7 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 23.2 ms (<= 25) | pass |
| recall, lexical + graph | p95 25.2 ms (<= 80) | pass |
| recall, full (query embedded) | p95 39.3 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 55.0 ms (<= 100) | pass |
| recall, with messages, answer check | p95 96.3 ms (<= 100) | pass |

load at the end 2.31 4.17 8.29
