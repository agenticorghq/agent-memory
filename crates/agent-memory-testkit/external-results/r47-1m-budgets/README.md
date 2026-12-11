# Round 47: recall at 1M memories with a 12k or 30k reader budget

Same machine and fixture as [C7c](../p2-c7c/README.md): a shared 4-vCPU VM with 15 GB of RAM, the
pinned 1M fixture (1M Simple English Wikipedia sentences with real embeddings, 100k entities), main
at faa7391 (round 47: `k = 200` reads the vector list 200 deep). Command:

    agent-memory-bench scale --budgets 1000:20,1000:50,12000:200,30000:200 \
        --rerank spikes/rerank/models/tinybert

Each budget row is 300 NQ questions through `Engine::handle`, rendered as text, on a fresh engine
(no query vector cached), warm store. "fast" is the TinyBERT-L2 cross-encoder reordering the top 20,
as the server runs it. Two runs: [run1.md](run1.md) (fresh build) and [run2.md](run2.md) (`--reuse`,
rows in the reverse order).

| call | cross-encoder | p50 ms (run 1 / 2) | p95 ms (run 1 / 2) | reply bytes |
| --- | --- | ---: | ---: | ---: |
| 1k tokens, k 20 (default) | none | 51.5 / 44.8 | 68.1 / 56.9 | 7,054 |
| 1k tokens, k 50 | none | 51.3 | 66.7 | 10,007 |
| 12k tokens, k 200 | none | 63.1 / 54.2 | 84.5 / 74.6 | 71,977 |
| 30k tokens, k 200 | none | 63.6 / 55.3 | 84.2 / 67.6 | 71,977 |
| 1k tokens, k 20 (default) | fast | 69.6 / 62.3 | 85.3 / 73.5 | 7,054 |
| 1k tokens, k 50 | fast | 67.1 | 81.9 | 10,007 |
| 12k tokens, k 200 | fast | 73.9 / 70.5 | 88.8 / 85.5 | 71,977 |
| 30k tokens, k 200 | fast | 93.2 / 74.0 | 164.6 / 88.7 | 71,977 |

- A `k = 200` call costs about 10 ms more than the default at p50 (the deeper vector list, fusion and
  the row fetch of about 180 more memories), and stays under the 100 ms p95 budget with the fast
  cross-encoder: 85-89 ms.
- Run 1's 30k row with the cross-encoder (p95 165 ms) did not repeat: run 2 measured 89 ms, and the
  12k row does the same work (the same 200 memories). The VM is shared.
- Here the 12k and 30k calls return the same 200 memories: these memories are one short sentence
  each (83 bytes median), so `k` binds before the token budget. With conversation turns the 30k call
  packs more text; packing is the "fuse and pack" step, 2-3 ms.
