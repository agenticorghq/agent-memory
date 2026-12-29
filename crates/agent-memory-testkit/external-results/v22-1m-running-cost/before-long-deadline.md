
With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped | processor ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 44.7 | 53.4 | 69.1 | 0 | 0 | 70 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.4 | 0.5 | | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.3 | 0.7 | | | |
| &nbsp;&nbsp;lexical | | 11.8 | 19.2 | 28.1 | | | |
| &nbsp;&nbsp;graph | | 1.2 | 2.2 | 3.3 | | | |
| &nbsp;&nbsp;vector search | | 9.7 | 11.6 | 12.5 | | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.7 | | | |
| &nbsp;&nbsp;fuse and pack | | 20.4 | 26.3 | 31.9 | | | |
| &nbsp;&nbsp;  messages | | 18.3 | 23.9 | 29.8 | | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.6 | 0.9 | | | |
| with messages, no answer check, 4 clients at once (0 calls refused) | 95 | 82.9 | 118.2 | 131.7 | 0 | 0 | 67 |
| with messages, no answer check, 8 clients at once (0 calls refused) | 95 | 151.1 | 248.2 | 304.5 | 0 | 0 | 65 |
| with messages, answer check | 100 | 70.2 | 86.6 | 100.0 | 0 | 0 | 162 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.3 | 0.4 | | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 1.1 | | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.5 | | | |
| &nbsp;&nbsp;lexical | | 11.7 | 18.1 | 28.6 | | | |
| &nbsp;&nbsp;graph | | 1.3 | 2.3 | 4.2 | | | |
| &nbsp;&nbsp;vector search | | 9.8 | 11.4 | 13.1 | | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 0.0 | | | |
| &nbsp;&nbsp;fuse and pack | | 46.9 | 59.6 | 74.3 | | | |
| &nbsp;&nbsp;  messages | | 19.1 | 23.4 | 25.1 | | | |
| &nbsp;&nbsp;  answer check | | 25.1 | 37.7 | 48.9 | | | |
| with messages, answer check, 4 clients at once (0 calls refused) | 95 | 152.9 | 245.1 | 284.9 | 0 | 7 | 143 |
| with messages, answer check, 8 clients at once (0 calls refused) | 95 | 322.4 | 471.4 | 597.5 | 0 | 2 | 149 |
