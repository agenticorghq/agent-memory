# 1M memories and 1M messages: several clients, a busy CPU, the multilingual checker (2026-12-23)

The [last run at this size](../v22-1m-messages/README.md) had one client, an idle machine and the English
`verifier-v4`. This one uses `verifier-v4.3-multilingual`, and adds 4 and 8 clients that each ask their next question
as soon as they have an answer. Before is `main` at 185aa3f. After has model passes that never wait for a paused
thread, and Recalls that wait for their turn (AM-ADR-135 and 136).

Shared VM with 4 vCPUs (Xeon @ 2.10 GHz, AVX-512, 15 GB). Times are p50 / p95 in ms.

    agent-memory-bench scale --reuse --latency-only --queries 100 --messages 1000000 --clients 4,8

## Other programs keep every core busy

One client, and one spinning process per core.

| | [Before](before-loaded.md) | [After](after-loaded.md) |
| --- | ---: | ---: |
| Recall, memories only | 64 / 84 | **44 / 80** |
| Recall with 1M messages | 80 / 112 | **50 / 85** |
| Recall with 1M messages and the answer check | 89 / 130 | **78 / 104** |
| Checks skipped for lack of time | 68 of 100 | **13 of 100** |

## Several clients

Nothing else runs. "Refused" calls answered `busy`, and their times are left out.

| | [Before](before.md) | [After](after.md) |
| --- | ---: | ---: |
| With messages, 1 client | 41 / 54 | 40 / 53 |
| 4 clients | 77 / 103 | 70 / 99 |
| 8 clients | 121 / 171, **6 of 95 refused** | 142 / 214, **none refused** |
| With messages and the answer check, 1 client | 54 / 72 | 57 / 73 |
| 4 clients | 82 / 119, 75 checks skipped | 83 / 112, 75 skipped |
| 8 clients | 115 / 162, 88 skipped, **6 refused** | 141 / 227, 93 skipped, **none refused** |

**Four clients already use the whole machine at this size**, so more clients make each other wait. Three Recalls of
one agent run at a time. The others now wait up to 1 s for their turn, where they were refused after 100 ms. The
time of 8 clients is longer because the calls that were refused are now among the answers.

**With 4 clients most answers go out unchecked**, before and after. The check needs 35 ms, and Recall has 99 ms in
all by default. An agent that should rather wait than get an unchecked answer can raise `recall.deadline_ms`:

| With messages and the answer check, `recall.deadline_ms = 250` | [After](after-deadline-250.md) | Checks skipped |
| --- | ---: | ---: |
| 1 client | 53 / 67 | 0 of 100 |
| 4 clients | 128 / 182 | 8 of 95 |
| 8 clients | 206 / 300 | 31 of 95 |

## Same answers

- The embeddings, the scores and the inner states that the models return are the same to the last bit, with and without AVX-512.
- The older persona sets, 14 sets of 176 checks each, `verifier-v4.3` and `verifier-v4.3-multilingual`, with
  and without the answer check: 7,744 checks, the same reply in each, text included.
- On this store 3 to 11 of 400 answers differ between two runs, also between two runs of the same
  build: mostly the order of two memories. The graph search uses the question's embedding only if it is ready in time.
  `recall.graph_waits_for_vector = true` makes it wait.

## Limits

- One run for each column, apart from the refusals (5 and 6 of 95 in two runs before, none in three after).
  100 questions a row, so a p95 can be off by 10 ms or more between runs.
- The store holds one agent. Several agents share the CPU in the same way, but not the three places for Recalls.
- No CPU with real AVX2 only, no ARM and no dedicated machine.
