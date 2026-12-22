# Recall at 1M memories, now with 1M captured messages (after v2.2)

The 1M benchmark was last run before v2.1 ([round 47](../r47-1m-budgets/README.md)). It timed memories
alone. An agent that has saved a million memories has also stored the conversations, and `recall` searches
those too. That part had never been measured at this size, and it took about 1 s.

Shared 4-vCPU VM (Xeon @ 2.10 GHz, 16 GB). Before is `main` at a942c1e with the new benchmark code. Two runs
of each, in turn, with nothing else running: [before 1](main1.md), [before 2](main2.md), [after 1](after1.md),
[after 2](after2.md). Times are p50 / p95 in ms.

    agent-memory-bench scale --latency-only --queries 100 --messages 1000000

| | Before (run 1, run 2) | After (run 1, run 2) | Goal (p95) |
| --- | ---: | ---: | ---: |
| Recall, memories only, no embedding | 28 / 45, 28 / 44 | **19 / 25, 18 / 25** | 80 |
| Recall, memories only | 44 / 64, 43 / 58 | **31 / 39, 30 / 37** | 100 |
| Recall with 1M messages | 922 / 1,335, 852 / 1,050 | **43 / 55, 39 / 48** | 100 |
| Recall with 1M messages and the answer check | 865 / 1,082, 870 / 1,071 | **69 / 96, 60 / 78** | 100 |
| Questions whose check was skipped for lack of time | 100 of 100 | **0 of 100** | |
| Word search, real questions | 33 / 59, 27 / 41 | **20 / 30, 19 / 27** | 70 |
| Word search, common words only | 14 / 18, 13 / 17 | 14 / 23, 14 / 18 | 25 |
| `Remember`, to its acknowledgement | 0.4 / 0.6, 0.4 / 0.7 | 0.4 / 0.7, 0.4 / 0.6 | |
| Background work of one memory | 75 / 115, 88 / 125 | 71 / 116, 61 / 93 | |
| `Capture` of 4 messages | 0.3 / 1.7, 0.3 / 1.8 | 0.5 / 1.1, 0.3 / 1.4 | |
| Code index after a cold open | 192, 194 | 220, 208 | 1,000 |
| First answer of a new process, cold / warm page cache | 1,728 / 683, 1,217 / 679 | **732 / 267, 609 / 260** | |

A process that has answered 100 questions holds 242 to 289 MiB, 284 to 327 at its peak. Both builds give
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

- **Stand-in vectors.** The memories' vectors are random mixtures of real ones, not embeddings of the
  sentences, so recall@50 is not reported and the graph and vector lists are less related to the question than
  in real use. The texts, the entities, the query embeddings and all sizes are real.
- The memory-only rows leave messages and the answer check out, so they measure what the older runs did. Those
  took 44 / 55 ms on a similar VM, so v2.1 and v2.2 did not slow this part down.
- The rows with messages are new. The messages are the same sentences, ten to a conversation. Questions
  end with "?" there: without it, the engine takes a keyword query for a label and does not check it.
- New: saving, on a copy of the store, and a new process's start and memory.
- `verifier-v4` was used. `verifier-v4.1-multilingual` is slower and was not timed at this size.
- Not measured: details, several clients at once, a dedicated machine.
