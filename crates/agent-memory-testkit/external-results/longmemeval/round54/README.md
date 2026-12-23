# Round 54: what the cross-encoders still add (LongMemEval-S and persona sets, free metrics)

No paid run and no dataset text here. Runs of 2026-12-23 on the cloud VM (4 vCPU), main e76ae88, `verifier-v5-multilingual`.

Since [round 28](../round28/README.md) a server with default settings has downloaded two cross-encoders from Hugging Face and let one of them reorder the
first 20 or 30 search results. Both were trained on [MS MARCO](https://microsoft.github.io/msmarco/), "intended for non-commercial research purposes
only". This round asks what they are still worth, now that recall has the verifier, the deep vector list and the time window. The answer decided
AM-ADR-137: they are gone.

`fast` is ms-marco-TinyBERT-L2-v2, which every recall without its own deadline used. `best` is ms-marco-MiniLM-L6-v2, for calls with a `deadline_ms`
of 500 or more.

## Result

| | none | fast | best |
| --- | ---: | ---: | ---: |
| 14 older persona sets, verifier on: passed of 1,936 | **1,805** | 1,802 | 1,804 |
| the same: questions without an answer that were answered | **31** | 32 | 32 |
| 14 older persona sets, verifier off: passed of 1,936 | **1,626** | 1,620 | |
| LongMemEval, `k` = 200: the memories returned | the same | the same | |
| LongMemEval, `k` = 200: all evidence among the first 10, of 419 questions | 81.1 % | 85.9 % | 87.4 % (round 51) |
| LongMemEval, default recall (`k` = 20, 1,000 tokens, verifier on): all evidence returned | 80.7 % | **83.1 %** | not run |
| the same: turn NDCG@10 | 0.741 | **0.770** | not run |
| time of a recall, 30 short memories, verifier on / off, p50 | **27 / 10 ms** | 37 / 21 ms | |
| memory of the server (both loaded) | | + 135 MB | |

- **On memories as agents write them, short and one fact each, they add nothing.** The persona sets are such memories.
- **On whole chat messages the fast one helps a little.** 17 more questions get all their evidence into a default recall and 7 fewer do, 10 of 419 in
  sum (a sign test gives p = 0.06). Several sessions gain most (NDCG@10 0.651 to 0.721). Questions about preferences lose (0.622 to 0.531), as in round 28.
- **A large recall does not change.** They only reorder the first 20 or 30, and a reader sees 200. So the 113 to 115 right answers of 118 of
  [round 52](../round52/README.md), read from 200 memories, don't depend on them.
- Questions in another language than the memory gave the same counts in all three runs, but those tests hold too few memories to reorder.

## Could something else do the ordering?

Tried on the first 20 results of the same 419 questions, all evidence among the first 10:

| Order | first 5 | first 10 | NDCG@10 | preference questions |
| --- | ---: | ---: | ---: | ---: |
| as fused | 67.8 % | 81.1 % | 0.710 | 0.590 |
| fast cross-encoder | 74.0 | 85.9 | 0.794 | 0.534 |
| `verifier-v5` scores alone | 72.6 | 84.2 | 0.788 | 0.474 |
| **`verifier-v5` scores and the fused order, half each** | **75.9** | **85.7** | **0.797** | **0.607** |
| `verifier-v5-multilingual`, half each | 74.0 | 84.5 | 0.781 | 0.602 |
| share of the question's words in the memory, half as much as the fused order | 69.9 | 83.5 | 0.729 | 0.602 |

(NDCG here counts evidence turns only, so it is lower than the engine's report above.)

**Our own verifier can do it as well**, with clean data. It is not built in: it reads 6 memories per recall today, and 14 more take longer than the
cross-encoder did, for a gain that only whole messages show. If recall ever needs it, this is where to start, and a smaller number of candidates
or a test for long memories would keep the cost down. The share of words costs nothing and gives half the gain, but it was tried
on this data only.

## Limits

- No reader answered questions from the default recalls, so 80.7 against 83.1 % says how often all evidence is there, not how often an answer is right.
- A caller that passed a `deadline_ms` of 500 or more got the `best` one and loses more: all evidence is among the first 10 for 81.1 % of the questions, from
  87.4 %. Its small recalls were not measured here. Asking for more memories (`k`) brings the evidence back.
- Aside keys are off here, as in rounds 46 to 52. A server has them on, and they help most without a cross-encoder (round 31).

## Reproduce

With the code of e76ae88, which still has the options: round 51's recipe with `--verifier <verifier-v5-multilingual> --rerank <TinyBERT-L2>
--tune off:rr=0 --tune fast:rr=20`, once with `--k 200` and once with `--k 20 --max-tokens 1000`.
