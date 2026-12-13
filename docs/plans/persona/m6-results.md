# M6 · Integrating a long-lived agent

The [quickstart](../../persona-quickstart.md) is the runnable entry point. The
candidate at `bc14831` provides a blocking [Rust SDK](../../../crates/agent-memory-cli/src/sdk.rs)
in the existing light client crate. The SDK and CLI share identity resolution,
authentication, transport and generated messages. The SDK has no implicit offline
queue. A host must journal its own uncertain writes.

## Changes and limits

- **Authentication and compatibility.** Protocol 1.2 advertises four independent
  [capabilities](../../agent-memory-interfaces.md#persona-capabilities-in-protocol-12).
  The typed client waits for the final authenticated HelloOk before sending an
  operation that depends on one. It also checks identity before sending a write
  with an expected server ID. The SDK requires an agent role and expected server.
  Basic reads can still use the CLI's single flight. A stale cached device token
  cannot cross a device change. Renew a device proof once and retain the write key.
- **Deadlines.** One monotonic budget covers transport attempts and credential
  renewal. Synchronous hostname lookup and Unix socket connection can overrun
  that budget in the OS. The daemon starts its own operation clock on receipt.
  Timing out after dispatch leaves the outcome uncertain.
- **Offline writes.** Eligible CLI writes retain the original server, agent,
  credential digest, timestamp, operation key and request bytes. A repeated
  receipt cannot replace its payload or reset its age. Version 2 uses `.amp2`
  so older clients leave these records alone. A changed scope, unknown binding,
  future timestamp or age of 24 hours or more blocks replay. Inspect v1 records
  manually. The [recovery guide](../../agent-memory-server-and-cli.md#7-offline-behaviour)
  covers the window and refusal policy. The queue holds private request content
  on the local filesystem. Capture and raw JSON stay outside it.
- **Deletion and store changes.** M5's review identified an interval between
  commit and cache invalidation when a second caller could receive the original
  receipt. A successful Forget retry now invalidates cached vectors too. The
  query key includes the store ID and the engine takes a cache ticket before
  opening the store. Archive, purge, detach and attach release resident agent
  state. Lookup expiry stays at five minutes. The existing maintenance scheduler
  also sweeps idle entries on a 30-second cadence when running. This releases
  allocations and gives no guarantee of physical memory zeroing.

## Compatibility and onboarding checks

A disposable Linux installation ran the three published builds, then the
walkthrough in **10.36 seconds**, excluding compilation. The CLI profile binary
was 1,657,208 bytes. The local daemon had automatic downloads disabled. The script
verified receipt reuse, a matching pinned tag, explicit correction, reminder
delivery, session isolation, a denied cross-agent call and restart recovery.
Two Rust runs used the same store. Both returned the same capture and correction
refs. The second returned the updated fact and no duplicate due occurrence.

Each real binary pair below used a newly initialized SQLite root. The test enrolled
a device, logged in, wrote and read an assertion, requested a brief with AMP-JSON,
matched its tag, restarted the daemon and replayed the same keyed assertion. V1.1
here refers to the previous M5 binary. It understands brief JSON but does not
advertise the new flags. The typed 1.2 client therefore refuses the same extension
on 1.1 even though that particular server can parse it.

| CLI | Daemon | Result |
|---|---|---|
| M5 | M5 | Baseline lifecycle passed |
| M5 | M6 | Existing commands and response handling passed |
| M6 | M5 | Legacy lifecycle passed, typed brief refused with `unsupported` |
| M6 | M6 | Lifecycle and typed brief passed |

Additional tests used a simulated older AMP peer to check the absence of request
bytes on refusal. All nine compatibility tests and four live SDK tests passed.
All 12 offline tests passed after a fixture correction. Its five-character control
payload violated the existing eight-byte minimum. The test now uses valid text
for every record and still requires exactly one replay with the four ineligible
files intact. The SDK checks include Unix and pinned TLS, bound and unbound users,
an expired token, separate worker sessions, restart and deadline propagation.

Two code-generation passes produced identical output and `agent-memory-codegen
check` passed. The kernel refused a non-secret keyring probe with EPERM inside and
outside the sandbox. The private runtime-file fallback, expiry, logout and no-cache
paths passed. Successful kernel storage still needs a runner that permits it.

## Persona regression checks

Seed 42, Granite 384, server, no cross-encoder. Each row counts four profiles
once. Both backends repeated the fit set with identical rankings. The four M6
rows match M5 on all the measures below.

| Condition | Passed | Complete primary at 10 | NDCG / MRR at 10 | False factual injections |
|---|---:|---:|---:|---:|
| Fit, memory | 176/176 | 68/68 | .9603 / .9412 | 0/44 |
| Fit, SQLite | 176/176 | 68/68 | .9603 / .9412 | 0/44 |
| Confirmation, SQLite | 176/176 | 68/68 | .9494 / .9265 | 0/44 |
| Fit, SQLite after reopen | 176/176 | 68/68 | .9603 / .9412 | 0/44 |

Every row passed all 16 episode evidence checks and four separate negative
reminder checks. Without vectors, immediate and settled server cases passed
44/44 on each backend. SQLite passed 44/44 under strict scoring and on reopen.
The direct engines passed 42/42 with the two server hook cases unsupported. The
invalid-size control exited 2. The real 1k SQLite run scored 44/44 with .9091
NDCG and 17/17 complete primary results.

### Comparing the same questions

The original four-profile fit had 160 executed checks. Three extensions per
profile were initially unsupported, and one negative reminder check was added.
All 160 original executed keys still match by persona, case ID, expected evidence
and kind. They moved from 100/160 to 160/160. Confirmation went from 96/160
to 160/160 on its own matched set. The stored M1 fixture hashes and results agree
with the [frozen manifest](m1-baseline.json).

| Matched fit Recall calls | Calls | M1 mean tokens | M6 mean tokens |
|---|---:|---:|---:|
| All, including ambiguity and conflict | 120 | 285.25 | 196.38 |
| Answerable | 68 | 250.44 | 261.18 |
| Absent | 44 | 323.43 | 64.46 |

These are estimated tokens reported by the benchmark. The overall reduction
came mainly from suppressing unsupported evidence. The mean positive pack grew,
and p95 across the matched calls rose from 417 to 433. Including the four new
revision reads gives 124 fit Recall calls with a mean of 197.64 tokens.

## Release and corpus controls

The locked release workspace at `bc14831` passed **865 tests**, with zero failures
and five opt-in tests. M5 passed 844 with the same five opt-ins. The regular run
included store conformance, authorization and privacy, the short crash loop,
engineering limits and protocol checks. The CLI profile and codegen check passed.

Each legacy S1–S11 run (SQLite, memory and server) passed 7,238 steps with zero
failures and 61 skips. The extended SQLite S7, S10 and S11 controls passed 82, 54
and 122 steps respectively. S10 also passed 54/54 with the model disabled. Calendar
replay still resolved 72/72 exact dates and left all 24 ambiguous or out-of-scope
dates unresolved.

The fixed LongMemEval-S sample had the same two incomplete positives as M5.
The multi-session question missed three evidence turns and the preference question
missed one. Complete evidence was 28/30, with recall / NDCG / MRR / F1 at 10 of
.9722 / .8302 / .7883 / .2562 and mean pack size 967.2 estimated tokens. **All
five unanswerable probes returned material.** The offline provider had no recorded
response for any of the 20 extraction jobs. Zero submissions leave live extraction
fidelity unmeasured.

At a 1,600-row shortlist, the 10k real-vector control recovered .9963 of the
sentence and .9953 of the question neighbors at 50. The 100k-passage BEIR NQ
control scored .5297 NDCG and .7432 recall at 10 over 3,452 queries. In the
separate 10k-memory lexical test, frequent-only p95 was 6.01 ms against a 3 ms
budget. Mixed and rare-only queries passed at .63 and .56 ms respectively.

## Single-client measurements

Each cell gives p50 / p95 / p99 in milliseconds over 200 invocations of the
stripped CLI against a running daemon on pinned loopback TLS. The model embeds
real queries against synthetic stored vectors, with k = 20, a 1,000-token cap
and no cross-encoder. This run had zero CLI failures, missing vectors or late
branches. The process starts anew for each call. The daemon stays warm.

| Operation | M5, 100k | M6, 10k | M6, 100k |
|---|---:|---:|---:|
| Novel Recall | 26.45 / 37.55 / 46.91 | 21.02 / 27.13 / 39.51 | 26.74 / 35.80 / 41.00 |
| Repeated Recall | 13.77 / 17.13 / 29.78 | 7.35 / 9.66 / 14.38 | 14.71 / 19.07 / 22.98 |
| Context | 1.68 / 2.07 / 4.67 | 1.87 / 2.58 / 6.20 | 1.95 / 2.61 / 9.18 |
| Context, tag hit | 1.72 / 1.99 / 3.34 | 1.71 / 2.15 / 3.48 | 1.89 / 2.16 / 2.66 |
| Brief | 1.94 / 2.17 / 3.45 | 1.86 / 2.08 / 4.17 | 1.93 / 2.35 / 4.76 |
| Brief, tag hit | 1.77 / 2.04 / 2.50 | 1.81 / 2.16 / 3.56 | 1.85 / 2.26 / 3.44 |
| Two-message Capture | 3.38 / 4.83 / 11.08 | 4.38 / 19.25 / 33.40 | 4.08 / 7.02 / 30.19 |
| Mean Recall tokens | 720.15 | 722.44 | 721.35 |
| Peak daemon KiB | 490,804 | 404,968 | 487,268 |

At 100k the 26.74 ms novel median missed 25 ms. The 41.00 ms p99 cleared 75 ms.
Capture missed the proposed 15 ms p99 at both sizes. A matching tag reduced
transmission from 131 to 47 estimated tokens for Context and from 140 to 48 for
Brief. The host must retain the matching pinned content. With real stored vectors
on 10k rows, the separate in-process medium-query control measured 15.9 / 21.8 /
37.6 ms, compared with 15.5 / 21.6 / 30.9 on M5. At the 1k-token / 20-item
rendering limit, adding the fast reranker moved 16.5 / 22.1 / 35.6 to 31.0 /
41.6 / 47.3 ms. It remains optional.

The separate fusion and packing test measured 1.01 / 1.50 / 2.32 ms with two
late calls across sizes and length classes (M5 had .98 / 1.31 / 1.53 and one).
Remember at 100k measured 3.56 / 6.19 / 26.31 ms over Unix and 4.43 / 9.86 /
37.09 over TLS, with zero failures in 100 calls per transport.

The ten-second capacity tests recorded 3,970 acknowledgments/s for one agent with
16 clients and 2,019/s for 100 agents with one writer each. M5 recorded 4,960 and
2,707/s. Neither M6 cell reported busy responses or failures. The 100-agent p99
was 138.08 ms. The 10,000/s reference goal remains open. This two-core VM uses a
shared virtual disk, with bare fdatasync p50 / p95 of .20 / .29 ms in this run.

## Crash recovery and light CLI controls

The longer process crash test completed **50 SIGKILL and restart cycles** across
nine agents. It checked 146,354 acknowledged writes and ran 212,321 presence
checks. No acknowledged write was lost or duplicated. The release test driver
builds the daemon and CLI in the repository's development profile for this
exercise. The M1 run also lost or duplicated zero writes out of 127,329. The
number of writes depends on scheduling.

Physical power loss remains unverified. LazyFS was unmounted and the block
preflight lacked device-mapper, loop devices and the required mount facilities.
The official network namespace test also stopped at `unshare -n` with EPERM.
The loopback data above cover the real client and daemon without that isolation.

The opt-in CLI test used to wait for an owner approval because its isolated
binary could not see the fixture's owner key. The test-only change at `67a7905`
gives that binary the fixture configuration in a private temporary home. It
also makes missing approval fail immediately. The binary hash stayed unchanged.
The nine engineering checks and codegen check passed after this change.

Each stub test uses 30 warm-ups and 500 measurements. The limits are 3 ms p50,
6 ms p95 and a stripped size of 3,000,000 bytes. Size was 1,657,208 bytes.
The first run overlapped the archive and crash jobs. Even process startup alone
exceeded 6 ms p95 under that load. The isolated run passed both transports.

| Load | Version p50 / p95, ms | Unix p50 / p95, ms | Loopback TLS p50 / p95, ms |
|---|---:|---:|---:|
| Shared, under load | 1.90 / 9.75 | 4.06 / 37.56 | 6.37 / 41.46 |
| Isolated | .79 / 1.29 | 1.03 / 1.14 | 1.55 / 1.82 |

The optional 10,000 KiB assertion requires GNU `/usr/bin/time`, absent here.
A separate Linux sample polled each CLI process's VmHWM during 30 successful
TLS Recall calls against the live 10k daemon. The observed range was 2,316–2,380
KiB, median 2,356 KiB. Polling can miss allocations just before exit.

The ignored reranker speed test also ran with each model. Averaged over ten
warm batches of 20 identical pairs with two threads, the two-layer 128-wide
encoder took 17.6 ms per batch and the six-layer 384-wide model took 283.5 ms.
This microbenchmark measures inference cost only.

## Archive scaling and the historical query

One SQLite server profile, seed 42, no embeddings. The 100k background spans
about 694 days. Every fifth entry is domain-adjacent. Each M6 run passed 44/44,
included all 17 primary evidence groups at 10 and injected no evidence on any
of 11 negative factual probes. The corresponding M5 runs also scored 44/44
with .8926 NDCG. M1 had 40 executed checks and three unsupported per size.
Its 100k multi-hop case dropped the partner's duty. M6 returned both links.

| Rows | M1 → M6 complete at 10 | M1 → M6 NDCG | M6 Recall p50 / p95 / p99, ms | M6 peak KiB |
|---:|---:|---:|---:|---:|
| 1k | 16/16 → 17/17 | .8754 → .8926 | 2.16 / 4.14 / 10.35 | 32,528 |
| 10k | 16/16 → 17/17 | .8738 → .8926 | 2.55 / 10.78 / 58.44 | 75,680 |
| 100k | 15/16 → 17/17 | .8617 → .8926 | 2.66 / 7.31 / 651.76 | 415,548 |

The 31 Recall calls include a new knowledge-revision lookup. At this sample
size the nearest-rank p99 is the slowest call, which was that lookup at every
size. At 100k the other 30 calls finished within 7.31 ms. M5 also took 628.64 ms
on the historical call. M1 could only execute the other 30. Its 100k p99 was
7.55 ms. An explicit revision uses the [bounded historical
search](m2-results.md#boundaries-for-callers). The [SQLite profile](history-profile.md) compares query plans and identifies
a follow-up experiment for interactive history.

The process peak includes the benchmark's archive data and mappings. The 100k
process shared the VM with other checks during part of the build and paused
during dedicated timing tests. The persona harness uses a ten-second deadline
and prioritizes evidence collection. These are diagnostic timings.

## Real embeddings and multiple agents

With the same foreground story and real embeddings, SQLite passed 44/44 at
both 1k and 10k, with 17/17 primary groups and 0/11 factual injections. NDCG
was .9091 and .9014 respectively. These match M5. At 10k the benchmark peaked
at 444,088 KiB and the 31 Recall calls measured 17.53 / 26.24 / 54.87 ms.
The 1k process peaked at 401,336 KiB and measured 43.80 / 91.03 / 91.76 ms
while sharing the host with other work. Use the dedicated timing runs for
latency comparisons.

The supplemental **100k real-embedding** run completed in 2,029.87 seconds
with a peak of 816,016 KiB for the full benchmark process, including model,
archive and harness. The single fit profile passed 44/44, with 17/17 primary
groups, .9014 NDCG, .8627 MRR and no injections on the 11 factual negatives.
The 31 Recall calls averaged 200.48 estimated tokens. Their p50 / p95 / p99
was 21.72 / 48.67 / 362.21 ms. The longest call requested a knowledge revision.
Excluding that one call gives 21.28 / 47.84 / 48.67 ms. The 10k and 100k
real-vector runs had equal primary coverage and NDCG. M1 and M5 stopped at
10k real embeddings, so there is no corresponding earlier 100k measurement.
The [historical SQL study](history-profile.md) used two read-only copies
taken during background loading, before the foreground checks.

The separate fleet test used 20 agents with 1,000 memories each, eight open
slots, two clients and 1,000 requests per row. The load was 90% lexical Recall
and 10% Remember. All 3,000 requests succeeded.

| Zipf exponent | M5 p50 / p95, ms | M6 p50 / p95, ms | M5 → M6 requests/s | M6 hit rate | M6 RSS MiB |
|---|---:|---:|---:|---:|---:|
| .8 | 3.56 / 16.25 | 4.15 / 14.29 | 327 → 330 | 56% | 60.6 |
| 1.0 | 2.41 / 14.44 | 2.16 / 12.11 | 389 → 433 | 66% | 74.4 |
| 1.2 | 1.72 / 10.87 | 2.09 / 14.70 | 538 → 437 | 74% | 86.8 |

Over 20 opens, first Recall p95 was 3.67 ms with warm files and 4.60 ms
after dropping the files from the page cache. All 60 requested file drops
took effect. The most concentrated mix lost throughput. The other two had
lower p95 in this run. Repeat with the intended open-store limit and working
set before sizing a fleet.

## 25 arrivals per second at 100k

This control submits calls every 40 ms, even if the previous one is still
running. It times each request from its scheduled arrival to client completion.
Each build used three fresh copies of the same 100k store, with real query
embeddings and synthetic stored vectors, a warm daemon and a new CLI process
per call over pinned local TLS. Each trial shuffled 600 new queries, 300 Brief
requests and 100 two-message Captures with the same seed for both builds.
The order was M5 then M6, M6 then M5, M5 then M6. At most eight calls could
execute concurrently. The mix used the first 600 entries of the
[M5 paired query list](m5-results.md).

| Operation | Calls per build | M5 p50 / p95 / p99, ms | M6 p50 / p95 / p99, ms |
|---|---:|---:|---:|
| All | 3,000 | 22.670 / 31.925 / 38.838 | 22.872 / 31.539 / 39.647 |
| Recall | 1,800 | 25.586 / 33.387 / 44.897 | 25.639 / 33.263 / 49.413 |
| Brief | 900 | 2.986 / 4.318 / 7.114 | 2.985 / 4.096 / 6.291 |
| Capture | 300 | 3.785 / 5.472 / 34.505 | 3.798 / 5.086 / 86.835 |

All 6,000 calls succeeded. Each build reported one late vector and zero
unavailable vectors. The late calls remain in the table. The mean paired
change in trial Recall medians (M6 minus M5) was −.050 ms. The nominal 95%
range over all 27 bootstrap resamples of the three pairs was −1.380 to
+.827 ms. Three pairs supply little evidence of a change in typical latency.

Five M6 Captures exceeded 15 ms, compared with three on M5. In each M6 trial
one request took 86–93 ms, including 83–88 ms reported inside the daemon.
They each waited less than 1 ms for the driver. Investigate daemon queueing
and durable commit time before increasing load. The highest daemon VmHWM
was 582,992 KiB on M6 and 563,452 KiB on M5. Both exceed the proposed 512 MiB
steady workload ceiling for this mix, even though the sequential runs fit.

## Query length

The remaining opt-in tests passed as measurements. The 10k SQLite store uses
2,000 real stored embeddings and perturbs those vectors for the other rows.
The local model embeds each new query. The branch timing control ran five
variants with 70 new queries per class. Baseline medians for the ≤8, 16 and
32 token classes were 13.7 / 15.4 / 32.1 ms, against 13.8 / 15.5 / 33.0 on M5.

A separate length sweep repeated the same 500 queries per class after the
first pass. These are engine times with a warm index. Labels are approximate
token counts for generated queries.

| Token class | New p50 / p95 / p99, ms | Repeated p50 / p95 / p99, ms |
|---|---:|---:|
| ≤8 | 14.3 / 18.6 / 21.1 | 3.7 / 4.2 / 4.5 |
| 16 | 15.9 / 21.1 / 26.9 | 4.3 / 5.1 / 6.3 |
| 32 | 33.8 / 44.4 / 59.1 | 5.1 / 5.8 / 7.3 |
| 64 | 34.8 / 45.3 / 49.0 | 5.3 / 6.2 / 7.6 |
| 128 | 35.9 / 46.7 / 48.7 | 6.4 / 7.6 / 8.7 |
| 512 | 37.5 / 50.8 / 57.7 | 7.9 / 8.9 / 10.1 |

One of 3,000 new queries had a late vector branch, in the 32-token class.
None of the 3,000 repeat queries did. The new-query median crossed 25 ms at
the 32-token class. The longest observed call was 124.6 ms.
