# P2 C7b: the engine at 1M memories and 100k entities, PROVISIONAL

Shared 4-vCPU VM, 15 GB RAM (owner decision D2: no reference runner), load about 2.5 during the
runs. `agent-memory-bench scale` (release build) on the pinned 1M fixture: the Simple English
Wikipedia sentences of `corpora.sh` with their real embeddings (`wiki/c1m.f32`, sha256 pinned in
the manifest as `wiki_1m`; `corpora.sh embed-1m` took about 4 h at 60-68 rows/s here). The store:
1,000,000 memories with vectors, the 100,000 most frequent capitalised names as entities (the last
appears twice), 1,221,395 mentions; SQLite, 2.8 GB. The questions are 300 NQ questions
(`nq/queries.jsonl`).

- [first.md](first.md): the first run, on main 274a637.
- [final.md](final.md): the last run, after the fixes below and their review, with each recall's
  time per step.

| gate | budget | first run | after the fixes (five runs) | verdict |
| --- | ---: | ---: | ---: | --- |
| recall@50 of the code path, held-out sentences | ≥ 0.95 | 0.9770 | 0.9770 | pass |
| recall@50 of the code path, NQ questions | ≥ 0.95 | 0.9693 | 0.9693 | pass |
| H16 mixed (real questions), p95 | ≤ 70 ms | 60.6 | 33.2-35.2 | pass |
| H16 frequent-only, p95 | ≤ 25 ms | 37.5 | 11.5-14.6 | pass |
| `recall` lexical + graph, p95 | ≤ 80 ms | 237.0 | 38.0-43.0 | pass |
| `recall` full (query embedded), p95 | ≤ 100 ms | 359.0 | 83.4-135.0 (107.2 in final.md) | open |
| code index after a cold open | ≤ 1,000 ms | 1,380 | 672-1,549 | open |

The recall@50 numbers equal spike S-6's at 1M (0.977 / 0.969): the binary codes work as designed on
the store's own fixture.

## What the first run found, and the fixes (round 44)

Each `recall` now reports its time per step (`Engine::set_recall_trace`): the bench prints them
under each recall row.

1. **Rules were read by a full table scan.** `rules()` asked for `authority = 4 ORDER BY m.rid`,
   and SQLite chose to walk `memories` in rowid order rather than the `mem_rules` partial index:
   about 100 ms on every recall at 1M. The order is now applied after the read; the walk takes
   0.2-0.3 ms. A plan test pins the shape.
2. **A busy entity's mentions were sorted in full.** The graph step reads an entity's 32 most
   recent and 32 most salient mentions and counts them (its fan). The shapes joined every mention of
   the node to its memory and sorted them: about 30 ms per read and 55 ms for the count for a name
   with 22,000 mentions, so the graph step's p95 was 125-157 ms. Migration 0008 puts the reads' tie
   breaks (`memory_rid DESC, role`) in `mentions_recent` and `mentions_salient`; a read at now over
   the current statuses walks the index range `current = 1` in order and stops after `limit` rows
   that pass the filter, and the fan is counted from the index (storage §7.4 had allowed this since
   round 15). Graph p95: 4-6 ms. A conformance case checks that this shape returns exactly what the
   exact shape returns (staging, retirement, supersession, adoption, probation, personal rows, ties,
   a `valid_to` still ahead, a merged group, five filters, both orders, four limits).
3. **Counting a common word's documents walked its posting list.** `fts5vocab` counts a term's
   documents by reading its whole posting list: 15-26 ms per question for the frequent words. On a
   reader, counts of at least 5,000 documents are cached per store (file and `store_id`) for at most
   60 s, while the index's row count has moved by at most 2 % of the count. Frequent-only H16 p95:
   37.5 to 12-15 ms.
4. **The vector step read every candidate's memory row.** It now checks the filter on the memory
   rows best first, a chunk at a time, until `k` pass.

## What stays open

- **Full recall** depends on the vector step, which reads the 1,600 stored vectors the binary
  codes pick (32 × 50) to rerank them exactly: 25-50 ms of random reads on this VM whatever the
  page cache holds (with or without `mmap`), so the step's p95 moved between 35 and 104 ms from one
  run to the next. Levers, for the reference runner first: the f16 rerank copy the plan names (half
  the bytes), or fewer candidates for recall than the gate's k' (the gate measures 1,600).
- **The cold code index** reads 1M codes after the files leave the page cache: 0.67-1.55 s here,
  bound by the VM disk. It needs the reference runner's NVMe to judge.
- `--deep` (cold entries) was not measured.

## Reproduce

```sh
crates/agent-memory-testkit/tools/corpus/corpora.sh all       # the pinned sources, 100k embeddings
crates/agent-memory-testkit/tools/corpus/corpora.sh embed-1m  # the other 900k (hours)
cargo build --release -p agent-memory-bench
AGENT_MEMORY_MODEL_DIR=<absolute model dir> target/release/agent-memory-bench scale --out scale.md
# later runs: add --reuse to keep the built store
```
