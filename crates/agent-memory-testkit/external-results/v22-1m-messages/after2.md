# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.01 1.37 2.30

- store reused from an earlier build
- cold code index: 1000000 codes read and indexed in 194 ms from the code snapshot (file used: yes), 870 ms from the table (7 of 7 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 100 | 17.6 | 25.8 | 36.0 |
| frequent-only (their frequent terms) | 100 | 13.9 | 16.8 | 52.2 |

- warm-up: the store's files (3.1 GB) read once in 2 s

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 100 | 16.9 | 24.1 | 34.4 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.0 | 0.0 | 0.1 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;lexical | | 11.7 | 18.0 | 29.6 | | |
| &nbsp;&nbsp;graph | | 2.2 | 5.4 | 7.1 | | |
| &nbsp;&nbsp;fuse and pack | | 1.8 | 2.6 | 2.8 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 1.3 | 1.4 | | |
| full (query embedded) | 100 | 27.6 | 35.0 | 47.0 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.2 | 0.3 | 0.6 | | |
| &nbsp;&nbsp;lexical | | 11.9 | 18.7 | 31.2 | | |
| &nbsp;&nbsp;graph | | 2.7 | 6.1 | 6.9 | | |
| &nbsp;&nbsp;vector search | | 9.5 | 10.1 | 10.2 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.9 | | |
| &nbsp;&nbsp;fuse and pack | | 2.3 | 3.3 | 3.8 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 1.3 | 1.4 | | |

With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 39.4 | 48.1 | 58.4 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.3 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.4 | | |
| &nbsp;&nbsp;lexical | | 12.2 | 18.8 | 30.3 | | |
| &nbsp;&nbsp;graph | | 2.8 | 5.9 | 7.0 | | |
| &nbsp;&nbsp;vector search | | 9.8 | 10.7 | 12.2 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 13.0 | 18.1 | 19.4 | | |
| &nbsp;&nbsp;  messages | | 10.9 | 16.0 | 17.6 | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.5 | 0.6 | | |
| with messages, answer check | 100 | 61.7 | 81.0 | 106.1 | 0 | 0 |
| &nbsp;&nbsp;before embedding | | 0.1 | 0.2 | 0.2 | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.7 | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | | |
| &nbsp;&nbsp;lexical | | 12.4 | 19.9 | 31.4 | | |
| &nbsp;&nbsp;graph | | 2.8 | 5.9 | 6.6 | | |
| &nbsp;&nbsp;vector search | | 9.8 | 10.5 | 10.9 | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | |
| &nbsp;&nbsp;fuse and pack | | 34.1 | 49.7 | 73.0 | | |
| &nbsp;&nbsp;  messages | | 10.3 | 15.0 | 16.9 | | |
| &nbsp;&nbsp;  answer check | | 22.0 | 37.4 | 66.0 | | |

| saving | calls | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Remember, to its acknowledgement | 200 | 0.4 | 0.6 | 6.5 |
| background work of one memory | 200 | 57.6 | 92.4 | 105.7 |
| Capture of 4 messages, to its acknowledgement | 100 | 0.3 | 0.8 | 9.6 |

| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| cold page cache | 5 | 598 | 201 | 275 | 289 | 327 |
| warm page cache | 3 | 275 | 63 | 275 | 289 | 327 |

| full recall, render text | cross-encoder | calls | p50 ms | p95 ms | p99 ms | mean reply bytes |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1000 tokens, k 20 | none | 100 | 39.5 | 48.6 | 59.2 | 7788 |
| 12000 tokens, k 200 | none | 100 | 57.4 | 71.1 | 76.4 | 72750 |
| 30000 tokens, k 200 | none | 100 | 48.0 | 56.7 | 66.3 | 72750 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 194 ms (<= 1,000) | pass |
| H16 mixed (NQ questions) | p95 25.8 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 16.8 ms (<= 25) | pass |
| recall, lexical + graph | p95 24.1 ms (<= 80) | pass |
| recall, full (query embedded) | p95 35.0 ms (<= 100) | pass |
| recall, with messages, no answer check | p95 48.1 ms (<= 100) | pass |
| recall, with messages, answer check | p95 81.0 ms (<= 100) | pass |

load at the end 1.46 1.44 2.24
