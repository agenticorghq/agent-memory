# M7 release hardening

**The frozen candidate missed the quality target.** On four newly
authored profiles, M6 and M7 each passed **144/176 checks (81.82%)**.
The candidate passed all 528 development checks. Its gains on known
questions did not transfer to the new scenarios. For the individual
failures, see the [independent evaluation](m7-audit-results.md) and
[machine-readable scoreboard](m7-scoreboard.json).

| Decision | Evidence from M7 |
|---|---|
| Keep consequential facts under review | 20 of 44 negative Recall calls rendered unrelated facts. Eight answerable checks returned empty packs. No mandatory rule was missing and all 16 privacy and erasure checks passed. |
| Keep automatic extraction supervised | The local 1.5B model produced five accepted claims on ten dialogues. Three had adequate citations. |
| Recheck throughput on the intended machine | At 100k, serial CLI Recall met the 25 ms median and 75 ms p99 goals. At 25 arrivals/s it took 26.78 ms median. Capture p99 there fell to 21.29 ms and missed 15 ms. |
| Test storage before promising power-loss durability | Fifty forced process restarts showed no lost or duplicated acknowledgments. The physical storage tests could not run here. |

The most substantial performance change was in historical reads. In the
100k archive with real embeddings the revision lookup fell from 362.21 to
38.81 ms. Ordinary calls were slightly slower on the same small sample.
The [fixed-arrival test](#fixed-arrivals-at-100000-memories),
[archive](#archive-with-real-embeddings) and
[serial CLI test](#cli-with-one-request-at-a-time) exercise different
workloads.

The frozen candidate is `9b62362` and the baseline is M6 `9dfa012`.
The [evaluation contract](m7-hardening.md) and
[reproduction guide](m7-reproduction.md) describe the comparison.

## What changed in the engine

- **Answer status.** After enforcing access and time constraints, Recall
  checks for the requested property and its referent in the same piece of
  evidence for common “what is … of …” questions. For competing choices,
  it compares the matching qualifiers. An equally well supported, single-valued
  claim can settle a tie even if background text changed the search order.
  This heuristic can still miss a paraphrase or settle a tie on a weak clue.
  See the [regression cases](m7-regression.md).
- **Historical reads.** [SQLite](../../../crates/agent-memory-store-sqlite/src/history.rs)
  bounds both current and closed versions to 512 row IDs at a time. It starts
  at the requested revision, seeks past deletion gaps and continues until the
  page fills or eligible rows run out. The 4,096-record Recall limit and
  incomplete-window warning remain. Sparse filters can still require many
  windows. [Oracle tests](../../../crates/agent-memory-store-sqlite/src/history/tests.rs)
  compare against an unbounded query.
- **Vector search.** The [binary index](../../../crates/agent-memory-core/src/runtime/codes/mod.rs)
  computes admission once per possible byte of status and tier flags. The
  scan still uses the original distance and tie break. Exact scoring and
  the final row filter still run against the caller's snapshot.
- **Capture.** An existing worker can start a [passive SQLite checkpoint](../../../crates/agent-memory-store-sqlite/src/store/checkpoint.rs)
  when 512 pages are outstanding. It borrows spare reader capacity and checks
  at most once per second per store. The writer keeps FULL sync and SQLite's
  1,000-page fallback. Busy readers can still postpone the work. Detach and
  secure erasure serialize with the checkpoint and check the truncation
  result. The separate WAL sync path skips this optimization.
- **Extraction.** The [validator](../../../crates/agent-memory-core/src/ingest/grounding.rs)
  checks speaker attribution, conditional language and word support within
  one cited sentence. Date normalization has a separate check. This reduced
  unsupported writes and also lost valid claims in the [live trial](m7-extraction.md).

These changes require no schema migration, new production dependency or
additional online model call. No evaluation split or profile name enters the
runtime decision.

## Regression and transfer

The [three development sets](m7-regression.md) passed 528/528 on the
frozen build, up from 520/528 on M6. All eight corrections came from the
former release set. Four requests lacked the requested property and four
needed clarification. Evidence ranking at 10 stayed unchanged. Repeated
runs and alternate backends are separate controls. They add no new questions.

| Check | M6 | M7 |
|---|---:|---:|
| LongMemEval-S positives with complete evidence at 10 | 28/30 | 28/30 |
| LongMemEval-S negatives that returned material | 5/5 | 5/5 |
| Calendar, exact date | 72/72 | 72/72 |
| Calendar, left unresolved as intended | 24/24 | 24/24 |
| Mean binary Recall@50 on 1,000 held-out sentences | .9963 | .9963 |
| Default BEIR NQ NDCG@10 / Recall@10 | .5297 / .7432 | .5297 / .7432 |

On the 30 LongMemEval-S positives, Recall / NDCG / MRR / F1 at 10 stayed
.9722 / .8302 / .7883 / .2562. One preference and one multi-session
question lacked complete evidence. The five negative probes each returned
ten turns. An agent should check its sources before asserting a personal
fact. This sample spans only 35 fixed questions.

On 100,000 passages and 3,452 judged Natural Questions queries, default
lexical search took 24 seconds. Unwindowed BM25 took 239 seconds and
scored .5335 / .7505. These are component timings. End-to-end Recall also includes ranking,
filtering and packing.

### Extraction

With the same saved responses from the M6 live run, M7 stored five of
43 proposed memories. Three had adequate citations. M6 stored 17 and
four had adequate citations. A separate live run on the M7 validator
also stored five with three supported, capturing just one of 42 selected
claims. That second run completed six of ten conversations. These were
human roleplay dialogues processed by local Qwen2.5 1.5B Instruct Q4_K_M.
[Review the omissions and grading method](m7-extraction.md) before enabling
automatic promotion. The legacy extraction replay separately lacked
responses for all 20 jobs and submitted no facts.

## Verification boundaries

- The locked release workspace passed **883 tests with zero failures**.
  All five opt-in tests passed when run separately. The codegen check
  and nine engineering tests passed, including the unsafe allowlist and
  dependency limits.
  The workspace includes authorization, scoped recall, erasure, privacy
  and credential fallback tests.
- The legacy traces on SQLite, in memory and through the SQLite server
  each passed 7,238 checks with zero failures and 61 skips. The extended
  SQLite S7, S10 and S11 suites passed 82, 54 and 122 checks. S10 also
  passed all 54 in memory and with no embedding model.
- The opt-in crash loop killed and restarted the process 50 times across
  nine agents. It checked 121,293 acknowledged writes with 197,632 presence
  checks. It observed zero losses or duplicates.
- The runner denied network namespace creation. The replacement CLI tests
  use pinned TLS over loopback. A non-secret kernel keyring probe returned
  EPERM, so credential fallback was exercised here. The successful kernel
  path still needs verification on a suitable host.
- The runner lacked a LazyFS mount, FUSE, loop devices and the kernel
  device-mapper target. The two power-loss checks could not start.
  Killing a process leaves the kernel page cache intact. A power-cut
  guarantee needs the [storage tests](verification.md) on an equipped host.

## Fixed arrivals at 100,000 memories

Each build ran three 1,000-request trials at 25 arrivals per second. Trial
order alternated M6/M7, M7/M6, M6/M7. Each trial used a fresh copy of the
same store, synthetic stored vectors, real query embeddings, no reranker,
a 1,000-token Recall budget and k = 20. The clock runs from scheduled arrival
to CLI completion, including client delay. The values below are pooled
p50 / p95 / p99 in milliseconds.

| Operation | Calls per build | M6 | M7 |
|---|---:|---:|---:|
| Recall | 1,800 | 27.27 / 37.66 / 62.06 | 26.78 / 37.46 / 62.83 |
| Context | 900 | 3.16 / 4.83 / 15.54 | 3.19 / 5.36 / 16.79 |
| Capture | 300 | 3.87 / 6.02 / 89.12 | 4.06 / 7.09 / 21.29 |

All 6,000 requests succeeded. Two M6 and four M7 query vectors were late.
None were unavailable. Both builds had nine Recall requests over 75 ms.
The candidate missed the 25 ms median target. Across the three paired
blocks the mean shift in Recall medians was −0.43 ms, with a descriptive
resampling range of −1.03 to +0.26 ms. The result gives little evidence
for a consistent speedup. Peak daemon RSS rose from 588,944 to 590,924 KiB.
Both exceeded the proposed 512 MiB ceiling under this load.

Capture took longer at the median and p95. Calls over 15 ms fell from
six to three and the maximum fell from 94.12 to 54.94 ms. The CLI tables
use the [end-to-end benchmark convention](../../../apps/agent-memory-bench/src/e2e/mod.rs)
of zero-based index `floor(n × p)` clamped to the last sample. The 298th
of 300 Captures therefore defines p99. Nearest rank uses the 297th and
would give 53.98 and 13.20 ms. We retained the original convention and
count the 15 ms target as missed. An earlier development run on `d857b5e`
measured 12.81 ms p99. The improvement varies across trials.

## Archive with real embeddings

Each size used a fresh SQLite process, the server adapter and one fit
profile. The fixture hashes and Granite weights matched between engines.
All six runs passed 44/44 and recovered every required group for 17/17
primary-evidence questions at 10. The table covers all 31 Recall calls
per run, including one lookup at an explicit knowledge revision. Times
are p50 / p95 / p99 in milliseconds by nearest rank. Here p99 is the
slowest call. Peak RSS includes the benchmark process and mapped weights.

| Background rows | M6 | M7 | Historical lookup, M6 → M7 | M7 NDCG@10 | M7 peak RSS, KiB |
|---|---:|---:|---:|---:|---:|
| 1,000 | 43.80 / 91.03 / 91.76 | 15.84 / 23.07 / 26.56 | 23.40 → 11.01 | .9091 | 401,932 |
| 10,000 | 17.53 / 26.24 / 54.87 | 16.44 / 21.95 / 40.68 | 54.87 → 40.68 | .9014 | 451,428 |
| 100,000 | 21.72 / 48.67 / 362.21 | 23.41 / 52.93 / 56.75 | 362.21 → 38.81 | .9014 | 816,484 |

The 100,000-row archive covers roughly 694 virtual days. **The historical
lookup took about one ninth as long.** The 30 remaining calls slowed from
21.28 / 47.84 / 48.67 ms to 22.83 / 52.93 / 56.75 ms. Both builds used
200.48 tokens per Recall on average across all 31 calls. Peak RSS on M6
was 816,016 KiB, close to M7. The M6 run at 1,000 shared the machine with
other work. Treat its timing comparison as inconclusive.

A single profile with 31 reads gives limited information about rare stalls.
The scheduled CLI comparison above has many more calls, synthetic stored
vectors and a different process boundary. Keep the two measurements separate.

### Archive without embeddings

Disabling embeddings exercises lexical and structured retrieval separately.
The sizes, checks and timing definitions match the preceding table. All six
runs passed 44/44 and recovered every required group on 17/17 primary
questions. NDCG@10 was .8926 throughout.

| Background rows | M6 | M7 | Historical lookup, M6 → M7 | M7 peak RSS, KiB |
|---|---:|---:|---:|---:|
| 1,000 | 2.16 / 4.14 / 10.35 | 2.27 / 6.19 / 10.54 | 10.35 → 10.54 | 32,832 |
| 10,000 | 2.55 / 10.78 / 58.44 | 2.55 / 5.68 / 45.26 | 58.44 → 45.26 | 75,380 |
| 100,000 | 2.66 / 7.31 / 651.76 | 2.91 / 12.27 / 38.95 | 651.76 → 38.95 | 415,048 |

At 100,000 the historical request remained the slowest. Its duration
fell by 94%. The other 30 requests rose from 2.59 / 6.21 / 7.31 ms to
2.70 / 10.29 / 12.27 ms. The two builds averaged 160.45 tokens per Recall.
Using the smaller packs in this configuration also gives up some ranking
quality relative to real embeddings.

## Real corpus and component timings

The 10,000-memory scale test used Simple English Wikipedia sentences,
real Granite embeddings, 1,000 entities and 300 queries per condition.
It passed all seven gates. Rendered Recall with 1,000 tokens and k = 20
measured 16.0 / 22.2 / 26.4 ms on M7 and 16.5 / 22.1 / 35.6 ms on M6.
The optional fast cross-encoder raised M7 to 33.6 / 44.1 / 53.5 ms.
Keep reranking off when the median budget is 25 ms.

Two other checks measure different costs.

- With 10,000 synthetic rows and 300 queries per class, frequent-only
  lexical search exceeded its 3 ms p95 budget on both builds, rising from
  6.01 to 6.95 ms. Mixed and rare-only M7 queries took 0.76 and 0.69 ms
  at p95. This benchmark uses a different workload and budget from the
  real-corpus scale test.
- Fusion and packing alone took 0.98 / 1.34 / 1.62 ms across 1,200 calls
  at 10,000 and 100,000 rows. M6 measured 1.01 / 1.50 / 2.32 ms. No M7
  call reached the fusion cutoff. Two M6 calls did.

The write-capacity test used the durable writer on a shared two-core VM
with rate limits off and 10 seconds per cell. Neither build reported a busy response or a failed write.

| Load | M6 acks/s | M7 acks/s | Reference acks/s | M7 p50 / p95 / p99, ms |
|---|---:|---:|---:|---:|
| One agent, 16 clients | 3,970 | 3,544 | 2,000 | 2.90 / 11.94 / 36.81 |
| 100 agents, one writer each | 2,019 | 2,509 | 10,000 | 32.00 / 84.65 / 117.56 |

Single-agent write capacity fell. The 100-agent rate improved but reached
only a quarter of the reference target. Size the deployment using the
intended disk and concurrency level.

The separate fleet test spread 20 stores of 1,000 memories across eight
open slots, with two clients and 90% lexical Recall. All 3,000 M7 calls
succeeded. Throughput was 408, 431 and 515 requests per second for Zipf
exponents 0.8, 1.0 and 1.2. The corresponding M6 rates were 330, 433
and 437.

## CLI with one request at a time

These are end-to-end CLI to daemon measurements over pinned loopback
TLS. Each cell has 200 calls per build. As in the fixed-arrival trial,
the store uses synthetic vectors and the query uses a real embedding.
A repeat reuses the query after the first pass. Times are p50 / p95 / p99
in milliseconds. The M6 columns come from the earlier matching run.

| Operation | M6 | M7 |
|---|---:|---:|
| 10k new Recall | 21.02 / 27.13 / 39.51 | 20.79 / 27.92 / 34.08 |
| 10k small Capture | 4.38 / 19.25 / 33.40 | 3.61 / 5.23 / 8.97 |
| 100k new Recall | 26.74 / 35.80 / 41.00 | 23.63 / 29.11 / 35.47 |
| 100k repeated Recall | 14.71 / 19.07 / 22.98 | 13.36 / 15.66 / 20.59 |
| 100k Context | 1.95 / 2.61 / 9.18 | 1.63 / 2.11 / 3.02 |
| 100k Context with matching tag | 1.89 / 2.16 / 2.66 | 1.64 / 1.99 / 2.93 |
| 100k small Capture | 4.08 / 7.02 / 30.19 | 3.34 / 5.84 / 8.21 |

M7 had zero call errors, late vectors or unavailable vectors in these
runs. Peak daemon RSS rose from 404,968 to 429,036 KiB at 10k and from
487,268 to 499,340 KiB at 100k. A separate 200-query pass at 100k
averaged 723.40 estimated Recall tokens, up from 721.35. Matching the
tag reduced the Context example from 131 to 47 tokens and the opt-in
Brief from 140 to 48. The host must retain the matching pinned content.

A direct Remember write has different work from a Capture. Over loopback
TLS at 100k, 100 Remember calls measured 3.96 / 5.07 / 7.56 ms, down
from 4.43 / 9.86 / 37.09 ms. Both builds completed all Remember requests
over local sockets and TLS at both sizes.

### Timing limits

The separate engine test issued 500 calls per cache state and query class
at 10,000 rows. New queries up to eight tokens measured 13.8 / 18.4 /
19.7 ms. The 32-token class reached 33.2 / 43.3 / 45.8 ms and the
512-token class reached 37.1 / 47.1 / 49.6 ms. At 32 tokens, the
70-call component profile measured a 30.1 ms median for embedding alone.
This limits the benefit available from changes to retrieval. The 25 ms
median target is workload dependent.

The stripped CLI measured 1,657,208 bytes. The CLI budget test reported
0.97 / 1.15 ms over a Unix socket and 1.44 / 1.66 ms over loopback TLS
at p50 / p95. The test conditionally uses GNU time to measure standalone
CLI peak RSS. That binary was absent on this host. The daemon RSS
measurements above come directly from Linux process statistics.

A supplemental measurement used Linux `wait4` to collect each CLI
child's `ru_maxrss`. Each version executed 50 separate Recall processes
over pinned loopback TLS against the same warmed M7 daemon with 100,000
memories. Peak RSS across these calls was 2,412 KiB for the M6 CLI and
2,396 KiB for M7. This uses a real daemon. The conditional GNU time
check uses a stub.
