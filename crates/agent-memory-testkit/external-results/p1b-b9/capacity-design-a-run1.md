# Engine capacity (PROVISIONAL: 4 cores, bare fdatasync p50 0.17 ms / p95 0.21 ms on this disk; targets are for the reference runner's NVMe, owner decision D2)

`remember` through `Engine::handle`, rate limits off, commit pool 64, 20 s per cell, data root /home/user/bench-data/cap

| load | design | acks/s | target | p50 ms | p95 ms | p99 ms | busy | failed |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 agent, 16 clients | a | 352 | 2000 | 40.97 | 93.11 | 116.82 | 0 | 0 |
| 100 agents, 1 writer each | a | 367 | 10000 | 324.22 | 457.95 | 523.34 | 0 | 0 |

The disk here is virtual and shared: rates below the target on this VM say what this disk allows (a bare fdatasync of 0.17 ms bounds one writer), not what the reference runner will. Re-run there before any budget is accepted.
