
With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped | processor ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 47.5 | 69.1 | 75.8 | 0 | 0 | 77 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.4 | 0.4 | | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.6 | | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.6 | | | |
| &nbsp;&nbsp;lexical | | 12.9 | 24.2 | 29.0 | | | |
| &nbsp;&nbsp;graph | | 1.3 | 2.7 | 5.2 | | | |
| &nbsp;&nbsp;vector search | | 10.3 | 12.8 | 15.2 | | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 1.7 | | | |
| &nbsp;&nbsp;fuse and pack | | 22.0 | 28.8 | 39.0 | | | |
| &nbsp;&nbsp;  messages | | 19.7 | 26.3 | 35.9 | | | |
| &nbsp;&nbsp;  answer check | | 0.4 | 0.7 | 0.8 | | | |
| with messages, no answer check, 4 clients at once (0 calls refused) | 95 | 91.4 | 118.3 | 129.9 | 0 | 0 | 73 |
| with messages, no answer check, 8 clients at once (0 calls refused) | 95 | 161.5 | 251.6 | 395.8 | 9 | 0 | 70 |
| with messages, answer check | 100 | 75.6 | 90.2 | 97.3 | 0 | 5 | 159 |
| &nbsp;&nbsp;before embedding | | 0.2 | 0.4 | 4.8 | | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.7 | | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.5 | 0.7 | | | |
| &nbsp;&nbsp;lexical | | 12.9 | 20.1 | 29.6 | | | |
| &nbsp;&nbsp;graph | | 1.4 | 2.6 | 4.7 | | | |
| &nbsp;&nbsp;vector search | | 10.5 | 13.0 | 15.6 | | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 19.5 | | | |
| &nbsp;&nbsp;fuse and pack | | 49.6 | 64.4 | 72.7 | | | |
| &nbsp;&nbsp;  messages | | 19.8 | 28.4 | 30.6 | | | |
| &nbsp;&nbsp;  answer check | | 27.1 | 42.8 | 47.5 | | | |
| with messages, answer check, 4 clients at once (0 calls refused) | 95 | 91.2 | 151.8 | 173.7 | 1 | 89 | 79 |
| with messages, answer check, 8 clients at once (0 calls refused) | 95 | 182.0 | 263.7 | 353.7 | 11 | 95 | 75 |
