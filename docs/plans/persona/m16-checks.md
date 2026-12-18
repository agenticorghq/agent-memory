# M16 · Verification, recovery and replay

[Reproduce the candidate](m16-verification.md) · [Retrieval results](m16-quality.md)

## Tests on the frozen code

| Run | Outcome |
| --- | --- |
| Locked release workspace with Granite required | 1,156 passed, 0 failed, 6 ignored |
| Code generation check | Exit 0 |
| Paired comparison example | 2 passed |
| Focused reader tests | 161 passed |
| End-to-end recovery scenarios | 9 passed on both backends |
| Explicit probes | Model reload, CLI budgets, reranker, branch timing, query lengths and verifier cost passed |
| Standard trace suite | 7,238 passed, 61 skipped, 0 failed per backend |
| Extended SQLite suites | S7 passed 82, S10 passed 54 and S11 passed 122 |
| Other S10 runs | 54 passed in memory and 54 on SQLite with no model |

The workspace used `cargo test --release --locked --workspace --no-fail-fast
-- --test-threads=1`. M15 passed 1,111 with the same six exclusions.
We ran the ignored tests separately. The focused suites overlap the
workspace. The three standard trace runs used SQLite, memory and the
SQLite server. The extended suites exercise additional modes and
repeat some default cases.

The first two release links exhausted temporary build space. In a
third attempt the offline model install filled the temporary filesystem,
causing subsequent tests to fail. We compressed build outputs, moved
verified copies of earlier runs and reran the entire suite with the
same source, model and settings. The counts above are from the
complete run. No assertion, deadline or score threshold was relaxed.

## Forced termination

| 50 process kills, nine agents each | Acknowledged writes | Presence checks | Lost | Duplicated |
| --- | ---: | ---: | ---: | ---: |
| M15 | 128,773 | 204,072 | 0 | 0 |
| M16 with disk pressure | 119,691 | 197,834 | 0 | 0 |
| M16 repeat | 120,850 | 198,552 | 0 | 0 |

The test harness launches development builds of the CLI and daemon.
During the first M16 run the host reported zero available disk space.
We repeated the run with more space. The different interruption
schedules make these counts unsuitable for comparing throughput.
Neither process test is a power-loss simulation.

## Retrieval and cache controls

The restored ordinary audit reproduced all 176 outcomes and 8,800
tokens on the 69 jointly successful supported Recall calls. The
settled fit run passed 176/176 per store with vectors on and showed
no ranking changes in the second iteration. Without vectors, the
settled fit run passed 44/44 per store and immediate reads passed
43/44. In-process runs without the server passed 42/42 executed
checks. Two hooks require the server adapters. Reopened SQLite
passed 176/176 with vectors and 44/44 without. Invalid sizes exited 2.

* Calendar resolution matched 72 dates. The other 24 events correctly
  stayed on the session day. The hand-authored cache already dated its
  one event.
* The saved PersonaChat outputs applied ten memories in 13 sessions,
  with no failed jobs. Both files were byte-identical to M15. We rebuilt
  the matching Cargo dependencies after a standalone validator initially
  failed to link.
* LongMemEval-S extraction exited 1. The replay cache lacked all 20
  required responses. There were zero submitted inference jobs. This
  leaves extraction accuracy unmeasured. The [35 retrieval questions](m16-quality.md)
  ran separately.

## Host limits

Network-isolated testing exited 1 because the host denied `unshare -n`.
The end-to-end measurements use loopback. The block fault preflight
exited 3 without privileged device-mapper and loop facilities. The
power-loss check exited 1 without a mounted LazyFS. These three
checks remain open.

## Local cost

CLI startup p50 / p95 was 0.77 / 0.94 ms. Unix socket calls took
1.04 / 2.15 ms and loopback TLS calls 1.47 / 1.68 ms. M15 recorded
0.91 / 1.15, 1.13 / 2.67 and 1.68 / 2.15 ms. The CLI executable
digest was unchanged.

The isolated verification probe used SQLite without the embedding
model and 200 requests per row. Values are p50 / p95 / p99 in
microseconds.

| Request | M15 | M16 |
| --- | ---: | ---: |
| Direct | 32 / 47 / 76 | 32 / 36 / 79 |
| Nominal | 40 / 63 / 144 | 40 / 62 / 70 |
| Missing | 31 / 46 / 105 | 31 / 36 / 62 |
| Pair | 45 / 70 / 110 | 45 / 68 / 81 |

Medians were unchanged in these four probes. They do not measure
the worst-case cost of scanning all eligible passages. The single
cross-encoder speed probe took 311 ms for 20 pairs on the larger
model. M16 adds no remote call or new embedding pass.
