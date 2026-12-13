# Why a 4,096-record history window can still be slow

**Recommendation.** Test bounded ranges of memory row IDs in the SQLite
historical reader. Keep the existing visibility rules, erasure paths and
caller-visible window. A forced index alone made older snapshots slower.
The shipping reader and the [frozen scorecard](final-report.md) are unchanged.

## Observation

In the [M6 archive](m6-results.md#archive-scaling-and-the-historical-query)
the 100k vectors-off profile took 651.76 ms to answer the explicit revision
question. Each of the other 30 Recall requests finished in at most 7.31 ms.
Those requests use different read paths. The following diagnostic isolates
the historical SQL and checks how its work scales.

The [core reader](../../../crates/agent-memory-core/src/read/recall/history.rs)
requests up to 16 pages of 256 rows in descending memory ID order. It may read
one more row to flag an incomplete window. Authorization, kind selection,
lexical scoring and final sorting follow. The 4,096 limit bounds records handed
to this stage, before all source and privacy checks have finished.

The [SQLite reader](../../../crates/agent-memory-store-sqlite/src/history.rs)
merges open versions and closed assertion intervals, joins their surviving
logical rows and resolves names as of the requested revision. SQLite 3.54.1
used an ordered merge with a primary-key seek on each side. The
[closed version key](../../../migrations/sqlite/store/0010_knowledge_revisions.sql)
starts with memory ID. At a recent revision, many older closed intervals can
fail the knowledge test. The engine can examine them again on each page while
trying to find a qualifying row. A small output limit alone does not bound
that work.

## Controlled comparison

A read-only Rust probe used the workspace's release `rusqlite` build and
bundled SQLite 3.54.1. The input was a private SQLite backup of synthetic
background records during the M6 real-embedding run. No reserved questions
or gold labels were used. Each experiment used a single read transaction.
The first snapshot had 20,224 logical rows and 80,384 closed versions.

- **Default** used the exact `SNAPSHOTS` query, active/probation/suspect
  status filter, validity at the newest row's effective time, descending ID
  order and page limit. There was no trajectory or trust override.
- **Forced index** added `INDEXED BY assertion_known_to` to the closed arm.
  This makes the end of the knowledge interval the leading search key. SQLite
  then has to order candidate rows by ID.
- **Bounded ranges** added a lower ID bound to both arms. For upper bound
  `hi`, read only IDs greater than `hi - 512` and at most `hi`. After a full
  page, continue below the last returned ID. After a short or empty page,
  continue at the lower bound. Stop at ID zero or after 4,097 output rows.
  A short internal range must never be treated as the end of the logical
  history page.

The probe read every selected column and checked equal ordered row digests
and counts across all variants. It rotated the order for three passes and
reported their median in milliseconds. VM steps are SQLite statement counters
summed over the page queries. They give a repeatable work count for these
snapshots. The times include SQL stepping and hashing and exclude preparing
statements, computing the starting ID, privacy checks and ranking. Concurrent
archive ingestion shared the CPU. These timings cannot establish end-to-end
latency or privacy equivalence.

| Knowledge position | Rows returned | Default ms | Forced index ms | Bounded ranges ms | Default → bounded VM steps |
|---|---:|---:|---:|---:|---:|
| Latest | 4,097 | 76.77 | 14.57 | 14.58 | 6,755,236 → 792,076 |
| Insert 128 rows before the end | 4,097 | 84.41 | 16.86 | 14.76 | 6,715,054 → 795,926 |
| Insert halfway through | 4,097 | 31.04 | 185.88 | 12.34 | 3,320,494 → 795,926 |
| Insert one tenth through | 2,022 | 6.46 | 156.77 | 5.84 | 465,901 → 380,743 |
| Latest, only every 16th row qualifies | 1,264 | 17.46 | 6.55 | 10.73 | 1,497,808 → 820,901 |

The last row deliberately adds an ID-modulo filter to exercise sparse
matches. The bounded variant needed 40 internal statements there, compared
with five for the default. Large holes in the ID sequence or very selective
filters could make fixed-width ranges expensive.

## Larger snapshot

The second backup contained 96,256 logical rows and 384,608 closed versions.
The same three plans again agreed on the ordered digest of every selected
column. All five cases returned 4,097 rows, including the window probe.

| Knowledge position | Default ms | Forced index ms | Bounded ranges ms | Default → bounded VM steps |
|---|---:|---:|---:|---:|
| Latest | 391.84 | 12.33 | 13.71 | 32,606,596 → 792,652 |
| Insert 128 rows before the end | 364.59 | 13.62 | 12.38 | 32,565,934 → 795,926 |
| Insert halfway through | 182.00 | 985.93 | 17.77 | 16,245,934 → 795,926 |
| Insert one tenth through | 46.16 | 1,889.81 | 13.51 | 3,154,605 → 795,617 |
| Latest, only every 16th row qualifies | 244.07 | 22.66 | 42.70 | 22,547,921 → 2,680,041 |

The default query's instruction count increased with the length of the
closed-version history. The bounded query used almost the same number of
instructions for both latest-revision snapshots. On the sparse control it
needed 129 statements to the default's 17. This makes sparsity and erasure
gaps important test dimensions for a follow-up implementation.

## Before changing the reader

1. Preserve the visibility and privacy semantics of the original CTE. Seek
   across physically empty ranges without retaining a second store of
   sensitive text. Keep the revision cutover and the transaction stable.
2. Compare all fields across both backends with sparse IDs, long histories
   on one row, deleted sources, renamed or merged nodes, revoked evidence,
   trajectory visibility, trust and time filters. Include exact page
   boundaries and 4,095 / 4,096 / 4,097 eligible records.
3. Exercise erasure and stale-worker races, reopen and restore. Verify
   `knowledge_window`, citations, ordering, ranking and omission flags. Measure
   complete Recall on a quiet host with real workloads and multiple revision
   ages before choosing a range size or shipping an optimization.
