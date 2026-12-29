
With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped | processor ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 44.7 | 68.4 | 74.2 | 0 | 0 | 69 |
| &nbsp;&nbsp;before embedding | | 0.3 | 0.4 | 0.5 | | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.6 | | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | | | |
| &nbsp;&nbsp;lexical | | 10.9 | 22.0 | 28.7 | | | |
| &nbsp;&nbsp;graph | | 1.3 | 2.8 | 3.6 | | | |
| &nbsp;&nbsp;vector search | | 12.4 | 16.4 | 19.9 | | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 2.8 | | | |
| &nbsp;&nbsp;fuse and pack | | 18.5 | 28.7 | 34.1 | | | |
| &nbsp;&nbsp;  messages | | 16.0 | 25.4 | 30.9 | | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.7 | 0.8 | | | |
| with messages, no answer check, 4 clients at once (0 calls refused) | 95 | 97.6 | 160.0 | 190.2 | 0 | 0 | 82 |
| with messages, no answer check, 8 clients at once (0 calls refused) | 95 | 166.8 | 274.7 | 302.5 | 0 | 0 | 68 |
| with messages, answer check | 100 | 68.3 | 93.0 | 102.3 | 0 | 0 | 143 |
| &nbsp;&nbsp;before embedding | | 0.3 | 0.4 | 0.6 | | | |
| &nbsp;&nbsp;  spotting | | 0.3 | 0.5 | 0.8 | | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 0.6 | | | |
| &nbsp;&nbsp;lexical | | 11.0 | 19.8 | 22.9 | | | |
| &nbsp;&nbsp;graph | | 1.5 | 3.0 | 4.2 | | | |
| &nbsp;&nbsp;vector search | | 13.0 | 16.3 | 18.8 | | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 3.4 | | | |
| &nbsp;&nbsp;fuse and pack | | 41.8 | 61.8 | 68.2 | | | |
| &nbsp;&nbsp;  messages | | 16.9 | 27.3 | 30.5 | | | |
| &nbsp;&nbsp;  answer check | | 23.2 | 36.7 | 41.9 | | | |
| with messages, answer check, 4 clients at once (0 calls refused) | 95 | 152.5 | 223.7 | 287.0 | 0 | 0 | 135 |
| with messages, answer check, 8 clients at once (0 calls refused) | 95 | 231.3 | 381.5 | 502.6 | 1 | 40 | 106 |
