# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 2.09 2.79 3.59

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 189 ms from the code snapshot (file used: yes), 1895 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 35.0 | 53.9 | 74.4 |
| frequent-only (their frequent terms) | 100 | 21.4 | 50.2 | 179.1 |

- warm-up: the store's files (3.1 GB) read once in 3 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 21.8 | 48.0 | 80.8 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.1 | 0.1 | 4.1 | | |
| &nbsp;&nbsp;  spotting | | 0.3 | 0.6 | 4.4 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 4.6 | | |
| &nbsp;&nbsp;lexical | | 15.1 | 33.2 | 73.4 | | |
| &nbsp;&nbsp;graph | | 3.1 | 8.4 | 14.2 | | |
| &nbsp;&nbsp;fuse and pack | | 2.3 | 7.7 | 8.0 | | |
| &nbsp;&nbsp;  answer check | | 1.0 | 5.3 | 5.9 | | |
| full (query embedded) | 100 | 63.5 | 83.8 | 104.2 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.3 | 5.2 | 5.9 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 4.3 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 4.4 | | |
| &nbsp;&nbsp;lexical | | 24.6 | 39.6 | 64.1 | | |
| &nbsp;&nbsp;graph | | 6.6 | 14.4 | 17.0 | | |
| &nbsp;&nbsp;vector search | | 23.2 | 30.2 | 32.8 | | |
| &nbsp;&nbsp;wait | | 0.0 | 7.1 | 16.8 | | |
| &nbsp;&nbsp;fuse and pack | | 6.3 | 7.4 | 9.4 | | |
| &nbsp;&nbsp;  answer check | | 1.0 | 5.4 | 5.9 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 80.0 | 111.8 | 133.7 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.3 | 5.3 | 5.7 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 5.1 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 4.3 | | |
| &nbsp;&nbsp;lexical | | 22.4 | 39.0 | 63.5 | | |
| &nbsp;&nbsp;graph | | 5.9 | 14.3 | 14.6 | | |
| &nbsp;&nbsp;vector search | | 22.4 | 30.4 | 33.2 | | |
| &nbsp;&nbsp;wait | | 0.0 | 10.8 | 14.2 | | |
| &nbsp;&nbsp;fuse and pack | | 24.6 | 35.4 | 48.7 | | |
| &nbsp;&nbsp;  messages | | 18.9 | 32.3 | 40.9 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 4.5 | 4.7 | | |
| with messages, answer check | 100 | 88.8 | 130.2 | 138.9 | 0 | 68 |
| &nbsp;&nbsp;before embedding | | 0.3 | 5.6 | 7.0 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.6 | 9.2 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 4.5 | | |
| &nbsp;&nbsp;lexical | | 23.6 | 47.1 | 57.0 | | |
| &nbsp;&nbsp;graph | | 6.2 | 13.8 | 15.8 | | |
| &nbsp;&nbsp;vector search | | 21.8 | 31.4 | 36.5 | | |
| &nbsp;&nbsp;wait | | 0.0 | 9.9 | 22.8 | | |
| &nbsp;&nbsp;fuse and pack | | 31.4 | 81.7 | 98.9 | | |
| &nbsp;&nbsp;  messages | | 17.6 | 37.4 | 48.0 | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 66.9 | 87.3 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.5 | 0.6 | 9.2 |
| background work of one memory | 200 | 120.5 | 183.7 | 292.7 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.4 | 4.5 | 16.4 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 13 | 935 | 446 | 229 | 242 | 285 |
| warm page cache | 3 | 458 | 62 | 229 | 243 | 285 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 189 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 53.9 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 50.2 ms (<= 25) | FAIL (provisional) |
| recall, lexical + graph | p95 48.0 ms (<= 80) | pass |
| recall, full (query embedded) | p95 83.8 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 111.8 ms (<= 100) | FAIL (provisional) |
| recall, with messages, answer check | p95 130.2 ms (<= 100) | FAIL (provisional) |

load at the end 5.88 3.98 3.94
