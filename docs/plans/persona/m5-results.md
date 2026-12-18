# M5 · Local recall and write-path measurements

The [M4 comparison](m4-results.md) left a median of 35.15 ms for novel CLI queries on
a warm 100k store. The [design](m5-performance.md) lists possible interventions. The
experiments below use the original Granite model, f32 vectors, lookup depth, filters,
token cap, sync mode and access checks. No external model runs on the read path.

## Where the time went

On this two-CPU runner the 10k branch timing test measured the following medians in
milliseconds. Each cell has 70 fresh calls. Variants were interleaved within each query
length. This in-process diagnostic times the overlapping spans separately.

| Nominal query class | Full call | Embedding run | Lexical | Vector search | Fusion and pack | Full call with early embedding |
|---|---:|---:|---:|---:|---:|---:|
| ≤8 | 24.1 | 19.1 | 1.2 | 3.4 | 0.9 | 23.8 |
| 16 | 26.7 | 22.0 | 1.7 | 3.4 | 0.9 | 26.5 |
| 32 | 33.7 | 28.8 | 2.8 | 3.4 | 1.0 | 33.3 |

The gain from early submission was small. The default still samples the vector branch
after lexical search to determine graph seeds. The cross-encoder remains opt-in.
A separate CPU probe issued 300 distinct capped token sequences, median length 15 with
special tokens, after six warm-ups. Each row used a fresh process. Times exclude initial
model loading and query cutting. The six baseline threading variants returned identical
f32 bytes.

| M4 query pool | RAYON_NUM_THREADS | p50 / p95 / p99 ms |
|---|---|---:|
| 2 | unset | 21.13 / 28.24 / 31.84 |
| 2 | 2 | 16.05 / 21.84 / 28.06 |
| 1 | 1 | 24.59 / 28.21 / 40.27 |
| 2 | 1 | 26.51 / 31.77 / 38.39 |
| 1 | unset | 28.11 / 32.53 / 43.25 |
| 1 | 2 | 25.95 / 29.10 / 47.23 |

A separate syscall count found 840 opens of `/proc/cpuinfo` for ten singleton queries
with the environment unset. Explicitly setting two threads reduced that to zero. Candle
queries the thread count on every matrix product. A library should leave the host's
global environment alone.

## Changes retained for evaluation

- For single queries of at most 24 model tokens, do the small attention products directly.
  On x86-64 hosts with the required AVX2 and FMA features, process independent token
  lanes in the existing Rayon pool via the safe SIMD API already in the dependency graph.
  Each layer uses the loaded weights in place. Longer sequences and document batches use
  the existing Candle implementation. A separate AVX-512 trial saved about 0.3 ms at the
  median in two pairs. It did not justify adding a processor-specific build requirement.
- Preserve the full Hamming shortlist. Resolve main and aside spaces in one snapshot.
  Select cutoff ties in increasing row-ID order and release the code-index read lock before
  exact scoring. SQLite borrows each canonical vector blob in groups of up to 128 row IDs.
  Unsorted or duplicate IDs retain point-lookup behavior. The f32 reduction order and
  final score ties are unchanged.
- Limit cached query vectors to 1,000 per agent, five minutes from insertion and 16 MiB
  of accounted bytes across the process. Hash the authenticated scope, privacy generation,
  embedding identity, token cap and tokenizer cut. A ticket captured before opening the
  snapshot fences late cache admissions after a forget. A removal invalidates outstanding
  tickets across agents while leaving unrelated cached vectors available. No caller
  receives another caller's complete response from a cache.
- Reuse exact term frequencies within one bounded encode snapshot. Preserve the existing
  policy for approximate high counts. SQLite migration 0012 adds a partial queue index
  over kind, state and due time. A worker can skip deferred jobs it cannot execute while
  retaining global priority, row order and lease checks. Version 11 can serve during this
  additive migration. A binary that predates 0012 cannot open a migrated store.

The 300-query attention and projection probe differed from baseline by at most
5.37 × 10⁻⁷ per coordinate, with minimum cosine above .99999999999. The first 200
warm comparisons at each of 10k and 100k returned identical ordered top-20 references.
Numeric comparison supplements the end-to-end gates. A different processor, a near tie
or the timing of a late vector branch can change a ranking.

## Paired 100k loopback measurement

M4 `a70c7f2` and M5 `8501332` used the same CLI and pinned TLS, a fresh daemon and
a fresh copy of the same 100k SQLite store for each run. Stored vectors are synthetic.
Query embeddings use the verified local model. One client issues 1,000 different queries
after warming the model and index, then repeats the same queries. Default k is 20 and the
budget is 1,000 estimated tokens. Each pair uses the same fixed input order. The first
300 queries come from the earlier timing control. The rest sample ten distinct words
from its sorted vocabulary with seed 42. The process order was M4 then M5, M5 then M4,
then M4 then M5.

| Run | M4 novel p50 / p95 / p99 ms | M5 novel p50 / p95 / p99 ms | Late vectors M4 / M5 |
|---|---:|---:|---:|
| 1 | 35.506 / 46.492 / 72.560 | 25.124 / 33.252 / 48.310 | 6 / 1 |
| 2 | 36.017 / 45.622 / 75.430 | 24.995 / 32.554 / 42.797 | 2 / 1 |
| 3 | 35.323 / 44.977 / 58.382 | 24.340 / 31.343 / 42.805 | 0 / 1 |
| Pooled novel, 3,000 each | 35.680 / 45.593 / 69.435 | 24.841 / 32.374 / 43.019 | 8 / 3 |
| Pooled repeated, 3,000 each | 14.591 / 17.564 / 24.567 | 13.672 / 17.058 / 30.295 | 0 / 0 |

All 12,000 calls succeeded. No model was missing. The late branches remain in the
percentiles. The pooled novel median was 30.4% lower. Across the three pairs, the
mean reduction in run medians was 10.796 ms. An exact enumeration of 27 bootstrap
resamples of the three pairs gives a nominal 95% interval of 10.382–11.022 ms.
Three runs provide little information about variation across hosts. One candidate
median exceeded 25 ms and repeated p99 increased 5.728 ms. The pooled result meets
the nominal novel-query latency thresholds on this sample. It cannot certify full
vector participation or the namespace-isolated service objective.

After each repeat run a separate read of the first 200 queries captured result IDs.
All 600 paired lists matched in order. This does not compare the original responses
on calls with a late branch. The highest sampled daemon peak was 533,076 KiB on M4
and 517,844 KiB on M5. This exercise used closed-loop arrivals and one warm store.

## Persona controls

The campaign started at `fa6e6cb`. A separate four-profile reopen check ran at
`8be5b1e` with the same binaries. Only this report changed between those commits.
Seed 42, Granite 384, server, no cross-encoder. Each row counts the first iteration.
The two fit runs on each backend returned the same rankings and pass counts.

| M5 sample | Passed | Complete evidence at 10 | NDCG / MRR at 10 | False factual injections |
|---|---:|---:|---:|---:|
| Fit, memory | 176/176 | 68/68 | .9603 / .9412 | 0/44 |
| Fit, SQLite | 176/176 | 68/68 | .9603 / .9412 | 0/44 |
| Confirmation, SQLite | 176/176 | 68/68 | .9494 / .9265 | 0/44 |
| Fit after reopen, SQLite | 176/176 | 68/68 | .9603 / .9412 | 0/44 |

The first three rows reproduce [M4](m4-results.md#persona-results). Each row also
passed four negative reminder checks and all 16 episode evidence checks. Without
vectors, the one-profile server runs passed 44/44 both immediately and after
settling on each backend. SQLite passed 44/44 on reopen and under strict scoring.
Both direct engines passed 42/42 executed with two server-only cases unsupported.
The invalid size control exited 2. At 1,000 memories with real embeddings SQLite
passed 44/44, with 17/17 complete primary results and .9091 NDCG at 10.

## Workspace and independent controls

The release workspace passed **844 tests**, with zero failures and five ignored
(M4 had 832 passes). The checks included the real Granite reference vectors and
single-query projection boundaries, tokenization, managed reload, access, erasure,
crash recovery and code generation. The shipping CLI build and standalone codegen
check passed. Each of the SQLite, memory and server legacy suites passed 7,238
steps with 61 skipped. The calendar replay passed 72 exact dates and 24 intended
unresolved cases. Both S10 vector settings passed all 54 steps.

On the fixed LongMemEval-S sample, complete evidence remained at 28/30 and
recall / NDCG / MRR / F1 at 10 remained .9722 / .8302 / .7883 / .2562. The mean pack
used 967.2 estimated tokens. One multi-session question missed three required turns
and a preference question missed one. All five unanswerable probes still returned
material. All 20 extraction replays lacked recorded responses. The process exited
successfully but this supplies no evidence about live extraction fidelity.

### 10k real-vector corpus

The 1,600-row shortlist achieved .9963 recall at 50 on 1,000 sentence queries and
.9953 on 1,000 NQ queries. The separate 100k-passage lexical control with 3,452
judged queries scored .5297 NDCG and .7432 recall at 10, unchanged from M4.
Times below are warm in-process p50 / p95 / p99 in milliseconds, 300 calls per cell.
The full unrendered M5 row had zero late vectors.

| Condition | M4 | M5 |
|---|---:|---:|
| Lexical and graph | 3.4 / 4.7 / 5.8 | 3.3 / 4.7 / 6.6 |
| Full, no rendering | 24.9 / 31.3 / 38.7 | 15.5 / 21.6 / 30.9 |
| Text, 1k tokens, k 20 | 25.4 / 33.6 / 39.2 | 15.6 / 20.0 / 24.9 |
| Text, 1k tokens, k 20, fast reranker | 42.6 / 54.5 / 67.4 | 32.2 / 44.2 / 68.2 |
| Text, 12k tokens, k 200 | 30.1 / 38.0 / 49.3 | 20.5 / 29.4 / 55.2 |
| Text, 12k tokens, k 200, fast reranker | 46.3 / 57.7 / 63.6 | 35.8 / 47.7 / 52.7 |

Tail latency increased for the lexical control, the small reranked pack and the
large default pack. The reranker still costs more than the standard median target.
The host denied network namespace creation, had no mounted LazyFS and lacked
block fault-injection prerequisites. All three checks remain open.

## Short CLI and write controls

As in M4, each cell has 200 complete light CLI calls over pinned loopback TLS.
Synthetic stored vectors, real query embeddings, no cross-encoder, default k 20,
1,000-token Recall cap. Times are p50 / p95 / p99 in milliseconds. There were
no CLI failures, missing vectors or late vector branches in the M5 groups.

| Operation | M5, 10k | M5, 100k | M4, 100k |
|---|---:|---:|---:|
| Novel Recall | 19.84 / 29.25 / 67.20 | 26.45 / 37.55 / 46.91 | 35.15 / 47.58 / 61.39 |
| Repeated Recall | 6.89 / 8.86 / 12.26 | 13.77 / 17.13 / 29.78 | 15.26 / 18.26 / 22.42 |
| Context | 1.83 / 2.38 / 4.52 | 1.68 / 2.07 / 4.67 | 1.78 / 2.60 / 4.14 |
| Context, tag hit | 1.84 / 2.78 / 4.43 | 1.72 / 1.99 / 3.34 | 1.67 / 1.95 / 3.14 |
| Brief | 1.77 / 1.97 / 2.12 | 1.94 / 2.17 / 3.45 | 1.86 / 2.97 / 6.09 |
| Brief, tag hit | 1.76 / 2.54 / 32.95 | 1.77 / 2.04 / 2.50 | 1.88 / 2.05 / 3.63 |
| Two-message Capture | 3.71 / 7.93 / 37.63 | 3.38 / 4.83 / 11.08 | 3.67 / 7.16 / 14.36 |
| Mean Recall tokens | 723.19 | 720.15 | 721.25 |
| Peak daemon KiB | 436,220 | 490,804 | 526,428 |

The 100k novel median missed 25 ms on this sample, despite the larger paired
experiment's lower result. At 10k, Capture and tag-hit Brief exceeded the target
tail. Full and matching-tag briefs sent 140 and 48 estimated tokens. Structured
fields still carry the rule and reminder semantics. Across sizes and query classes,
the separate fusion test measured .98 / 1.31 / 1.53 ms for fusion and packing, with
one late call (M4 had 1.02 / 1.43 / 2.54 ms).

With 100 calls per transport at 100k, Remember measured 3.63 / 6.50 / 33.70 ms on
the Unix socket and 4.47 / 8.65 / 11.68 ms on loopback TLS. The ten-second capacity
cells recorded 4,960 acknowledgments/s for one agent with 16 clients and 2,707/s
for 100 agents with one writer each. M4 recorded 4,443 and 2,403. Neither M5 cell
reported busy responses or failures. The 100-agent rate is well below the 10,000/s
reference target. These measurements depend on the shared virtual disk.

## Archive and fleet

On one SQLite profile, the vectors-off archive passed 44/44 and recovered 17/17
primary evidence groups at each size, with .8926 NDCG at 10 throughout. Benchmark
process peaks at 1k / 10k / 100k were 32,380 / 75,324 / 415,892 KiB. With genuine
stored vectors at 10k it passed 44/44 with 17/17 complete groups, .9014 NDCG and
477,272 KiB peak. This matches M4's evidence scores. The campaign did not measure
100k real-vector quality.

The six CPU configurations above produced identical vectors within M5. The default
two-worker query probe measured 11.99 / 19.85 / 24.01 ms. In the 70-call branch
control, full-call medians moved from 24.1 / 26.7 / 33.7 ms on M4 to 13.8 / 15.5 /
33.0 ms on M5 for the ≤8, 16 and 32 classes. Long queries still pay for the
general encoder.

The fleet run used 20 agents with 1,000 memories each, eight open slots, two clients,
90% lexical Recall and 10% Remember. Each row covers 1,000 requests. No request
failed. The working set and eviction order can vary with concurrent scheduling.

| Zipf exponent | M4 p50 / p95 ms | M5 p50 / p95 ms | M4 → M5 requests/s | M5 hit rate | M5 RSS MiB |
|---|---:|---:|---:|---:|---:|
| .8 | 3.48 / 10.97 | 3.56 / 16.25 | 405 → 327 | 58% | 62.7 |
| 1.0 | 1.92 / 10.51 | 2.41 / 14.44 | 493 → 389 | 68% | 78.2 |
| 1.2 | 1.82 / 13.42 | 1.72 / 10.87 | 504 → 538 | 75% | 79.2 |

The less concentrated mixes slowed. Cold-file first Recall p95 across 20 opens rose
from 3.72 to 5.04 ms. One shared-runner observation cannot identify the cause.
Measure store-open contention, queue age and p99 on deployment hardware before
selecting a fleet budget. No fleet-wide speedup is established.

The follow-up review identified two lifecycle issues for the integration pass.
Expired query entries could remain allocated during inactivity, and a retry could
observe a committed Forget receipt before the first caller had cleared local caches.
The durable privacy epoch already isolated subsequent reads across the commit.
