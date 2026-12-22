# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, stand-in vectors: see README), load at start 1.02 1.91 5.79

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 208 ms from the code snapshot (file used: yes), 871 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 19.3 | 27.2 | 38.2 |
| frequent-only (their frequent terms) | 100 | 13.9 | 17.6 | 59.4 |

- warm-up: the store's files (3.1 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 17.7 | 24.8 | 36.0 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 12.1 | 18.9 | 31.1 | | |
| &nbsp;&nbsp;graph | | 2.3 | 5.8 | 7.2 | | |
| &nbsp;&nbsp;fuse and pack | | 2.0 | 2.7 | 3.1 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 1.4 | 1.6 | | |
| full (query embedded) | 100 | 29.5 | 37.0 | 47.7 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.5 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;lexical | | 12.0 | 18.7 | 30.7 | | |
| &nbsp;&nbsp;graph | | 3.0 | 5.4 | 6.8 | | |
| &nbsp;&nbsp;vector search | | 10.5 | 11.4 | 11.7 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 2.4 | 3.2 | 3.6 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.3 | 1.5 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 39.3 | 47.8 | 58.6 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 12.0 | 18.7 | 30.0 | | |
| &nbsp;&nbsp;graph | | 3.0 | 5.5 | 8.1 | | |
| &nbsp;&nbsp;vector search | | 10.1 | 10.8 | 11.3 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.2 | | |
| &nbsp;&nbsp;fuse and pack | | 12.8 | 17.6 | 19.1 | | |
| &nbsp;&nbsp;  messages | | 10.6 | 15.7 | 17.2 | | |
| &nbsp;&nbsp;  answer check | | 0.3 | 0.5 | 0.5 | | |
| with messages, answer check | 100 | 60.0 | 78.4 | 91.8 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.1 | 0.2 | 0.2 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 12.4 | 19.2 | 30.0 | | |
| &nbsp;&nbsp;graph | | 3.1 | 5.5 | 8.7 | | |
| &nbsp;&nbsp;vector search | | 10.3 | 11.3 | 14.3 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 33.9 | 49.0 | 53.8 | | |
| &nbsp;&nbsp;  messages | | 10.2 | 14.9 | 16.4 | | |
| &nbsp;&nbsp;  answer check | | 21.6 | 34.6 | 44.8 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.6 | 6.1 |
| background work of one memory | 200 | 60.9 | 92.8 | 107.5 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.3 | 1.4 | 10.8 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 6 | 609 | 210 | 275 | 288 | 327 |
| warm page cache | 3 | 260 | 61 | 275 | 289 | 327 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 208 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 27.2 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 17.6 ms (<= 25) | pass |
| recall, lexical + graph | p95 24.8 ms (<= 80) | pass |
| recall, full (query embedded) | p95 37.0 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 47.8 ms (<= 100) | pass |
| recall, with messages, answer check | p95 78.4 ms (<= 100) | pass |

load at the end 1.32 1.83 5.52
