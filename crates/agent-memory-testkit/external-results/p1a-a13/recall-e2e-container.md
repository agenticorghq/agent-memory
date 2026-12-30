# recall-e2e: light CLI in a sandbox, fresh process per call, tls:// to agent-memoryd on the same host

Load average (1/5/15 min) at start: 0.66 1.65 2.49; at end: 1.14 1.39 2.03. 500 calls per class and cache state.

| size | sandbox | clients | class | cache | n | p50 | p95 | p99 | max | server p50 | server p95 | CLI+hop p50 | vector_late | gate |
|---|---|---:|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 10000 | container | 1 | <=8 | cold | 500 | 34.0 | 41.2 | 47.5 | 93.9 | 31.0 | 37.0 | 3.5 | 0.0% | pass |
| 10000 | container | 1 | <=8 | warm | 500 | 12.3 | 16.4 | 19.9 | 27.1 | 9.0 | 12.0 | 3.2 | 0.0% | pass |
| 10000 | container | 1 | 16 | cold | 500 | 38.7 | 48.5 | 52.5 | 127.1 | 35.0 | 44.0 | 3.6 | 0.4% | pass |
| 10000 | container | 1 | 16 | warm | 500 | 12.5 | 16.3 | 18.8 | 21.5 | 9.0 | 13.0 | 3.1 | 0.0% | pass |
| 10000 | container | 1 | 32 | cold | 500 | 47.1 | 59.0 | 64.9 | 83.4 | 43.0 | 55.0 | 3.6 | 0.0% | pass |
| 10000 | container | 1 | 32 | warm | 500 | 14.7 | 20.7 | 22.7 | 24.2 | 11.0 | 17.0 | 3.2 | 0.0% | pass |
| 10000 | container | 1 | 64 | cold | 500 | 51.6 | 62.4 | 67.4 | 91.4 | 48.0 | 59.0 | 3.8 | 0.0% | pass |
| 10000 | container | 1 | 64 | warm | 500 | 14.4 | 19.0 | 21.2 | 23.8 | 11.0 | 16.0 | 3.1 | 0.0% | pass |
| 10000 | container | 1 | 128 | cold | 500 | 45.2 | 53.2 | 60.9 | 68.4 | 42.0 | 49.0 | 3.4 | 0.0% | pass |
| 10000 | container | 1 | 128 | warm | 500 | 14.4 | 19.7 | 23.2 | 25.4 | 12.0 | 16.0 | 3.0 | 0.0% | pass |
| 10000 | container | 1 | 512 | cold | 500 | 45.8 | 53.9 | 58.7 | 65.7 | 42.0 | 50.0 | 3.4 | 0.0% | pass |
| 10000 | container | 1 | 512 | warm | 500 | 15.6 | 21.5 | 24.5 | 49.5 | 13.0 | 18.0 | 3.1 | 0.0% | pass |
| 100000 | container | 1 | <=8 | cold | 500 | 42.8 | 50.3 | 54.6 | 57.1 | 39.0 | 47.0 | 3.5 | 0.0% | pass |
| 100000 | container | 1 | <=8 | warm | 500 | 24.0 | 30.5 | 32.8 | 39.3 | 21.0 | 27.0 | 3.2 | 0.0% | pass |
| 100000 | container | 1 | 16 | cold | 500 | 53.0 | 66.9 | 72.7 | 75.8 | 49.0 | 63.0 | 3.7 | 0.0% | pass |
| 100000 | container | 1 | 16 | warm | 500 | 28.5 | 37.0 | 42.3 | 44.4 | 25.0 | 33.0 | 3.5 | 0.0% | pass |
| 100000 | container | 1 | 32 | cold | 500 | 57.0 | 68.5 | 74.9 | 90.3 | 53.0 | 65.0 | 3.5 | 0.0% | pass |
| 100000 | container | 1 | 32 | warm | 500 | 34.6 | 48.1 | 52.5 | 54.2 | 31.0 | 44.0 | 3.4 | 0.0% | pass |
| 100000 | container | 1 | 64 | cold | 500 | 54.5 | 66.4 | 73.3 | 79.4 | 51.0 | 63.0 | 3.4 | 0.2% | pass |
| 100000 | container | 1 | 64 | warm | 500 | 38.0 | 50.2 | 56.8 | 64.5 | 34.0 | 46.0 | 3.6 | 0.0% | pass |
| 100000 | container | 1 | 128 | cold | 500 | 60.6 | 73.2 | 82.3 | 91.1 | 57.0 | 70.0 | 3.6 | 0.0% | pass |
| 100000 | container | 1 | 128 | warm | 500 | 38.3 | 52.2 | 59.2 | 60.9 | 35.0 | 48.0 | 3.6 | 0.0% | pass |
| 100000 | container | 1 | 512 | cold | 500 | 60.0 | 70.2 | 75.0 | 79.4 | 56.0 | 66.0 | 3.6 | 0.0% | pass |
| 100000 | container | 1 | 512 | warm | 500 | 36.5 | 51.0 | 60.2 | 71.7 | 33.0 | 48.0 | 3.5 | 0.0% | pass |

Times in ms, exec to exit of `agent-memory recall --format json` (one call, one process). `server` is `meta.elapsed_ms` (whole milliseconds); `CLI+hop` is the p50 of end to end minus the server's share.

| size | sandbox | TCP connect p50 | p95 | exec floor (`--version`) p50 | p95 |
|---|---|---:|---:|---:|---:|
| 10000 | container x1 | 0.01 | 0.01 | 1.03 | 1.42 |
| 100000 | container x1 | 0.01 | 0.01 | 1.02 | 1.71 |

Gate (p95 <= 99 ms and vector_late <= 5% in every class): PASS
