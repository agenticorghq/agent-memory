
With 1000000 captured messages in the store:

| recall (warm) | calls | p50 ms | p95 ms | p99 ms | vector late | check skipped | processor ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| with messages, no answer check | 100 | 46.0 | 63.0 | 70.2 | 0 | 0 | 69 |
| &nbsp;&nbsp;before embedding | | 0.3 | 0.4 | 0.6 | | | |
| &nbsp;&nbsp;  spotting | | 0.2 | 0.5 | 0.8 | | | |
| &nbsp;&nbsp;  rules walk | | 0.3 | 0.4 | 0.6 | | | |
| &nbsp;&nbsp;lexical | | 11.5 | 19.7 | 23.2 | | | |
| &nbsp;&nbsp;graph | | 1.3 | 2.8 | 4.1 | | | |
| &nbsp;&nbsp;vector search | | 13.4 | 17.1 | 25.0 | | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.0 | 2.5 | | | |
| &nbsp;&nbsp;fuse and pack | | 18.3 | 26.3 | 30.6 | | | |
| &nbsp;&nbsp;  messages | | 15.6 | 23.8 | 28.4 | | | |
| &nbsp;&nbsp;  answer check | | 0.5 | 0.8 | 1.0 | | | |
| with messages, no answer check, 4 clients at once (0 calls refused) | 95 | 88.3 | 141.9 | 153.1 | 0 | 0 | 72 |
| with messages, no answer check, 8 clients at once (0 calls refused) | 95 | 170.7 | 269.0 | 284.5 | 0 | 0 | 69 |
| with messages, answer check | 100 | 69.3 | 93.9 | 117.9 | 0 | 0 | 143 |
| &nbsp;&nbsp;before embedding | | 0.3 | 0.4 | 0.6 | | | |
| &nbsp;&nbsp;  spotting | | 0.3 | 0.6 | 0.7 | | | |
| &nbsp;&nbsp;  rules walk | | 0.4 | 0.5 | 0.7 | | | |
| &nbsp;&nbsp;lexical | | 10.7 | 20.5 | 30.7 | | | |
| &nbsp;&nbsp;graph | | 1.5 | 3.0 | 6.6 | | | |
| &nbsp;&nbsp;vector search | | 13.3 | 16.5 | 17.9 | | | |
| &nbsp;&nbsp;wait | | 0.0 | 0.7 | 3.8 | | | |
| &nbsp;&nbsp;fuse and pack | | 42.8 | 62.0 | 82.1 | | | |
| &nbsp;&nbsp;  messages | | 17.2 | 23.6 | 30.1 | | | |
| &nbsp;&nbsp;  answer check | | 22.8 | 38.3 | 50.8 | | | |
| with messages, answer check, 4 clients at once (0 calls refused) | 95 | 139.8 | 216.3 | 235.4 | 0 | 0 | 130 |
| with messages, answer check, 8 clients at once (0 calls refused) | 95 | 284.6 | 475.4 | 664.0 | 0 | 0 | 128 |
