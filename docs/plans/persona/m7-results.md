# M7 release hardening

The candidate is `9b62362`. This checkpoint records verification before
opening the independent evaluation. The scale and timing runs are in
progress. The [evaluation contract](m7-hardening.md) and
[reproduction guide](m7-reproduction.md) describe the comparison with
M6 `9dfa012`.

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
  Five measurements are opt-in. The codegen check and nine engineering
  tests passed, including the unsafe allowlist and dependency limits.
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
