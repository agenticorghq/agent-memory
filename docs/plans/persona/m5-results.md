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
