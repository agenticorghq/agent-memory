# M8 and M9 release assessment

**Hold release.** On four new histories the joint build passed **154/176**
checks. M7 passed **149/176** on the same histories. The
[predeclared minimum](m8-m9-verification.md) was 173. A host that
delegates its memory to this build can miss two real experiences or
receive a related fact in response to a question with no answer.

The [machine-readable scoreboard](m8-m9-scoreboard.json) contains
per-category outcomes, case failures, timings, trial counts, build
digests and coverage gaps. The first independent result is under
`persona.independent`. The 704 known checks and the paired variations
are separate.

| What the agent needs | What the first independent test found | Consequence for the host |
|---|---|---|
| A source for each claim | Unsupported material appeared on 9 of 44 negative Recall requests, down from 19. | Check the subject and requested property in the cited observation before relying on it. |
| A usable history | Seven previously successful temporal requests lost their evidence. They included all four new interval questions. | Treat a missing comparison as unknown. Do not infer that the events never happened. |
| Continuity through uncertainty | No mandatory rule was missed in 20 checks. Three conflicts and three ambiguous requests still failed. | Keep identity, policy and commitments active. Ask for clarification before changing state. |
| A durable record | Fifty forced process restarts preserved every checked acknowledgment. Physical power loss remains untested. | Keep the receipt and distinguish capture from extraction or confirmation. |
| Predictable resource use | At 100k and 25 requests/s, Recall median and peak daemon RSS exceeded their budgets in every trial. | Size capacity on the target device before enabling continuous use. |

M8 binds the requested property and subject to eligible evidence. M9
distinguishes effective time from knowledge time and adds an optional
`RecallOutput.event_span`. The references for a computed interval must
survive packing together. The count measures UTC calendar dates crossed.
The [host guide](m8-m9-host.md) explains the contract, including old clients,
zero days and missing spans. The changes add no production dependency,
schema migration, persistent per-agent cache or remote inference on reads.

The [architecture](m8-m9-architecture.md) and [work split](m8-m9-work.md)
preceded implementation. These milestones share the decision and packing
path. The measurements compare the integrated engine at `8620d9e` with
the M7 checkout at `34c7772`. They cannot attribute the net change to
either milestone alone.

## Quality and token cost

| Evaluation | M7 | M8/M9 |
|---|---:|---:|
| [First independent comparison](m8-m9-independent.md) | 149/176 | 154/176 |
| Complete primary evidence at 10 on those histories | 67/68 | 60/68 |
| Precision of explicit refusals | 25/26 | 35/43 |
| Empty packs when evidence was needed | 1 | 8 |
| Recall tokens, mean / median / p95 | 297.4 / 286 / 542 | 211.7 / 86 / 542 |
| [Known histories](m8-m9-regression.md), including the disclosed M7 audit | 672/704 | 692/704 |
| [Paired development variations](m8-m9-paired.md), each store | 192/1,920 | 1,885/1,920 |

The new histories produced 14 gains and nine losses. The descriptive
range for the paired change spans −1.14 to +6.82 percentage points.
Fewer tokens sometimes reflect missing evidence. The 35 losses in
the paired variations were all positive property questions using
unfamiliar wording. They expose a cost of strict word matching even
when a property really is present. Neither development set counts
toward independent accuracy. Both strict independent runs completed
and returned failure. The runtime stayed frozen after disclosure.

**Token use on matched successes.** Of 72 answerable Recall requests,
63 passed on both engines. Across those 63 the estimated total fell
from 21,023 to 15,900 tokens (24.4%). Twenty-five packs got shorter,
38 were unchanged and none got longer. All 5,123 saved tokens came
from temporal and revision questions. Both engines returned complete
primary evidence on the 51 requests in this subset that scored it.
This comparison deliberately excludes every lost answer. It describes
the cost of these successful reads only.

### Transfer to existing workloads

| Workload | M7 | M8/M9 |
|---|---:|---:|
| LongMemEval-S complete positive evidence at 10 | 28/30 | 28/30 |
| LongMemEval-S negative requests returning material | 5/5 | 4/5 |
| Exact calendar resolution / correctly unresolved | 72/72 and 24/24 | 72/72 and 24/24 |
| Mean binary Recall@50 on 1,000 held-out sentences | .9963 | .9963 |
| BEIR Natural Questions default NDCG / Recall at 10 | .5297 / .7432 | .5297 / .7432 |

On the fixed 30 positive LongMemEval-S questions, Recall / NDCG / MRR /
F1 at 10 stayed .9722 / .8302 / .7883 / .2562. Natural Questions used
100,000 passages and 3,452 judged queries. Unwindowed BM25 scored
.5335 / .7505 and took 224 seconds against 21 for the default.

Extraction replay exited zero but failed 20/20 jobs on both builds due
to missing recordings. No jobs were submitted and no memories resulted.
The calendar controls cover date resolution only. The
[M7 live extraction trial](m7-extraction.md) remains the last separate
live measurement. Treat automatic extraction as supervised.

## Mixed traffic at 100,000 memories

Times are p50 / p95 / p99 in milliseconds from scheduled arrival to
completion. This includes client queueing and process startup.

| Operation | Calls per build | M7 | M8/M9 |
|---|---:|---:|---:|
| Recall | 1,800 | 26.700 / 36.221 / 54.859 | 26.072 / 33.659 / 43.883 |
| Context | 900 | 3.044 / 4.553 / 11.038 | 3.036 / 4.245 / 6.940 |
| Capture | 300 | 3.913 / 5.520 / 32.860 | 3.910 / 6.029 / 10.293 |

- **Recall** missed the 25 ms median target. Both pooled p99s stayed
  below 75 ms. Eleven M7 requests and four candidate requests exceeded
  75 ms. The candidate maximum was 102.09 ms.
- **Capture** met the 15 ms p99 target on the pooled candidate sample.
  One candidate request reached 46.55 ms. In that trial the p99 of
  100 samples equals the maximum by the chosen index convention.
- **Daemon RSS** peaked at 584,176 KiB on M7 and 548,128 KiB on the
  candidate. All candidate trials exceeded 512 MiB, reaching 535.3,
  525.3 and 514.1 MiB. A smaller peak in this sample cannot establish
  a durable reduction.
- **Availability** was 3,000 completed calls per build. One Recall in
  each build had a late vector. None reported unavailable vectors.

Each trial used an independent copy of the same synthetic snapshot,
a warmed Granite 384 model and the shipping CLI over pinned loopback
TLS. An eight-worker client scheduled one request every 40 ms. Seeds
42, 43 and 44 shuffled 600 distinct queries, 300 Context calls and
100 small Captures per trial. Each pair used the same sequence.
The candidate ran second, first and second. The three paired median
differences for Recall averaged −0.546 ms. Resampling the three pairs
gives a descriptive range of −1.636 to +0.256 ms. There is too little
evidence to claim a speedup.

The machine was a Linux cloud worker with AMD EPYC 9V74, a two-core
quota and 8 GiB limit. Builds used Rust 1.100.1, the lockfile and
release optimization. The CLI used its shipping profile. Sorted CLI
samples use zero-based index `min(n − 1, floor(n × p))`. The small
Capture sample makes the tail particularly sensitive to one slow write.

## One CLI call at a time

Each cell covers 200 real CLI invocations over pinned loopback TLS to
a warmed daemon, with p50 / p95 / p99 in milliseconds. Each first
Recall uses a new query. The repeated condition sends the same sequence
again. M7 values come from its original serial run, measured separately
from the candidate. Use the paired mixed traffic trials above for a
same-session comparison.

| Rows and request | M7 | M8/M9 |
|---|---:|---:|
| 10k new Recall | 20.790 / 27.919 / 34.081 | 26.358 / 36.909 / 86.429 |
| 10k repeated Recall | 6.762 / 8.003 / 15.791 | 9.011 / 12.781 / 18.343 |
| 10k Context | 1.852 / 2.565 / 4.548 | 2.288 / 3.800 / 5.959 |
| 10k small Capture | 3.610 / 5.230 / 8.974 | 5.126 / 12.580 / 31.633 |
| 100k new Recall | 23.625 / 29.112 / 35.473 | 28.337 / 39.891 / 49.799 |
| 100k repeated Recall | 13.361 / 15.656 / 20.587 | 15.473 / 21.390 / 33.675 |
| 100k Context | 1.633 / 2.113 / 3.017 | 2.381 / 3.600 / 6.253 |
| 100k small Capture | 3.335 / 5.844 / 8.210 | 4.137 / 7.332 / 13.760 |

Neither build reported a failed call or late or unavailable vectors.
The candidate missed the new-query median target at both sizes. At
10k, two new and one repeated Recall exceeded 75 ms and eight Captures
exceeded 15 ms. At 100k no Recall crossed 75 ms and one Capture exceeded
15 ms. The p99 goals passed at 100k. These short trials do not support
concluding that a larger store improves tail latency.

Peak daemon RSS changed from 429,036 to 413,428 KiB at 10k and
499,340 to 514,076 KiB at 100k. The stripped CLI measured 1,657,208
bytes. The GNU time branch of the CLI test could not run. As a separate
check, Linux `wait4` measured a maximum 2,264 KiB for both CLIs over
50 processes each against the same warm candidate daemon at 100k.

At 100k a separate 200-query pass averaged 720.9 estimated tokens
per Recall compared with 723.4 on M7. Reusing the matching tag reduced
the Context example from 131 to 47 tokens and the optional Brief from
140 to 48. The host must retain the corresponding pinned content for
the same agent and scope.

## A growing SQLite history

The archive uses the server adapter, a fresh process for each size and
one known history. Each background observation adds ten virtual minutes,
so 100,000 rows cover roughly 694 virtual days. The harness lets queued
work settle every 128 rows. The model and ordered input digests matched.
This tests how background volume affects one person's history. It cannot
establish generalization to new people or years of continuous uptime.

### Real Granite embeddings

Both builds passed all 44 checks at every size and recovered complete
primary evidence on 17/17 requests at 10. Candidate NDCG@10 was .953 at
all three sizes. The following table isolates the 23 ordinary hybrid
calls from the eight time-scoped calls that report `vector_as_of`.
Times use nearest-rank p50 / p95 / p99 in milliseconds. With so few
queries p99 is the slowest observed request.

| Rows | M7 hybrid | M8/M9 hybrid | Known revision, M7 → M8/M9 | Peak benchmark RSS, KiB, M7 → M8/M9 |
|---|---:|---:|---:|---:|
| 1,000 | 18.55 / 23.07 / 26.56 | 17.65 / 24.83 / 27.61 | 11.01 → 10.92 | 401,932 → 401,980 |
| 10,000 | 16.59 / 21.16 / 21.95 | 18.49 / 25.48 / 27.16 | 40.68 → 36.80 | 451,428 → 443,564 |
| 100,000 | 25.13 / 52.93 / 56.75 | 42.15 / 69.75 / 81.09 | 38.81 → 45.25 | 816,484 → 815,616 |

**At 100k the candidate missed both hybrid latency goals.** Across all
31 Recall requests, including time-scoped calls, M7 measured
23.41 / 52.93 / 56.75 ms and M8/M9 measured 37.62 / 69.75 / 81.09 ms.
One request exceeded 75 ms. Both builds warned of an incomplete
`knowledge_window` at 10k and 100k. Even though the required revision
was found here, an empty result from a bounded scan cannot establish
that a person never did something.

The 100k run took 2,187 seconds including load and checks, compared
with 2,022 on M7. Benchmark RSS includes fixture generation, the engine
and mapped model weights. The separate daemon measurements above use
a prebuilt store. These single archive runs occurred at different times,
so the observed slowdown warrants investigation on a matched machine.

The largest observed combined SQLite file lengths for the candidate
were 8.6, 44.2 and 777.0 MiB by size. At 100k the main file reached
400.8 MiB alongside 375.5 MiB of write-ahead log and 0.8 MiB of shared
memory. A separate observer sampled file lengths every 750 ms. These
are transient logical sizes. Actual disk allocation, short peaks between
samples and steady-state size after checkpointing can differ. The
measurements alone cannot attribute the read slowdown to the log.

### Vectors disabled

The six vectors-off runs across both engines passed 44/44 apiece with
complete primary evidence on all 17 requests. The 23 ordinary calls
reported `vector_unavailable` as expected. The remaining eight used
the time-scoped path. Candidate NDCG@10 was .944 at each size.

| Rows | M7 ordinary, ms | M8/M9 ordinary, ms | Known revision, ms, M7 → M8/M9 | Peak benchmark RSS, KiB, M7 → M8/M9 |
|---|---:|---:|---:|---:|
| 1,000 | 2.10 / 3.30 / 3.69 | 2.00 / 3.14 / 3.47 | 10.54 → 10.79 | 32,832 → 32,668 |
| 10,000 | 2.55 / 4.27 / 4.67 | 2.30 / 3.71 / 3.82 | 45.26 → 38.60 | 75,380 → 75,756 |
| 100,000 | 2.91 / 8.61 / 10.29 | 3.18 / 14.59 / 19.44 | 38.95 → 40.03 | 415,048 → 415,116 |

At 100k the largest observed combined SQLite length was 340.9 MiB.
The run including preload took 1,602 seconds against 1,296 for M7.
The ordinary tail also rose with vectors disabled. Test storage,
concurrent maintenance and candidate selection alongside model cost.
One repeated history gives insufficient evidence to disable embeddings
for a personal agent.

## Where time goes

The 10k scale test uses real embeddings of Wikipedia sentences and
300 calls per cell. The 1,000-token, k = 20 rendered results took
16.0 / 22.2 / 26.4 ms on M7 and 18.3 / 24.2 / 37.5 ms on M8/M9.
Turning on the fast reranker raised the candidate times to
36.8 / 50.5 / 67.0 ms. Keep reranking opt-in until it demonstrates
enough extra evidence to justify that cost on the intended workload.
The separate synthetic lexical test exceeded its 3 ms p95 budget on
frequent terms alone (6.95 → 7.69 ms). Mixed and rare queries met it.

The candidate's engine-only test issued 500 queries for each length
and cache state at 10k. Uncached queries up to eight tokens took
14.3 / 18.7 / 21.7 ms. At 32 tokens they took 33.2 / 44.3 / 50.1 ms,
with one late vector. Repeating the 32-token queries took
5.4 / 6.1 / 8.0 ms. A separate 70-call component probe measured a
29.8 ms median for embedding alone at that length. Omitting the lexical
branch still took 33.2 ms median. Optimizing only the evidence packer
cannot bring this workload under 25 ms.

Across 1,200 fusion calls at 10k and 100k, the combined ranking and
packing stage took 1.13 / 1.58 / 2.98 ms, up from 0.98 / 1.34 / 1.62 ms.
One candidate call continued for 1.50 ms beyond the 76 ms cutoff.

### Write capacity

The engine benchmark exercised durable Remember calls for ten seconds
per cell with rate limits off. The targets apply to the reference NVMe
machine. Measurements here use a shared virtual disk and are provisional.
Neither build returned a busy response or failed a write.

| Concurrent load | M7 acks/s | M8/M9 acks/s | Target | M8/M9 p50 / p95 / p99, ms |
|---|---:|---:|---:|---:|
| One agent, 16 clients | 3,544 | 3,055 | 2,000 | 3.25 / 11.87 / 32.41 |
| 100 agents, one writer each | 2,509 | 1,949 | 10,000 | 47.43 / 94.81 / 122.41 |

Both rates fell on this run. The change set leaves the durable writer
untouched. Measure queue delays, flush time and store contention on the
deployment volume before changing synchronization or batching.

Direct Remember over loopback TLS at 100k took 5.54 / 8.90 / 21.40 ms
against 3.96 / 5.07 / 7.56 ms for M7. All 100 calls per size and
transport completed across Unix sockets and TLS. Direct Remember
acknowledges a different operation from capturing an episode.

The lexical fleet test used two clients and 20 stores of 1,000 memories
with eight open at once. At each of three Zipf exponents the harness
issued 1,000 calls split 90% Recall and 10% Remember. Both builds
completed all calls. At exponents 0.8, 1.0 and 1.2 the candidate
served 312, 400 and 500 requests/s respectively, compared with
408, 431 and 515 for M7. Candidate p95 was 16.01, 13.41 and 11.96 ms.

## Verification and limits

The locked release workspace completed with **922 passed, zero failed
and five ignored**. All five opt-in tests passed separately, including
the CLI budgets, reranker timing, two latency tests and crash loop.
Generated contracts passed `agent-memory-codegen check`. The crash
test used nine agents, 50 forced kills, 121,762 acknowledged writes
and 199,445 presence checks across restarts. It found zero lost and
zero duplicated writes.

The in-memory, SQLite and server trace runs each passed 7,238 steps
with 61 skipped and zero failures. Extended SQLite S7, S10 and S11
passed 82, 54 and 122 steps respectively. S10 also passed all 54
steps on the memory backend and with vectors disabled. No private
or erased source surfaced in the new histories. The nine prohibited
hits were unrelated answers from permitted records. The workspace
includes authorization, trust, erasure, revision and compatibility
tests. The Linux keyring test permits an early return on an unsupported
host, so successful keyring storage is unconfirmed here.

An early model reload under contention took 2.61 seconds against a
two-second limit. A development run also exhausted temporary storage
while workloads overlapped. Separate runs resolved the resource
conflict. The final workspace passed and an isolated reload took
570 ms. The earlier observations still matter when sizing a busy worker.

The host denied creation of the network namespace for `recall-e2e`.
The loopback results measure a real CLI and daemon without namespace
isolation. LazyFS was unavailable and the block-level runner lacked
device-mapper and loop devices. Run both storage checks on the target
stack before relying on power-loss recovery. Follow the
[verification runbook](verification.md) for the suite and the
[independent protocol](m8-m9-independent.md#reproduction-and-integrity)
for the first comparison.

## What to validate before deployment

1. **Separate observations from conclusions.** In a new candidate,
   distinguish relevant observations the host may inspect from evidence
   that certifies a value or a complete event pair. Preserve provenance
   and access checks on both paths. A missing, disputed or unverified
   endpoint must never supply a duration. Evaluate wrong owners, genuine
   paraphrases and incompatible claims on independently authored histories.
2. **Trace cost on the same history.** Alternate both builds on identical
   stores at 100k. Measure queueing, embedding, candidate reads, packing,
   WAL growth and checkpoint progress during active writes and idle recall.
   Include long queries and background maintenance. Retain durability and
   privacy settings when testing a smaller memory budget.
3. **Prove recovery and continuity together.** On a storage test runner,
   interrupt writes and background extraction around a correction, an
   erasure and a due reminder. After recovery verify receipts, the two
   clocks, current policy, erased-source exclusion and reminder state.
   Repeat with a populated extraction cache and a separately labeled
   live trial before enabling automatic promotion.
