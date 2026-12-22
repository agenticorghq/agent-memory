# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.56 2.29 2.98

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 188 ms from the code snapshot (file used: yes), 1001 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 27.1 | 41.0 | 70.2 |
| frequent-only (their frequent terms) | 100 | 13.9 | 16.6 | 44.2 |

- warm-up: the store's files (3.1 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 27.6 | 42.1 | 71.7 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;lexical | | 22.2 | 35.9 | 66.7 | | |
| &nbsp;&nbsp;graph | | 2.3 | 5.6 | 7.2 | | |
| &nbsp;&nbsp;fuse and pack | | 1.9 | 2.7 | 3.0 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 1.3 | 1.4 | | |
| full (query embedded) | 100 | 43.5 | 57.5 | 87.5 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 22.3 | 35.3 | 65.9 | | |
| &nbsp;&nbsp;graph | | 2.8 | 5.7 | 6.3 | | |
| &nbsp;&nbsp;vector search | | 15.1 | 15.7 | 16.2 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 1.1 | | |
| &nbsp;&nbsp;fuse and pack | | 2.5 | 3.3 | 3.5 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.3 | 1.4 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 881.1 | 1140.4 | 1861.7 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.3 | 0.3 | 0.5 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.9 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 1.0 | | |
| &nbsp;&nbsp;lexical | | 23.5 | 40.4 | 120.0 | | |
| &nbsp;&nbsp;graph | | 3.0 | 6.4 | 8.8 | | |
| &nbsp;&nbsp;vector search | | 15.5 | 19.7 | 22.4 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 839.5 | 1098.7 | 1713.7 | | |
| &nbsp;&nbsp;  messages | | 837.2 | 1097.0 | 1710.8 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.6 | 0.6 | | |
| with messages, answer check | 100 | 865.6 | 1086.1 | 1133.3 | 0 | 100 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 23.7 | 37.6 | 68.3 | | |
| &nbsp;&nbsp;graph | | 2.8 | 5.8 | 6.7 | | |
| &nbsp;&nbsp;vector search | | 15.3 | 15.9 | 19.6 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 827.3 | 1002.9 | 1089.9 | | |
| &nbsp;&nbsp;  messages | | 825.1 | 1000.6 | 1088.0 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 0.6 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.6 | 7.2 |
| background work of one memory | 200 | 77.7 | 130.0 | 143.1 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.4 | 1.1 | 10.9 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 7 | 2230 | 829 | 228 | 241 | 284 |
| warm page cache | 3 | 687 | 603 | 228 | 242 | 284 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 188 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 41.0 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 16.6 ms (<= 25) | pass |
| recall, lexical + graph | p95 42.1 ms (<= 80) | pass |
| recall, full (query embedded) | p95 57.5 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 1140.4 ms (<= 100) | FAIL (provisional) |
| recall, with messages, answer check | p95 1086.1 ms (<= 100) | FAIL (provisional) |

load at the end 1.01 1.37 2.30
