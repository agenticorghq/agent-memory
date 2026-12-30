# P1a A13 measurements (dev VM, 4 vCPU, shared; provisional until the reference runner, D2)

Produced by `agent-memory-bench recall-e2e`, `remember-e2e` and `recall-fusion` (release build,
`agent-memoryd` with the embedding model, the light CLI built with the `cli` profile). Each file
records the load average at its start and end; the single-client runs started at a 1-minute load of
0.7 to 1.2 (below the 1.5 bar), and the bench's own processes account for the load at the end.

- `recall-e2e-netns-2-readers.*`: A1a-9 in a network namespace with a veth pair, 500 calls per
  class, cache-cold and cache-warm, 10k and 100k, one client and four sandboxes at once, with the
  default `readers_per_store = 2`.
- `recall-e2e-container.*`: the same with one client in a runc container (user namespace, no
  capabilities, read-only root holding the CLI and its libraries, joined to the veth namespace).
- `recall-e2e-netns-x4-4-readers-experiment.md`: four sandboxes with `readers_per_store = 4` (not
  committed as a default; see the A13 report).
- `remember-e2e.md`: A1a-4, `remember` CLI exec to acknowledgement over the Unix socket and loopback
  TLS at 10k and 100k, paced at 80 ms (the per-agent write limit is 20 a second).
- Fusion (`recall-fusion`, 300 cold calls per class at 10k and 100k, load 6): fuse+pack p50 0.61 ms,
  p95 0.83, p99 1.11, p99.9 2.19, max 3.35; after the cut-off (5 late calls) 0.58 to 0.74 ms. This sets
  `recall.fusion_reserve_ms` from 15 to 4.
