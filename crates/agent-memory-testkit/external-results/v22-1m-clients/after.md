# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 4.24 4.46 4.29

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 197 ms from the code snapshot (file used: yes), 1075 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 19.8 | 30.4 | 47.0 |
| frequent-only (their frequent terms) | 100 | 13.7 | 24.1 | 72.8 |

- warm-up: the store's files (3.1 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 17.4 | 24.6 | 34.6 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 11.9 | 19.1 | 29.9 | | |
| &nbsp;&nbsp;graph | | 2.2 | 5.1 | 7.0 | | |
| &nbsp;&nbsp;fuse and pack | | 1.9 | 2.8 | 3.8 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 1.4 | 1.6 | | |
| full (query embedded) | 100 | 29.9 | 40.0 | 52.2 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.4 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.8 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.7 | | |
| &nbsp;&nbsp;lexical | | 12.7 | 19.6 | 32.0 | | |
| &nbsp;&nbsp;graph | | 2.9 | 6.2 | 7.7 | | |
| &nbsp;&nbsp;vector search | | 10.3 | 12.6 | 13.4 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.8 | | |
| &nbsp;&nbsp;fuse and pack | | 2.6 | 3.8 | 5.6 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.5 | 2.0 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 40.2 | 53.2 | 56.1 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;lexical | | 12.4 | 19.3 | 28.0 | | |
| &nbsp;&nbsp;graph | | 2.6 | 6.5 | 7.5 | | |
| &nbsp;&nbsp;vector search | | 9.8 | 11.9 | 12.3 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 13.0 | 19.9 | 24.2 | | |
| &nbsp;&nbsp;  messages | | 10.7 | 17.5 | 21.6 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 0.9 | | |
| with messages, no answer check, 4 clients at once (0 calls refused) | 95 | 69.8 | 98.6 | 116.1 | 0 | 0 |
| with messages, no answer check, 8 clients at once (0 calls refused) | 95 | 141.7 | 213.9 | 272.5 | 5 | 0 |
| with messages, answer check | 100 | 56.8 | 73.1 | 81.5 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 12.1 | 19.7 | 30.3 | | |
| &nbsp;&nbsp;graph | | 2.7 | 5.8 | 6.6 | | |
| &nbsp;&nbsp;vector search | | 9.9 | 11.6 | 12.3 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 30.2 | 40.7 | 42.2 | | |
| &nbsp;&nbsp;  messages | | 9.9 | 14.8 | 18.0 | | |
| &nbsp;&nbsp;  answer check | | 18.1 | 27.7 | 31.9 | | |
| with messages, answer check, 4 clients at once (0 calls refused) | 95 | 83.0 | 111.7 | 137.0 | 0 | 75 |
| with messages, answer check, 8 clients at once (0 calls refused) | 95 | 141.0 | 227.3 | 308.8 | 9 | 93 |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.6 | 5.7 |
| background work of one memory | 200 | 52.2 | 85.3 | 142.4 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.4 | 1.1 | 10.1 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 7 | 629 | 223 | 276 | 290 | 327 |
| warm page cache | 4 | 255 | 58 | 276 | 290 | 327 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 197 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 30.4 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 24.1 ms (<= 25) | pass |
| recall, lexical + graph | p95 24.6 ms (<= 80) | pass |
| recall, full (query embedded) | p95 40.0 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 53.2 ms (<= 100) | pass |
| recall, with messages, answer check | p95 73.1 ms (<= 100) | pass |

load at the end 2.87 4.01 4.14
