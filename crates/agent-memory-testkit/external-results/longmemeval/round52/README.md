# Round 52: answers from main with answer checking on (LongMemEval-S, 118 questions)

No paid run and no dataset text here. Runs of 2026-12-22 on the cloud VM (4 vCPU), main 2ae32c9, `verifier-v4.3-multilingual`
with `verify_on_read` on, the best cross-encoder, aside keys off, exact embedding weights: the settings of
[round 51](../round51/README.md). The 118 questions are those of round 46. Claude Sonnet sub-agents answered from the official
reader prompt (6 to 12 questions each, no dates computed for them), Haiku sub-agents graded with the official per-type prompts
without knowing which run an answer came from, and Sonnet graded everything a second time.

## Result

| recall | complete evidence, of 99 | correct of 118 (Haiku / Sonnet grader) |
| --- | ---: | ---: |
| large, `k` = 200, 12k tokens, first run | 98 | 113 / 114 (95.8 %) |
| large, the same prompts again | 98 | 115 / 115 (97.5 %) |
| **default `k` = 20, before** | **45** | **69 / 69 (58.5 %)** |
| **default `k` = 20, after the change below** | **92** | **111 / 110 (94.1 %)** |

**The default row was asked with 32,000 tokens allowed, not with the 1,000 that a caller gets who names no number.** With those a default recall gives 82 % on 150 other questions
([right answers](../../right-answers/README.md), 30 December).

- **A large recall is as good as in December** (114). 87 of the 118 prompts are the same to the byte.
- **A default recall was not measured before.** With the verifier on it returned a median of 2 memories, and 47 of its 49 misses
  lacked evidence: some of it for 33, all of it for 11, and 3 ask for something the assistant said, which user turns don't hold.
  Where all evidence was there, 43 of 45 were right.
- The two graders disagree on 2 of 472 answers.

By type, Haiku grader (large first and second run, default before and after): multi-session 29, 30, 11, 28 of 32; temporal 30, 30,
15, 29 of 31; knowledge update 18, 18, 13, 18 of 18; assistant 14, 14, 10, 14 of 14; user 15, 16, 15, 16 of 16; preference 7, 7, 5,
6 of 7.

## Noise

The two large runs read the same prompts and differ on 2 questions. 95 % intervals: 113 of 118 is 90.5 to 98.2 %, and 115 is 92.8 to
99.1 %. So 113, 114 and 115 are the same result, and so, within this sample, is 111. The step from 69 to 111 is not noise: 42
questions fixed, none broken.

## What the misses of a large recall have in common

Five questions were missed at least once. None is a failure of date math or of declining too much.

| question | what happened |
| --- | --- |
| 370a8ff4 | The label is wrong (known since round 46): the two dates are 11 weeks apart, not 15. |
| d851d5ba | Which items count: the evidence adds up to the labelled $3,750. The reader adds a fifth fundraiser that belongs to another user's filler session, and names $3,750 as the alternative. |
| gpt4_2f8be40d | The same, in 1 of 2 runs: a wedding from a filler session makes 4 instead of 3. |
| 1a8a66a6 | One of three evidence turns is outside the context: the second subscription is missing. The only miss of memory. |
| 8a137a7f | In 1 of 2 runs, and only for one grader: "Philips LED bulb" is in the answer, with the remark that nothing says it was a replacement. |

So 1 of 5 is recall's. For a real user, whose memory holds no other people's sessions, the two counts would be right.

After the change, 7 default recalls are missed: 3 of the above (1a8a66a6, 370a8ff4, gpt4_2f8be40d), and 6e984302, 75832dbd, ba358f49
and gpt4_ab202e7f, whose evidence ranks past 20. All four are right with a large recall.

## The change (AM-ADR-134)

The verifier reads each memory alone. It can tell that memory answers a question, but not that a third trip, the other date or the
other price is missing from what it picked. It now decides **whether** recall answers, and no longer **how much** it returns: the
memories that answer come first, and the other candidates in scope follow in rank order, up to `k` and `max_tokens`. When nothing
answers, recall still returns nothing. No threshold and no kind of question is involved.

| check | before | after |
| --- | ---: | ---: |
| 14 older persona sets, `verifier-v4.3-multilingual`, passed of 1,936 | 1,777 | 1,783 (6 fixed, 0 broken) |
| 14 older persona sets, `verifier-v4.3`, passed of 1,936 | 1,820 | 1,830 (10 fixed, 0 broken) |
| absent questions answered there, multilingual / English | 51 / 24 | 51 / 24 |
| [third blind set](../../../../../docs/plans/persona/v22-blind-3-results.md), scored once, multilingual / English, passed of 352 | 212 / 201 | 229 / 213 (none broken) |
| questions without an answer that were answered there, of 128 | 74 / 69 | 74 / 69 |
| tokens of a recall on the older persona sets, median / mean | 81 / 116 | 120 / 205 |
| time of a recall on them, median | 16.5 ms | 16.0 ms |
| complete evidence of LongMemEval at the default 1,000 tokens, of 99 | not run | 86 |

The persona sets pass a check when the right memories are among those returned, so returning more can only help there; the number to
watch is that no forbidden memory came back and no more absent questions are answered.

## Limits

- **A default recall costs more tokens**: on LongMemEval, whose memories are whole messages, a median of 965 of the 1,000 allowed,
  from 232. `max_tokens` and `k` cap it.
- The related memories are not verified, and nothing on the wire tells them apart; the ones that answer come first.
- For counts and sums `k` = 200 with 12,000 tokens stays the safest call.
- The readers are sub-agents of the current Sonnet, not the Sonnet 5.5 of December, and the graders are not the official GPT-4o. The
  numbers are for comparing our runs, not for a leaderboard. The last full run with the official grader is
  [round 48](../round48/README.md): 88.6 % with gpt-5.4-mini.
- The default runs were read at `max_tokens` = 32,000; at 1,000 only the evidence was counted. In 2 to 6 of the 118 recalls the verifier
  was late, and recall fell back to its unverified answer.

## Reproduce

Round 51's recipe with `--verifier <verifier-v4.3-multilingual>`, `--rerank-best <MiniLM-L6> --tune p1x5:rr=30`, and `--k 200`
or `--k 20`, `--only <the ids in ../round46/qa_sample_ids.json>`; prompts packed as `D3c:12000`. `labels_118.jsonl` has every grade.
