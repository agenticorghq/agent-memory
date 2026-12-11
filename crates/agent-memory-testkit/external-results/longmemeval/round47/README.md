# Round 47: every evidence turn in a 12k context for 99.5 % of questions (LongMemEval-S, free metrics)

No paid run and no dataset text here. Runs of 2026-12-11 on the cloud VM (4 vCPU, 4 bench workers),
memory backend, real embedder, `k = 200`, `max_tokens = 32,000`, aside keys off (as in round 46, to
halve the run time; they are on in production). 419 retrieval-scored questions, both halves of the
adapter's split unless a column says otherwise. `results_best.md` (best cross-encoder, MiniLM-L6,
30 deep), `results_fast.md` (fast cross-encoder, TinyBERT-L2, 20 deep) and `results_first_build.md`
(the first build, below) are the bench's reports; `coverage.json` is `tools/lme_i1_eval.py` on every
ranking (all evidence turns inside the packed context, per packing, half and question type).

## The three changes

1. **Dense packing** (bench, `tools/lme_i1_pack.py` spec `D3c:CAP`). The reader context used to show
   each retrieved user turn with the assistant reply after it. Replies are long (median 1,662
   characters against 178 for a user turn), so about 87 % of the context was replies. Dense packing
   shows each retrieved user turn alone, grouped under one block per session, sessions in date
   order; the top 3 hits keep their reply (the top 10 when the question asks what the assistant
   said: "remind me", "you recommended", "our previous chat", which matches 54 of the 56
   single-session-assistant questions and none of the others). A turn that does not fit is skipped
   and the next one tried. This is what `recall` itself returns: one line per memory.
2. **A deep vector list for a deep call** (AM-ADR-131). A call of more than 50 memories gets
   min(`k`, 200) from V (the same 1,600 code candidates, so no more vector reads). Its first 50 fuse
   as before; a hit past 50 that L and G did not find joins with its own share; and the whole list is
   fused a second time at 0.67 of the vector weight.
3. **The time window on by default** (AM-ADR-132): a memory dated inside a window the question names
   ("four weeks ago", "last Saturday", "in May") gets up to twice its fused score.

## Evidence in the reader context (all evidence turns inside it)

| ranking | 10 rounds, 6k | 2 sessions + rounds, 12k | dense, 6k | dense, 12k | all evidence in top 10 |
| --- | ---: | ---: | ---: | ---: | ---: |
| round 46, best cross-encoder (`b30`) | 86.6 % | 92.6 % | 95.2 % | 98.1 % | 87.4 % |
| first build: 200-deep V inside the fusion, window | 85.0 | 91.4 | 94.5 | 99.5 | 85.9 |
| tail only, window (`p1`) | 86.6 | 93.1 | 95.5 | 99.5 | 87.4 |
| **tail, second share 0.67, window (shipped, `p1x5`)** | **86.9** | **93.3** | **96.4** | **99.5** | **87.4** |
| tail, second share 1.0, window (`p1x10`) | 86.6 | 93.1 | 96.4 | 99.5 | 87.1 |
| round 46, fast cross-encoder (`f20`) | 84.0 | 89.5 | 95.2 | 98.1 | 84.7 |
| tail, window, fast (`p1f`) | 83.5 | 89.5 | 95.7 | 99.5 | 84.5 |
| **shipped, fast (`p1fx5`)** | **85.0** | **90.7** | **96.4** | **99.5** | **85.9** |
| shipped without the window, fast (`p1fx5n`) | 84.7 | 90.2 | 96.2 | 99.3 | 85.4 |
| no cross-encoder, tail and window (`hybrid`) | 81.6 | 88.5 | 95.2 | 99.5 | 83.1 |

Shipped, best cross-encoder, by half: dense 6k fit 98.6 / confirm 94.3 (b30: 97.6 / 92.9), dense 12k
99.5 / 99.5 (98.6 / 97.6). By type, dense 6k → 12k: multi-session 94.2 → 98.3 (b30 91.7 → 96.7),
temporal 95.3 → 100.0 (94.5 → 97.6), preference 93.3 → 100.0 (90.0 → 96.7); the other types are at
100 in both. Dense 12k contexts average 12.1k tokens (6k: 6.1k).

What each change gives: dense packing alone takes the same ranking from 86.6 to 95.2 % at 6k and from
92.6 to 98.1 % at 12k. The deep list fills the end of a large recall: with the 50-deep lists a
200-memory call held only the union of the three lists, about 83 memories (77 to 88), so a 12k dense
context was not full (9.1k tokens on average); now it is, and 12k reaches 99.5 %. The second vector share moves more evidence into the
first 80 or so places (6k: 95.5 → 96.4 %, multi-session 91.7 → 94.2 %) without changing the top 10
the best cross-encoder orders. The window adds 0.2 points at both budgets (temporal 95.3 → 96.1 % at
6k with the fast cross-encoder).

With dense packing the two cross-encoders now give the same coverage at both budgets (96.4 % and
99.5 %): a deep recall no longer needs the best one to fill a context, only to order its top 10
(87.4 % against 85.9 % all evidence there).

Still missing at 12k: 2 multi-session questions whose last evidence turn ranks 126 and 166. At 6k, 15
questions: 8 multi-session counts or sums with an evidence turn ranked 30 to 166, 6 temporal and 2
preference questions with the one evidence turn ranked 29 to 128.

## Tried and dropped

- **The 200-deep list straight into the fusion** (the first build, `vd`/`p1` in
  `results_first_build.md`): 12k rose to 99.5 % but the deeper vector ranks reordered the head (all
  evidence in the top 10 87.4 → 85.9 % with the best cross-encoder) and 6k fell to 94.5 %. Replaced by
  the tail and the second share.
- From the offline prototype (Python over the spike's embeddings, which reproduces `b30` exactly): a
  pseudo-relevance feedback query and a fast-100 → best-30 cascade gave nothing once the deep list and
  the window were in; sentence keys (a vector per sentence, a memory scored by its best sentence)
  raised vector-only all evidence @10 from 72.1 to 83.1 % but the final 12k context only from 99.5 to
  99.8 % and 6k not at all, for about 2.4 vectors per memory. Aside keys (round 31, on in production)
  cover part of the same ground and were off in these runs; sentence keys wait for a run with them on.

## Reader check (Sonnet 5.5, Haiku grader, the 118-question sample of round 46)

The same `b30` ranking, packed densely instead of 2 sessions + rounds: **12k 113 of 118, the same as
the round-46 baseline** (2 fixed, 2 broken); 6k 110 of 118. Both 12k breaks are an over-count: the
fuller context also holds a turn from another LongMemEval user's filler session (ranked 32 and 58)
that the rounds packing happened to leave out, and the reader counted it. For a real user both answers would be right.

The shipped ranking, same reader and grader:

| context | correct of 118 | against round 46 (rounds, 12k: 113) |
| --- | ---: | --- |
| **dense 12k, best cross-encoder** | **114 (96.6 %)** | 3 fixed, the 2 filler over-counts above broken; +1 and none broken against the `b30` dense 12k |
| dense 6k, best cross-encoder | 109 | 1 broken against the `b30` dense 6k (a multi-session count), none fixed |
| dense 6k, fast cross-encoder | 110 | the same answers as the `b30` dense 6k |

Of the 4 left at 12k, one is the label error of round 46 (370a8ff4), so 114 of the 117 answerable.
At 6k the reader stays 3 to 4 answers below 12k whatever the ranking; one preference question
(75832dbd) fails at 6k in every run and never at 12k. So 12k is the budget to use, and at 6k the fast
cross-encoder loses nothing.

## Latency

On the bench (small stores, 4 workers on 4 shared vCPUs), the fused list without a cross-encoder took
7 to 8 ms p50 and the fast path about 90 ms p50 in every condition: the deep list and the window cost
nothing measurable. At 1M memories the deep call reads the same 1,600 code candidates as a 50-deep
one and fetches about 150 more rows; it is timed in the 1M run of the 12k and 30k calls.

## Reproduce

The round-28 recipe with `--k 200 --max-tokens 32000 --no-aside-keys`, `--rerank <TinyBERT-L2>
--rerank-best <MiniLM-L6> --tune p1:rr=30 --tune p1x5:rr=30,vx=0.67 --tune p1x10:rr=30,vx=1` (best)
and `--rerank <TinyBERT-L2> --tune f20:rr=20,tw=0,vd=0,vx=0 --tune p1fx5:rr=20 ...` (fast; `b30` is
`rr=30,tw=0,vd=0,vx=0` with both models; the round-47 defaults are `tw=1,vd=200,vx=0.67`), then
`lme_i1_eval.py ... --budget 10:6000 --budget S2f:12000 --budget D3c:6000 --budget D3c:12000
<name>=<rankings_<name>_turn.jsonl> ...` with the split from `../round46` (`results.json`,
`calibration.split`). Reader prompts: `lme_i1_batches.py --cond name=<ranking>:D3c:12000`.
