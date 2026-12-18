# M17 · Verification and recovery

[Reproduce the build](m17-verification.md) · [Quality results](m17-quality.md) ·
[Storage and erasure](m17-memory.md)

## Frozen reader and storage

The locked release workspace passed **1,181 tests with zero failures
and six ignored** on the two-CPU Linux worker. M16 passed 1,156
with six ignored. We required the local Granite model, ran with one
test thread and used `--no-fail-fast`. Workspace formatting and
`agent-memory-codegen check` passed. The compiler reported the
existing unused workspace `rust-version` setting and unused imports.
The measured compiler was Rust 1.100.1.

| Trace suite | Passed | Failed | Skipped |
| --- | ---: | ---: | ---: |
| SQLite | 7,238 | 0 | 61 |
| Memory | 7,238 | 0 | 61 |
| SQLite through server | 7,238 | 0 | 61 |
| Extended SQLite S7 | 82 | 0 | 0 |
| Extended SQLite S10 | 54 | 0 | 0 |
| Extended SQLite S11 | 122 | 0 | 0 |
| Extended memory S10 | 54 | 0 | 0 |
| Extended SQLite S10, model unavailable | 54 | 0 | 0 |

Focused development runs overlap these tests and the workspace.
The storage regression exercised an active read snapshot, temporary
tables, restoration on vacuum failure, marker removal, an empty
WAL and database integrity. The encoder tests covered strided input
fallback, offsets, partial tiles and the real token boundaries.
An isolated comparison of 170 projection shapes matched the previous
implementation bit for bit. The checked-in test compares AVX2 and
AVX-512 directly at the dispatch boundaries on compatible machines.
We did not benchmark other CPU families.

## Ordinary and substituted histories

After scoring the independent histories we rebuilt the ordinary
audit and repeated it. All non-timing and non-RSS fields matched,
including ranks, citations, snippets, tokens and execution status.
It passed 173/176, with 8,797 tokens across 69 shared successful
supported Recall requests. Strict mode exited 1 on the original
confirm, held-out and audit groups and on the new independent group.
The [quality report](m17-quality.json) preserves the misses and
the controls for both stores. Repeating a size argument exited 2
as expected.

## Calendar, replay and host limitations

* Of 96 calendar examples, all 72 text-resolvable dates matched
  the expected date and the remaining 24 stayed on the correct
  session day. The hand-authored cache already dated its one event.
* Saved PersonaChat responses produced ten applied memories in 13
  sessions with zero failed jobs. Both result files matched M16
  byte for byte.
* The LongMemEval-S extraction replay exited 1. All 20 jobs lacked
  cached responses and no model calls were submitted. Extraction
  accuracy remains unmeasured. The separate public retrieval sample
  used fresh stores and the existing [evaluation protocol](m17-quality.md).
* The network namespace probe exited 1 because `unshare -n` was denied.
  Transport measurements used loopback. The block fault preflight
  exited 3 without the required device-mapper, loop and mount
  facilities. The power-loss test exited 1 without a mounted LazyFS.
  These checks remain open.

## Local cost and additional tests

The two `persona_pair` example tests passed. We ran model reload,
CLI budget, reranker speed, Recall branch timing, latency by query
length and verifier cost separately. All passed. These checks cover
five of the six ignored tests and an additional model reload.
The sixth ignored test is the 50-cycle crash run.

The stripped CLI stayed at 1,657,208 bytes and retained its SHA-256
digest. Times are p50 / p95 in ms from the CLI budget test.

| Path | M16 | M17 |
| --- | ---: | ---: |
| Process startup | 0.77 / 0.94 | 0.85 / 0.97 |
| Unix socket | 1.04 / 2.15 | 1.09 / 1.27 |
| Loopback TLS | 1.47 / 1.68 | 1.58 / 3.08 |

The verification probe used SQLite without the embedding model
and 200 requests per row. Values are p50 / p95 / p99 in microseconds.

| Request | M16 | M17 |
| --- | ---: | ---: |
| Direct | 32 / 36 / 79 | 32 / 35 / 62 |
| Nominal | 40 / 62 / 70 | 41 / 45 / 71 |
| Missing | 31 / 36 / 62 | 31 / 35 / 61 |
| Pair | 45 / 68 / 81 | 45 / 51 / 87 |

These synthetic calls estimate typical verification cost. They
do not establish a bound for the full candidate set. The larger
cross-encoder scored 20 pairs in 309.4 ms in one run. See the
[separate measurements](m17-scale.md) for whole-engine costs and
the optional fast reranker.

## Forced termination

The 50-cycle crash test killed and restarted the daemon for nine
agents. It checked acknowledged events after recovery. The harness
uses development builds of the CLI and daemon for this test.

| Run | Acknowledged writes | Presence checks | Lost | Duplicated |
| --- | ---: | ---: | ---: | ---: |
| M16 repeat | 120,850 | 198,552 | 0 | 0 |
| M17 | 117,624 | 194,265 | 0 | 0 |

Different interruption schedules produce different counts. These
runs test process recovery. They cannot establish persistence
across a storage or power failure.
