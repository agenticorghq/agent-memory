# Round 49: a dated-event timeline in the reader context (no gain, not shipped)

Run on 2026-12-12 on the round-46 sample of 118 questions (`round46/qa_sample_ids.json`), with
the round-47 shipped ranking packed densely at 12k (`D3c:12000`, the same prompts as round 48).
Readers are Claude Haiku 5.5 sub-agents, 6 questions each, answering from the prompt file only.
Grading is a Claude Sonnet 5.5 grader with the official `evaluate_qa.py` templates. The OpenAI
GPT-4o judge could not be used: the OpenAI account had no credits left. This folder holds no
dataset text, only a label per question.

## The aid

`tools/lme_timeline.py` reads the user messages in the packed context and resolves every date
expression ("on July 17th", "2/5", "last Thursday", "two weeks ago", "in June", "last weekend")
to a calendar date from the message's session date. The mentions go after the history, oldest
first, with repeats on the same date merged:

    - 2023/07/17 (Mon): "I attended a charity golf tournament on July 17th, ..." (said 2023/11/29; mentioned 2 times)

Up to 30 lines, preferring the sentences that share the most words with the question. It adds
about 640 tokens to a 12k context. No LLM is involved, so the same thing could come out of
recall.

## Result

| condition | correct of 118 |
| --- | ---: |
| baseline (round-48 prompts) | 109 |
| with the timeline | 109 (5 fixed, 5 broken) |

Because a single run flips about 5 questions either way, the 10 questions that changed were run
3 more times under each condition (`repeats.json`):

| question | baseline, 4 runs | timeline, 4 runs | reworded timeline, 3 runs |
| --- | ---: | ---: | ---: |
| 2ce6a0f2 (art events in the past month) | 0 | 3 | 2 |
| 76d63226, 9aaed6a3, a3838d2b | 3, 3, 3 | 4, 4, 4 | 3, 3, 3 of 3 |
| d851d5ba (charity total) | 1 | 1 | 1 |
| 15745da0, 75832dbd, gpt4_21adecb5 | 4, 3, 4 | 3, 3, 3 | 3, 3, 3 of 3 |
| 73d42213 (clinic arrival time) | 4 | **0** | **0** |
| gpt4_ab202e7f (kitchen items fixed) | 3 | **0** | 1 |
| total | 28 / 40 | 25 / 40 | |

Three of the first run's "fixes" (76d63226, 9aaed6a3, a3838d2b) were baseline noise: the
baseline gets them right in 3 of 4 runs. Only one question is really fixed (2ce6a0f2, where the
timeline puts a February 10th exhibition in view). Two are broken every time. The reader treats
the list as the full record: it abstains when the answer isn't on the list (73d42213, where the
list shows that day's "back at the office around 1 PM" but not the arrival), and it counts only the
items that are listed (gpt4_ab202e7f, where the undated repairs are left out). Calling the list
"an index, not a summary; most events name no date and are not listed" did not change this. The
reworded runs are labelled by reading the answers, not by the grader.

## Conclusion

A partial structured digest next to the raw context anchors a small reader. It wins where the
digest holds the whole answer and loses where it doesn't, and the two roughly cancel. This is
the third memory-side aid with no gain, after relative session dates (round 48, gpt-5.4-mini 447
vs 443) and the reader notes of round 46. Nothing ships. The context already holds the evidence
for 99.5 % of the questions, and what is left is reader judgment (what counts as an event,
abstaining versus estimating).

Labels: `labels_118.jsonl` (baseline and timeline, per question), `repeats.json`.
