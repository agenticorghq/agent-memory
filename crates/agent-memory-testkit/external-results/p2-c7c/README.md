# P2 C7c: the two open 1M gates, PROVISIONAL

Same machine and fixture as [C7b](../p2-c7b/README.md): a shared 4-vCPU VM with 15 GB of RAM (owner
decision D2), the pinned 1M fixture (1M Simple English Wikipedia sentences with real embeddings,
100k entities, 1.2M mentions, a 2.8 GB SQLite store), `agent-memory-bench scale --reuse`, release
build. Four runs: [run1.md](run1.md), [run2.md](run2.md), [run3.md](run3.md), and
[run4.md](run4.md) after the review's fixes (it checks that the snapshot step read the file).

| gate | budget | C7b (round 44) | C7c, four runs | verdict |
| --- | ---: | ---: | ---: | --- |
| recall@50 of the code path, held-out sentences | ≥ 0.95 | 0.9770 | 0.9770 | pass |
| recall@50 of the code path, NQ questions | ≥ 0.95 | 0.9693 | 0.9693 | pass |
| H16 mixed (real questions), p95 | ≤ 70 ms | 33.2-35.2 | 40.4-45.5 | pass |
| H16 frequent-only, p95 | ≤ 25 ms | 11.5-14.6 | 15.3-22.2 | pass |
| `recall` lexical + graph, p95 | ≤ 80 ms | 38.0-43.0 | 36.6-46.6 | pass |
| `recall` full (query embedded), p95 | ≤ 100 ms | 83.4-135.0 | 73.9-82.5 | **pass** |
| code index after a cold open | ≤ 1,000 ms | 672-1,549 | 175-268 (table: 969-1,338) | **pass** |

H16 moved within the VM's noise (its load average was 2-3 during these runs); C7c changed no
lexical code.

## Full recall: the bench measured a cold store

The C7b bench dropped the store's files from the OS page cache for the cold-index step and then ran
the "warm" recalls at once, so each recall's rerank read its 1,600 stored vectors from disk (25-50
ms). Read warm, the same 1,600 vectors take about 7 ms. The bench now reads the store's files once
(about 2 s for 2.8 GB) before the warm runs, which is the state of a store in use.

Tried and dropped: ranking the candidates from the codes alone before the exact read (an
asymmetric 1-bit estimate, to read fewer vectors). Its best recall@50 against exact cosine was
about 0.86, below the 0.95 gate.

## Cold code index: the table's pages are scattered

`memory_codes` is about 60 MB at 1M, but its pages were written in rid order among the other tables'
pages, so a full scan reads scattered pages of a 2.8 GB file: 0.98 s cold here. The same rows
copied into one contiguous file scan cold in 0.09 s. Parallel read-ahead and parallel range scans of
the table did not help.

So a store that closes (or checkpoints) writes each large space's codes to `codes-<space>.snap`
beside the store file; a load reads the file plus what changed since (storage §10.3, AM-ADR-129).
The resident index also lost its hash map from rid to slot (rids arrive sorted; a lookup is a binary
search), which took the warm build from about 900 ms (read and build) to 250-450 ms.

## Reproduce

```
cargo build --release -p agent-memory-bench
AGENT_MEMORY_MODEL_DIR=<abs path to granite> target/release/agent-memory-bench scale --reuse --out run.md
```

The first run after this change on an older store applies migration 0009 and writes the snapshot when
the bench closes the store before the cold step.
