# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, stand-in vectors: see README), load at start 1.30 1.82 5.50

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 194 ms from the code snapshot (file used: yes), 1090 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 27.1 | 40.6 | 68.1 |
| frequent-only (their frequent terms) | 100 | 13.4 | 16.5 | 49.7 |

- warm-up: the store's files (3.1 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 27.5 | 44.2 | 70.5 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 21.4 | 38.4 | 65.5 | | |
| &nbsp;&nbsp;graph | | 2.4 | 5.4 | 7.3 | | |
| &nbsp;&nbsp;fuse and pack | | 2.0 | 2.8 | 3.0 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.3 | 1.7 | | |
| full (query embedded) | 100 | 42.9 | 57.7 | 89.7 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;lexical | | 21.6 | 34.8 | 68.2 | | |
| &nbsp;&nbsp;graph | | 3.0 | 5.2 | 6.5 | | |
| &nbsp;&nbsp;vector search | | 15.4 | 16.0 | 17.2 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 2.4 | 3.2 | 3.5 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.3 | 1.3 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 852.3 | 1049.8 | 1120.8 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 22.9 | 36.6 | 68.3 | | |
| &nbsp;&nbsp;graph | | 3.1 | 5.6 | 8.0 | | |
| &nbsp;&nbsp;vector search | | 15.7 | 16.7 | 17.1 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 813.9 | 1007.0 | 1082.3 | | |
| &nbsp;&nbsp;  messages | | 812.3 | 1004.8 | 1080.3 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 0.7 | | |
| with messages, answer check | 100 | 870.4 | 1070.9 | 1167.7 | 0 | 100 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 23.2 | 40.1 | 69.2 | | |
| &nbsp;&nbsp;graph | | 3.1 | 5.8 | 8.8 | | |
| &nbsp;&nbsp;vector search | | 15.8 | 16.6 | 23.1 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 3.3 | | |
| &nbsp;&nbsp;fuse and pack | | 828.8 | 1017.8 | 1127.9 | | |
| &nbsp;&nbsp;  messages | | 826.8 | 1015.5 | 1125.9 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 0.8 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.7 | 5.8 |
| background work of one memory | 200 | 88.0 | 125.2 | 136.9 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.3 | 1.8 | 12.2 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 3 | 1217 | 732 | 230 | 242 | 284 |
| warm page cache | 3 | 679 | 599 | 229 | 242 | 284 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 194 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 40.6 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 16.5 ms (<= 25) | pass |
| recall, lexical + graph | p95 44.2 ms (<= 80) | pass |
| recall, full (query embedded) | p95 57.7 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 1049.8 ms (<= 100) | FAIL (provisional) |
| recall, with messages, answer check | p95 1070.9 ms (<= 100) | FAIL (provisional) |

load at the end 1.22 1.63 4.17
