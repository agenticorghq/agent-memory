# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, stand-in vectors: see README), load at start 2.31 4.17 8.29

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 192 ms from the code snapshot (file used: yes), 1262 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 32.5 | 58.5 | 81.4 |
| frequent-only (their frequent terms) | 100 | 14.1 | 18.4 | 54.9 |

- warm-up: the store's files (3.1 GB) read once in 3 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 28.3 | 45.2 | 74.0 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.1 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 22.9 | 38.2 | 68.3 | | |
| &nbsp;&nbsp;graph | | 2.5 | 5.9 | 8.7 | | |
| &nbsp;&nbsp;fuse and pack | | 2.2 | 2.9 | 4.3 | | |
| &nbsp;&nbsp;  answer check | | 0.6 | 1.4 | 2.7 | | |
| full (query embedded) | 100 | 44.3 | 63.6 | 96.2 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.8 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.7 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 22.3 | 39.4 | 73.2 | | |
| &nbsp;&nbsp;graph | | 3.1 | 6.3 | 7.2 | | |
| &nbsp;&nbsp;vector search | | 15.9 | 17.4 | 20.4 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.5 | | |
| &nbsp;&nbsp;fuse and pack | | 2.5 | 3.4 | 3.9 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 1.4 | 1.6 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 921.7 | 1334.8 | 1851.7 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.3 | 0.4 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.9 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 23.8 | 60.1 | 122.1 | | |
| &nbsp;&nbsp;graph | | 3.3 | 6.7 | 9.2 | | |
| &nbsp;&nbsp;vector search | | 16.5 | 20.8 | 29.3 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.9 | | |
| &nbsp;&nbsp;fuse and pack | | 875.3 | 1279.9 | 1742.2 | | |
| &nbsp;&nbsp;  messages | | 872.2 | 1276.7 | 1739.6 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.6 | 0.8 | | |
| with messages, answer check | 100 | 864.5 | 1081.6 | 1178.3 | 0 | 100 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.6 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 24.1 | 37.1 | 68.1 | | |
| &nbsp;&nbsp;graph | | 3.2 | 5.6 | 8.4 | | |
| &nbsp;&nbsp;vector search | | 15.8 | 17.1 | 20.0 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.1 | | |
| &nbsp;&nbsp;fuse and pack | | 831.1 | 1030.7 | 1132.4 | | |
| &nbsp;&nbsp;  messages | | 828.9 | 1028.7 | 1130.4 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 0.6 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.6 | 6.2 |
| background work of one memory | 200 | 75.1 | 114.9 | 136.3 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.3 | 1.7 | 9.5 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 6 | 1728 | 780 | 228 | 241 | 284 |
| warm page cache | 3 | 683 | 596 | 228 | 242 | 284 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 192 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 58.5 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 18.4 ms (<= 25) | pass |
| recall, lexical + graph | p95 45.2 ms (<= 80) | pass |
| recall, full (query embedded) | p95 63.6 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 1334.8 ms (<= 100) | FAIL (provisional) |
| recall, with messages, answer check | p95 1081.6 ms (<= 100) | FAIL (provisional) |

load at the end 1.02 1.93 5.82
