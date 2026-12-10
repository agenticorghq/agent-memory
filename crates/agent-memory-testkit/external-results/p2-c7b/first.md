# P2 C7b: the engine at scale (PROVISIONAL: shared VM, owner decision D2)

1000000 memories (Simple English Wikipedia sentences, real embeddings), load at start 1.40 1.95 2.14

- 1000000 memories with vectors in 76 s
- 100000 entities (the most frequent capitalised names; the last appears 2 times), 1221395 mentions, in 38 s
- cold code index: 1000000 codes read and indexed in 1380 ms (5 of 5 files dropped from the page cache first)

| recall@50 queries | k' | mean | worst 5 % |
| --- | ---: | ---: | ---: |
| held-out sentences (1000) | 1600 | 0.9770 | 0.8316 |
| NQ questions (1000) | 1600 | 0.9693 | 0.8080 |

| H16 (lexical generator, 50 results) | questions | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| mixed (NQ questions) | 300 | 40.9 | 60.6 | 85.6 |
| frequent-only (their frequent terms) | 300 | 26.9 | 37.5 | 44.9 |

| recall (warm, render none) | calls | p50 ms | p95 ms | p99 ms | vector late |
| --- | ---: | ---: | ---: | ---: | ---: |
| lexical + graph | 300 | 133.7 | 237.0 | 286.5 | 0 |
| full (query embedded) | 300 | 227.7 | 359.0 | 442.0 | 7 |

| gate | measured | verdict |
| --- | --- | --- |
| code index after a cold open | 1380 ms (<= 1,000) | FAIL (provisional) |
| recall@50, held-out sentences | 0.9770 (>= 0.95) | pass |
| recall@50, NQ questions | 0.9693 (>= 0.95) | pass |
| H16 mixed (NQ questions) | p95 60.6 ms (<= 70) | pass |
| H16 frequent-only (their frequent terms) | p95 37.5 ms (<= 25) | FAIL (provisional) |
| recall, lexical + graph | p95 237.0 ms (<= 80) | FAIL (provisional) |
| recall, full (query embedded) | p95 359.0 ms (<= 100) | FAIL (provisional) |

load at the end 1.34 2.20 2.25
