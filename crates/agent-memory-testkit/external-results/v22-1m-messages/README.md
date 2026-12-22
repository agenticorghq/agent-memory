# Recall at 1M memories, now with 1M captured messages (after v2.2)

The 1M benchmark was last run before v2.1 ([round 47](../r47-1m-budgets/README.md)). It timed memories
alone. An agent that has saved a million memories has also stored the conversations, and `recall` searches
those too. That part had never been measured at this size, and it took about 1 s.

Shared 4-vCPU VM (Xeon @ 2.10 GHz, 16 GB). Before is `main` at a942c1e with the new benchmark code. Two runs
of each, in turn, with nothing else running: [before 1](main1.md), [before 2](main2.md), [after 1](after1.md),
[after 2](after2.md). The store was built by [this run](build.md). Times are p50 / p95 in ms.

    agent-memory-bench scale --reuse --latency-only --queries 100 --messages 1000000

| | Before (run 1, run 2) | After (run 1, run 2) | Goal (p95) |
| --- | ---: | ---: | ---: |
| Recall, memories only, no embedding | 28 / 42, 28 / 41 | **18 / 25, 17 / 24** | 80 |
| Recall, memories only | 44 / 58, 43 / 58 | **29 / 40, 28 / 35** | 100 |
| Recall with 1M messages | 881 / 1,140, 849 / 1,043 | **41 / 54, 39 / 48** | 100 |
| Recall with 1M messages and the answer check | 866 / 1,086, 860 / 1,088 | **65 / 85, 62 / 81** | 100 |
| Questions whose check was skipped for lack of time | 100 of 100 | **0 of 100** | |
| Word search, real questions | 27 / 41, 26 / 40 | **19 / 29, 18 / 26** | 70 |
| Word search, common words only | 14 / 17, 14 / 18 | 14 / 18, 14 / 17 | 25 |
| `Remember`, to its acknowledgement | 0.4 / 0.6, 0.4 / 0.6 | 0.4 / 0.7, 0.4 / 0.6 | |
| Background work of one memory | 78 / 130, 70 / 105 | 63 / 104, 58 / 92 | |
| `Capture` of 4 messages | 0.4 / 1.1, 0.4 / 0.8 | 0.3 / 1.0, 0.3 / 0.8 | |
| Code index after a cold open | 188, 185 | 190, 194 | 1,000 |
| First answer of a new process, cold / warm page cache | 2,230 / 687, 1,654 / 683 | **679 / 280, 598 / 275** | |

A process that has answered 100 questions holds 241 to 289 MiB, 284 to 327 at its peak. Both builds give
either end of that range: it depends on how the allocator grows the 48 MB code index. No verifier is
loaded in that process.

## What was slow

- **The search of captured messages** joined every match of every query word, "the" and "is" included, with
  its message and episode. It now ranks by the rarest words, scores the common ones on those candidates,
  and reads only the candidates' rows.
- **BM25 itself**: FTS5 looks up the length of every matching row, 90 % of a word search. The store now
  reads lengths only for rows that can still enter the answer (`ranked.rs`). The result is FTS5's, to the
  last bit.
- **The scan of the code index** ran on one thread. Above 65,536 codes it now uses up to 4.

## Same answers

- Two builds on one 1M store: all 200 answers of the two memory-only rows are the same.
- The older persona sets, 14 sets of 176 checks, `verifier-v4` and `verifier-v4.1-multilingual`, with and without the
  answer check: 9,856 checks, the same reply in each, text included.
- Message search does change on a large store, because common words no longer find candidates on their own. On 100,000 NQ
  passages stored as messages (`s3-real --part messages`, 3,452 questions) NDCG@10 is 0.4893, from 0.4887,
  and the time 6.9 / 10.8 ms, from 117.5 / 195.0. Below 5,000 matching messages nothing changes.

## How this run differs from the older ones

- **The embeddings are INT8**, today's default. The older runs had exact ones. The binary codes find as many of the
  50 nearest vectors as then: 97.8 % for sentences and 96.9 % for questions (97.7 and 96.9 %).
- 100 questions per row, from 300.
- The memory-only rows leave messages and the answer check out, so they measure what the older runs did. Those
  took 44 / 55 ms on a similar VM, so v2.1 and v2.2 did not slow this part down.
- The rows with messages are new. The messages are the same sentences, ten to a conversation. Questions
  end with "?" there: without it, the engine takes a keyword query for a label and does not check it.
- New: saving, on a copy of the store, and a new process's start and memory.
- `verifier-v4` was used. `verifier-v4.1-multilingual` is slower and was not timed at this size.
- Larger reader budgets, with messages but without the answer check: 71 ms p95 for 12,000 tokens and 57 for 30,000
  (75 to 85 and 68 to 84 in round 47, with 300 questions and no messages).
- Not measured: details, several clients at once, a dedicated machine.
