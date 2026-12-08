# remember-e2e: CLI exec to acknowledgement (load at start 1.40 2.52 2.91)

| memories | transport | n | p50 | p95 | p99 | max | server p50 | server p95 | failed |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 10000 | unix socket | 500 | 3.90 | 5.23 | 8.20 | 11.90 | 1.0 | 2.0 | 0 |
| 10000 | loopback tls | 500 | 4.42 | 6.07 | 8.56 | 20.93 | 1.0 | 2.0 | 0 |
| 100000 | unix socket | 500 | 3.75 | 4.97 | 6.19 | 14.41 | 1.0 | 2.0 | 0 |
| 100000 | loopback tls | 500 | 4.26 | 5.52 | 7.79 | 16.37 | 1.0 | 2.0 | 0 |

exec floor (`agent-memory --version`) next to the 10000-memory run: p50 1.14 ms, p95 1.54 ms

exec floor (`agent-memory --version`) next to the 100000-memory run: p50 1.15 ms, p95 1.50 ms

load at end 0.72 1.68 2.51. Times in ms. The VM's disk is virtual: fsync-bound numbers are provisional until the reference runner (D2).
