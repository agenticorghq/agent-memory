# M17 · Release assessment

**Hold release.** The warm daemon used 22% less peak memory in the
paired trials. Long Recall improved at the median and p95. The slowest
requests, durable writes across 100 agents and peak memory during
archive maintenance still miss their budgets. M17 added 15 passes on
known histories and none on the four independent histories.

[Architecture](m17-architecture.md) · [Plan and gates](m17-plan.md) ·
[Quality](m17-quality.md) · [Paired inputs and counts](m17-quality.json) ·
[Scheduled service](m17-service.md) · [Memory trace](m17-memory.md) ·
[Scale](m17-scale.md) · [Verification](m17-checks.md) ·
[Scoreboard](m17-scoreboard.json) · [Reproduction](m17-verification.md)

## Speed and memory

The first five rows compare 12,000 scheduled operations split between
builds, including late vectors. The archive rows compare separate
runs of one fixed history. The daemon and archive peaks answer
different questions. The latter includes the benchmark and a full
cleanup cycle. Times in the first three rows are p50 / p95 / p99
in milliseconds.

| Workload | M16 | M17 | Target |
| --- | ---: | ---: | --- |
| Short Recall | 25.72 / 35.44 / 65.65 | 25.32 / 35.71 / 60.91 | p50 <25, p99 <75 |
| Long Recall | 38.69 / 60.90 / 88.38 | 36.03 / 55.69 / 88.43 | p50 <25, p99 <75 |
| Capture on long schedule | 3.79 / 7.64 / 12.59 | 3.77 / 8.43 / 25.32 | p99 <15 |
| Capture p99 on short schedule | 15.94 ms | 31.50 ms | <15 ms |
| Largest daemon, indexed 100k store | 481.1 MiB | 374.4 MiB | ≤512 MiB |
| Full 100k archive with vectors | 795.0 MiB | 731.3 MiB | ≤512 MiB |
| Full 100k archive without vectors | 406.4 MiB | 343.7 MiB | ≤512 MiB |
| Durable writes/s, one agent | 3,971 | 3,089 | 2,000 |
| Durable writes/s, 100 agents | 2,225 | 2,555 | 10,000 |

* [Short-query projections](../../../crates/agent-memory-embed/src/granite/short.rs)
  use AVX-512 for selected token counts on supported x86-64 CPUs.
  The previous AVX2 and general paths remain available. No change
  to model precision, embedding identity or query length. Late
  vectors fell from 21 to 12 in the paired trials. All calls completed.
* The default SQLite mapping limit fell from 64 to 16 MiB per hot
  connection. [Compaction](../../../crates/agent-memory-store-sqlite/src/store/vacuum.rs)
  releases unused pages on large stores. The writer explicitly
  enables secure deletion. In the 100k vector run anonymous memory
  rose by roughly the size of the database near the end. Repacking
  it still requires a full image. The [two alternatives tested](m17-memory.md)
  could leave a named copy or residual bytes after a deletion.
* Capture exceeded 15 ms in 10 of 600 requests on M17 and 7 on M16.
  On both builds the same consecutive writes reproduced an engine
  delay. These data cannot separate time waiting for the writer
  from time spent in the transaction or syncing the disk.

## Memory quality

The reader checks the actor, requested relation, value and time
before accepting a scoped location or comparing events. Linked
requests and disagreements check that both records concern the
same handoff or property. The changes preserve the original
candidate budgets, learned thresholds, permission and packing rules.

| First iteration | M16 | M17 |
| --- | ---: | ---: |
| Previously tested histories | 1,781/1,936 | 1,796/1,936 |
| Supported answers on those histories | 658/792 | 673/792 |
| Unsupported requests returning evidence | 0/484 | 0/484 |
| New independent histories | 158/176 | 158/176 |
| Supported answers on new histories | 58/72 | 58/72 |
| Unsupported requests returning evidence on new histories | 0/44 | 0/44 |
| Independent abstention precision | 71.0% | 71.0% |
| Mean tokens per independent Recall | 89.5 | 89.5 |

The new histories required at least 173 passes. All 18 misses were
abstentions, including 14 answerable questions, three conflicts and
one ambiguous request. Neither reader omitted a required rule or
delivered a forbidden match. In a separate public sample both readers
still returned memories on two of five unsupported queries.

Twelve of the 15 gains were repeated observations of two residence
histories. M17 now passes two more checks than M13 on the same
44 known histories, while providing 55 fewer supported answers
and returning evidence on 56 fewer unsupported requests. The
[matched comparison](m17-quality.md#what-changed-since-m13)
shows why the overall score alone is insufficient.

## Reliability and next work

The [verification runs](m17-checks.md) passed 1,181 workspace
tests, all six separately requested probes, code generation and
7,238 trace checks per mode. Each trace run skipped 61. Fifty
forced restarts preserved 117,624 acknowledged writes with no
duplicates. The network namespace, block fault and power-loss
checks need another host. Twenty missing replay responses leave
extraction quality unmeasured.

1. **Keep erasure safe within a fixed memory limit.** Prototype a
   scratch store that guarantees anonymity before accepting data
   and fails closed under open, unlink and capacity errors. Test
   residual bytes, checkpoints, live snapshots and forced restarts
   before measuring a 100k or larger archive. Keep the existing
   deletion path until that alternative passes.
2. **Trace the slowest requests.** Replay consecutive Captures
   and measure queueing, writer acquisition, commit, sync and reply
   separately. Measure concurrent encoder and vector-search work
   around long Recall deadlines. Keep both durability and the full
   hybrid path enabled.
3. **Recover more supported answers.** Follow each of the 18
   newly disclosed misses from eligible source through packing.
   Record exactly which premise was absent or rejected. Test each
   change against a case missing that premise and against a new
   independent history. Require the same unsupported-return and
   minimum-score gates before release.
