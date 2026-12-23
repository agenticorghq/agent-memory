# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 2.87 4.01 4.14

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 176 ms from the code snapshot (file used: yes), 900 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 19.1 | 29.1 | 38.8 |
| frequent-only (their frequent terms) | 100 | 13.1 | 18.2 | 61.4 |

- warm-up: the store's files (3.1 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 16.9 | 24.5 | 34.8 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 11.6 | 19.0 | 30.3 | | |
| &nbsp;&nbsp;graph | | 2.2 | 5.3 | 6.6 | | |
| &nbsp;&nbsp;fuse and pack | | 1.9 | 2.7 | 3.2 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.3 | 1.4 | | |
| full (query embedded) | 100 | 28.8 | 36.8 | 49.3 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.5 | 0.7 | | |
| &nbsp;&nbsp;lexical | | 12.4 | 19.8 | 33.1 | | |
| &nbsp;&nbsp;graph | | 2.9 | 5.9 | 8.3 | | |
| &nbsp;&nbsp;vector search | | 10.1 | 11.5 | 13.2 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 1.5 | | |
| &nbsp;&nbsp;fuse and pack | | 2.4 | 3.3 | 3.8 | | |
| &nbsp;&nbsp;  answer check | | 0.6 | 1.3 | 1.5 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 40.7 | 53.5 | 60.8 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;lexical | | 12.8 | 19.1 | 29.0 | | |
| &nbsp;&nbsp;graph | | 3.2 | 6.9 | 8.3 | | |
| &nbsp;&nbsp;vector search | | 10.3 | 13.3 | 15.8 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.6 | | |
| &nbsp;&nbsp;fuse and pack | | 13.1 | 19.5 | 20.8 | | |
| &nbsp;&nbsp;  messages | | 10.9 | 16.8 | 17.5 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.6 | 0.8 | | |
| with messages, no answer check, 4 clients at once (0 calls refused) | 95 | 77.4 | 102.9 | 118.6 | 0 | 0 |
| with messages, no answer check, 8 clients at once (6 calls refused) | 89 | 121.4 | 170.7 | 228.8 | 14 | 0 |
| with messages, answer check | 100 | 54.2 | 71.7 | 80.3 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.6 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 12.0 | 18.1 | 31.9 | | |
| &nbsp;&nbsp;graph | | 2.7 | 5.9 | 7.3 | | |
| &nbsp;&nbsp;vector search | | 9.6 | 10.4 | 12.2 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 28.1 | 39.8 | 48.5 | | |
| &nbsp;&nbsp;  messages | | 9.9 | 14.1 | 16.0 | | |
| &nbsp;&nbsp;  answer check | | 16.8 | 28.2 | 36.1 | | |
| with messages, answer check, 4 clients at once (0 calls refused) | 95 | 82.0 | 119.2 | 127.8 | 0 | 75 |
| with messages, answer check, 8 clients at once (6 calls refused) | 89 | 114.7 | 161.7 | 186.8 | 23 | 88 |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.7 | 6.4 |
| background work of one memory | 200 | 57.3 | 89.6 | 148.7 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.4 | 1.1 | 10.3 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 8 | 714 | 280 | 229 | 243 | 285 |
| warm page cache | 3 | 247 | 57 | 229 | 243 | 285 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 176 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 29.1 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 18.2 ms (<= 25) | pass |
| recall, lexical + graph | p95 24.5 ms (<= 80) | pass |
| recall, full (query embedded) | p95 36.8 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 53.5 ms (<= 100) | pass |
| recall, with messages, answer check | p95 71.7 ms (<= 100) | pass |

load at the end 1.73 3.41 3.92
