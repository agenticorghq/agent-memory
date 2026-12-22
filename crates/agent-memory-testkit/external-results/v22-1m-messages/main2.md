# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.46 1.44 2.24

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 185 ms from the code snapshot (file used: yes), 1031 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 26.3 | 40.1 | 69.4 |
| frequent-only (their frequent terms) | 100 | 14.2 | 18.4 | 54.3 |

- warm-up: the store's files (3.1 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 27.6 | 41.4 | 71.4 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 22.2 | 36.5 | 66.5 | | |
| &nbsp;&nbsp;graph | | 2.4 | 5.5 | 8.7 | | |
| &nbsp;&nbsp;fuse and pack | | 1.9 | 2.7 | 3.5 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 1.3 | 1.7 | | |
| full (query embedded) | 100 | 43.2 | 58.3 | 86.6 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 22.5 | 36.8 | 65.5 | | |
| &nbsp;&nbsp;graph | | 2.7 | 5.8 | 6.4 | | |
| &nbsp;&nbsp;vector search | | 14.9 | 15.7 | 15.9 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 2.5 | 3.3 | 3.5 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.3 | 1.4 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 848.8 | 1043.4 | 1106.7 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.5 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 23.1 | 36.1 | 66.8 | | |
| &nbsp;&nbsp;graph | | 2.9 | 5.7 | 6.7 | | |
| &nbsp;&nbsp;vector search | | 14.9 | 16.2 | 22.8 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 813.6 | 1001.5 | 1069.7 | | |
| &nbsp;&nbsp;  messages | | 811.4 | 999.3 | 1067.9 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 1.1 | | |
| with messages, answer check | 100 | 860.0 | 1088.3 | 1346.7 | 0 | 100 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.7 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 23.4 | 39.4 | 68.5 | | |
| &nbsp;&nbsp;graph | | 2.9 | 5.8 | 6.9 | | |
| &nbsp;&nbsp;vector search | | 15.4 | 17.6 | 27.1 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 818.8 | 1048.4 | 1304.7 | | |
| &nbsp;&nbsp;  messages | | 816.8 | 1046.2 | 1302.2 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.6 | 0.7 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.6 | 5.8 |
| background work of one memory | 200 | 70.0 | 104.5 | 114.9 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.4 | 0.8 | 9.7 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 5 | 1654 | 718 | 228 | 241 | 284 |
| warm page cache | 4 | 683 | 597 | 228 | 241 | 284 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 185 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 40.1 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 18.4 ms (<= 25) | pass |
| recall, lexical + graph | p95 41.4 ms (<= 80) | pass |
| recall, full (query embedded) | p95 58.3 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 1043.4 ms (<= 100) | FAIL (provisional) |
| recall, with messages, answer check | p95 1088.3 ms (<= 100) | FAIL (provisional) |

load at the end 1.06 1.14 1.82
