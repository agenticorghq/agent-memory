# Engine capacity (PROVISIONAL: 4 cores, bare fdatasync p50 0.24 ms / p95 0.41 ms on this disk; targets are for the reference runner's NVMe, owner decision D2)

`remember` through `Engine::handle`, rate limits off, commit pool 64, 15 s per cell, data root /home/user/bench-data/cap

| load | design | acks/s | target | p50 ms | p95 ms | p99 ms | busy | failed |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 agent, 16 clients | a | 405 | 2000 | 34.95 | 82.41 | 108.28 | 0 | 0 |
| 1 agent, 16 clients | b-files | 423 | 2000 | 35.54 | 74.33 | 92.54 | 0 | 0 |
| 1 agent, 16 clients | b-syncfs | refused: Unsupported: syncfs mode needs the data root to be the root of its own file system | | | | | | |
| 100 agents, 1 writer each | a | 447 | 10000 | 272.16 | 360.52 | 419.36 | 0 | 0 |
| 100 agents, 1 writer each | b-files | 530 | 10000 | 241.32 | 411.40 | 473.67 | 0 | 0 |
| 100 agents, 1 writer each | b-syncfs | refused: Unsupported: syncfs mode needs the data root to be the root of its own file system | | | | | | |

The disk here is virtual and shared: rates below the target on this VM say what this disk allows (a bare fdatasync of 0.24 ms bounds one writer), not what the reference runner will. Re-run there before any budget is accepted.
