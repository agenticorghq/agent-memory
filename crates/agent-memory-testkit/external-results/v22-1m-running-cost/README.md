# 1M memories and 1M messages: cheaper recalls, and time to check (2026-12-29)

[Before](before.md) is `main` at 01283ba (`v2.2.0-alpha.5`), [after](after.md) the change described in [what a server costs while it runs](../../../../docs/plans/v2.2-running-cost.md),
which also sums up the numbers. The two tables with a long deadline give each call 10,000 ms, as MCP does. Both use `verifier-v5-multilingual` and `verifier-deep-v1` and the server's default settings. "Processor ms" is the time that all threads together take for one recall.

Shared VM with 4 vCPUs (Xeon @ 2.10 GHz, AVX-512). One run each, one after the other. Other runs of the same builds were up to 10 % faster or slower.

    agent-memory-bench scale --reuse --latency-only --recall-only --queries 100 --messages 1000000 --clients 4,8  [--deadline-ms 10000]

[Many clients](many-clients.md) (2026-12-30) compares `main` at 7f8f527 with the ordered queue, six connections and the one-pass search, with 4 to 8 clients and with 2 and 3 cores.
