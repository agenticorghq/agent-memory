# Right answers on LongMemEval, BEAM and Memora, next to what others publish

[The page on BEAM and Memora](../beam-and-memora/README.md) says how much of what an answer needs comes back from memory. Other platforms publish how many **answers are right**,
after a language model has read what memory returned. This page measures that for our `main` of 30 December 2026 (`3342611`) with the published models, as close to the setups of others as is possible without a paid run.

**In short**

- **With a large recall we are level with the best published results on LongMemEval:** 97 % right when our test program arranges it as the test does, with dates and with the assistant's replies (best published: 90 to 97). 93 % come from what memory held, and the rest from replies that the program adds. On BEAM it is 72 and 70 of 100
  (the two numbers are two graders). On ten of the 20 chats the same reader also got the whole chat: 73 and 72, against 71 and 69 with memory. On Memora 59 and 57 (the best measured there: 50, with an older reader).
- **What an agent gets that asks for nothing in particular is not:** 77 and 77 % on LongMemEval, 58 and 56 on BEAM, 46 and 46 on Memora. A large recall gives 11 to 14 points more on each of the three tests. The answers are in memory, but not in the 1,000 tokens that come back.
- **[Since then](#since-then-the-day-in-the-text-and-a-second-recall) an agent is told when to ask once more, and gets most of that:** 88 and 89 % on LongMemEval, 75 and 73 on the chats 1 to 10 of BEAM (a large recall: 73 and 73 there), 58 and 61 on Memora, for less text than a large recall. The default is as long and as fast as before.
- **[With the real tool](#with-the-real-tool-does-an-agent-ask-again-on-its-own) agents ask again by themselves, and with the new description they pay 30 to 40 % less** for as many right answers: on questions that weren't used to choose the words 4,500 instead of 6,300 tokens on BEAM and 13,100 instead of 21,400 on Memora. This page said "less than half" at first, from the questions with which the words were chosen.
- **[Where BEAM loses its points](#where-real-agents-lose-points-on-beam):** real agents get 73 of 100. At most about 8 of the 27 that are missing are memory's. About half are errors or arbitrary choices of the test, and three ideas for the rest gave no gain that can be told from chance.
- **Corrected on 30 December:** this page said that a memory doesn't say when it was told, and gave 71 and 70 % for the default on LongMemEval. That holds for facts, preferences and lessons. But the messages of LongMemEval are saved as events, and the text of a recall always had the day of an event in front. Our script had left it out. Now every memory has it.
- **On BEAM four makers publish more than we get** (73 to 92), with other readers and graders. Nobody has measured all of us in one setup, so an order of the best can't be given.
- What comes next is [ranked below](#what-is-left-in-the-order-in-which-a-long-lived-agent-would-notice-it).

No text of BEAM or LongMemEval is on this page, in the scripts or in the tables of grades, and nothing was trained on any of the three tests.

## Since then: the day in the text, and a second recall

Two changes, measured with the same questions, readers and graders, and all grades of a test given in one mixture. Two numbers are the two graders again, Haiku and Sonnet.

| Test | Default, text of `3342611` | Default, new text | **New text, and the agent may ask once more** | Large (200 memories, 32,000 tokens) |
| --- | ---: | ---: | ---: | ---: |
| LongMemEval, 150 questions | 77.3, 77.3 | 76.7, 76.0 | **88.0, 88.7** | 91.3, 90.7 |
| BEAM 100K, chats 1 to 10, 200 questions | 60.8, 58.2 | 59.6, 58.9 | **75.4, 72.6** | 72.7, 73.0 |
| Memora weekly, 150 questions | 46.6, 45.4 | 45.0, 45.1 | **57.9, 60.6** | 58.2, 59.0 |
| Tokens per question, on the three tests | 766, 758, 777 | 755, 751, 773 | 1,790, 3,450, 5,340 on average | 13,600, 8,500, 7,500 |
| Questions for which the agent asked again | | | 58 of 150, 136 of 200, 145 of 150 | |

**The day in front of every memory.** `- m-1a2b3c4d5e Mar 11: Walked 6,200 steps today.` It takes 2 tokens, or 4 when it is not of the present year. (Since [round 79](../../../../docs/REVIEW.md#round-79-2026-12-30-the-year-of-a-day-and-no-hint-of-a-forgotten-person) all days of a reply have their year as soon as something that was found is not of the present year. On BEAM, Memora and in the test over years that changed no count.) Before, an event had the day and the distance to today, a relation "since", and a fact, a preference or a lesson nothing. An excerpt of a conversation has the short day too, and no longer the 8
tokens that told how to read on. On these three tests the same 1,000 tokens hold about as many memories as before. An agent whose memory holds only plain facts pays 2 to 4 tokens more for each of them. **The day made no difference in right answers that can be measured,** neither for better nor for worse: between 1.6 points less and 0.7 more. On LongMemEval the day was there all along, and on BEAM and Memora our earlier trial had shown a gain
only for a large recall. We take it because "Walked 6,200 steps today" is of no use without a day, and because it costs next to nothing.

**A second recall when the first isn't enough.** The description of the tool told agents to ask for up to 200 memories and 12,000 tokens "to count, add up or order events". For this measurement it said `k` 100 and `max_tokens` 6,000, also when what came back is not enough. (The final words say 60 and 3,000, and 100 and 6,000 only to count or add up, [see below](#with-the-real-tool-does-an-agent-ask-again-on-its-own).) The readers saw the text of the first recall and this description, and could ask once more or answer.

- The gain over the default is 11.3 and 12.7 points on LongMemEval, 13 to 16 on BEAM and Memora. To a large recall for every question 2 to 3 points are left on LongMemEval, and none on the other two.
- **These readers judge well when to ask.** (Agents with the real tool ask for nearly every question, [see below](#with-the-real-tool-does-an-agent-ask-again-on-its-own).) The 92 questions of LongMemEval that they answered at once were right in 99 % of the cases, and the 64 of BEAM (85 and 83) would have gained nothing or 2 points from a large recall. On Memora they ask nearly always, since its questions want lists and sums.
- 100 memories and 6,000 tokens bring 85 % of what the answers need on BEAM and 88 on Memora (the default 58 and 67, 60 memories and 3,000 tokens 77 and 84), and do as well as 200 and 12,000: 2.2 and 0.3 points more on BEAM, 0.7 less and 0.3 more on Memora, nothing of which can be told from chance, for 3,977 instead of 6,002 tokens and 4,721 instead of 7,769.
- **What doesn't help: a larger `k` alone.** With 50 instead of 20 memories the same 1,000 tokens hold the same. A default of 2,000 tokens brings 10 points more of what the answers need on BEAM and 9 on Memora, but every question pays for it, also those whose answer is there already.
- **It may cost something on questions that memory can't answer.** The second recall skips the answer check, so it says `NOT CHECKED` and returns everything that is related. Of 20 such BEAM questions 19 were asked again, and the answers scored 77.5 and 75, from 82.5 with the default, and 87.5 with a large recall. That is one or two questions of 20, so it can be chance and it can be a
  loss. The 9 on LongMemEval stay right. The instructions that agents get over MCP now say: nothing judges the second one, so if none of it says the answer, you don't know. That sentence came after this measurement.
- **Time:** it takes about a quarter of the time of a default recall on BEAM and half on Memora, since nothing is checked. The default takes as long as before: at 1M memories 60 and 83 ms (p50 and p95) with the answer check, from 58 and 80, with 4 clients at once 135 and 190, from 132 and 187, and 125 to 130 ms of processor time, from 121 to 127 (means of three rounds each; single rounds differ by more than that). All of it is within [the goals](../../../../docs/plans/v2.2-running-cost.md#goals). The answer check decides the same as before for all 550 questions of
  BEAM and Memora, and [the test over years](../../../../docs/plans/years-of-use.md) gives the same answers one for one.
- What an agent said itself on LongMemEval is still missing (18 and 24 % of 17), since the test program saves only the messages of the user.

**Limits.** The readers were told in their instructions that they may ask once more, and what it costs. Another model or a busy agent may ask less often. They read the description of the tool over MCP. The shorter text for the command line was not measured. For BEAM and Memora the description had "To count, add up or order events", and for LongMemEval "To count, list, add up or order things". On LongMemEval these two gave the same (87, 87 and 88, 89). The final words were only read [with the real tool](#with-the-real-tool-does-an-agent-ask-again-on-its-own), and not on LongMemEval. The answers on BEAM and
Memora were read when excerpts still had the full date. The large recall of LongMemEval has the day in front of each memory and all of its text, and the text of a recall cuts a memory after 400 bytes. All grades are in [`asked-again.tsv`](asked-again.tsv). "First trial" there is the second recall with 200 memories and 12,000 tokens on BEAM and Memora, and the one with the older words on LongMemEval.
The large recalls are the answers of the tables below, graded again: 91.3 and 90.7 on LongMemEval here and 92.7 there differ by three questions.

### What the answers say about outdated facts

Memora takes points away for outdated facts in an answer, and most of its questions ask only whether the answer mentions them: "Already done: call the bank" or "I left out the head of purchasing, as you asked" count as well. We read all that a grader had marked in the runs "default, new text" and "may ask once more". The 150 questions have 256 such checks:

| | Default | May ask once more |
| --- | ---: | ---: |
| Marked by a grader (by both) | 114 (102) | 171 (144) |
| ... told as if they still held | 32 (30 to 36) | 25 (21 to 30) |
| **Score, as Memora counts** (Haiku, Sonnet as grader) | **45.0, 45.1** | **57.9, 60.6** |
| Our own reading: only facts told as if they held cost points | 53 to 54, 53 to 54 | 73 to 74, 73 to 75 |

So a second recall brings more mentions of outdated facts, and we found no more that are told as if they held. After it that is about 1 in 10 checks, and 1 in 6 for likes. **The score as Memora counts stays our result.** The last row is our own reading. It can't be compared with anybody else's number, since others would gain from such a count as well.

Two readers did this, the second one without knowing the labels of the first or what we expected. On 14 of the 246 facts that both read, the second one found that the answer says both. These, and one of the 39 that only the second one read, make the ranges. [How it was read, and which part comes from our own graders](../../../../docs/plans/v2.2-what-was-told-together.md#most-outdated-facts-in-the-answers-are-named-as-outdated) is on another page. The labels are in [`outdated-told.tsv`](outdated-told.tsv). The answers with a large recall weren't counted in this way.

### With the real tool: does an agent ask again on its own?

The readers above knew from their instructions that they may ask once more. So other agents (Claude Sonnet 5.6) got a real server with the kept memories, its tools over MCP and the instructions that the server sends, and the requests. Their task said only that they have to get the memories with their tools. They wrote their own questions to memory. Each wording of the tool was read by 14 fresh agents,
with 12 or 13 questions each: half of the questions of the table above, 100 of BEAM and 75 of Memora.

| What the tool says | BEAM, right | Tokens for each question | Memora, right | Tokens for each question |
| --- | ---: | ---: | ---: | ---: |
| `main` before this change (`627e9dd`): 200 memories and 12,000 tokens to count, add up or order | 77.9, 78.4 | 9,712 | 78.2, 79.0 | 37,536 |
| Start small. If that is not enough, or to count or list, 100 and 6,000 | 76.1, 75.2 | 5,295 | 79.1, 82.2 | 28,708 |
| Start small. If that is not enough, or to count or list, 60 and 3,000 | 78.1, 75.8 | 4,884 | 74.0, 74.9 | 14,809 |
| **Final: start small. If that is not enough, or to list, 60 and 3,000. Only to count or add up 100 and 6,000** | **77.9, 77.2** | **4,612** | **80.3, 80.0** | **16,250** |

- **The final words give as many right answers as before for fewer tokens.** Less than half in this table, but these are the questions with which the words were chosen: [on others it is 30 to 40 % less](#the-same-on-new-questions-one-for-each-agent-and-chat). The differences to `main` are 0.1 and -1.2 points on BEAM (-5.6 to 4.2) and 2.1 and 1.0 on Memora (-5.8 to 8.7), so a loss of about 6 points can't be excluded on either. The tokens are the mean, and a few questions with many calls weigh much. The median goes from 5,288 to 3,627 on BEAM and from 29,303 to 10,947 on Memora.
- **A small second recall for everything is the cheapest, but seems to lose sums.** On the 25 Memora questions that need one it gets 81 of 100 points, and the other three wordings 93 to 96. That is three or four questions and may be chance, but it is the reason why counting keeps its 6,000 tokens.
- **Nearly every question of these tests pays for a second recall.** With the final words agents asked for more than 50 memories for 98 of 100 questions on BEAM and all 75 on Memora, for 36 and 51 of them at once, without the small recall that says whether memory answers (`main`: 93 and 75, at once 85 and 75). So a real agent doesn't judge as well as our readers when it needs more. An agent that mostly needs single
  facts should pay less, but we didn't measure that.
- **On Memora real agents ask for each thing by itself** (breakfast, lunch, groceries): 6.5 recalls for one question with the final words, 9.5 on `main`. So sums come out right that a single recall misses, and with the first words of this change they were 10.3 (2.7 to 18.4) and 9.5 points (1.6 to 18.0) better than our readers on the same questions.
- **How the hint reaches an agent:** over MCP it stands in the description of `k`, which every client shows to its model, and in the instructions that the server sends at the start, which some clients leave out. Our agents read both, so the description alone is not measured. On the command line it stands in the primer, in `help recall` and in the skill, and that wasn't measured either. The text of a recall doesn't have it, since agents follow it without.
- **Limits:** the final words were written after the third line had been graded, and measured on the same questions, so "80 and 80" may be a bit too kind. The saving in tokens is far larger than chance (95 % interval: 3,100 to 7,600 on BEAM, 14,700 to 28,500 on Memora). One model and one run for each wording. `main` is the whole version before this change, not only its words. The three new wordings of the table were read with the same server program: a wrapper put the words into its description before the agent saw it. Each agent learned from its first requests what a call brings. The servers ran with today's clock and memories of 2024 and 2025, so every line had its year, and agents sometimes gave an earlier date with `as_of` (with the final words in 7 of 690 recalls).
- We tried a fourth wording, this change's first one, with 100 and 6,000 tokens and nothing about starting small: 7,009 and 24,532 tokens. It was graded in an earlier mixture, with our readers and the second line of the table: 77.9 and 77.4 on BEAM (readers 79.2 and 77.3, second line 75.3 and 75.5) and 74.2 and 67.9 on Memora (63.9 and 58.4, 80.3 and 73.0). The second line shows how much the same answers move when they are graded again: up to 9 points with one grader on Memora. Compare only inside one mixture.

**Does the unchecked second recall make agents answer what memory doesn't know?** We had planned a sign in it that nothing answers. Real agents with the final words got all 40 BEAM questions that memory can't answer, mixed with 40 that it can. They took a large recall for 38 of the 40, and scored 75.0 and 82.5. Our readers of the small, checked recall alone had
83.8 and 81.3 on the same 40, and a reader of the whole chat 72.5 and 80.0 on 20 of them. We see no clear loss: 8.8 points less with one grader (21 less to 2.5 more) and 1.3 more with the other (9 less to 11 more). A loss of 10 points or more can't be excluded. We left the sign out, since nothing shows that it is needed. On 10 of these questions the same words had got 100 and 95 in the run above (`main` 85 and 85), and 75 and 85 now, so one run says little. The 12 answers that lost points tell something close to the question, as far as we can see from what they say, and most of them also say that the thing asked for, or more about it, isn't recorded. These 40 answers were graded in a mixture of their
own, so differences of a few points say nothing. The grades are in [`real-tool-unanswerable.tsv`](real-tool-unanswerable.tsv).

All grades, calls and tokens are in [`real-tool.tsv`](real-tool.tsv). The columns are `main`, `first` (the first words of this change), `small`, `3000` and `final`. `live.py` next to the script starts the servers, passes the calls on and counts them, and [these are the instructions](../../../../tools/public-tests/answers/reader-live.md) of the agents.

### The same on new questions, one for each agent and chat

In the table above up to two questions of the same chat or person went to one agent, on both sides alike. Later we saw that an agent then sometimes uses what it read for the first one, which can make a change look better than it is ([below](#where-real-agents-lose-points-on-beam)). So we asked the 175 questions of chats 1 to 10 and of Memora that this comparison hadn't used,
with at most one question of a store for each agent. `main` before the change is `627e9dd`, and now is `b8ab6430`:

| | BEAM, right | Tokens (median) | Recalls | Memora, right | Tokens (median) | Recalls |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| before | 76.6, 75.1 | 6,341 (4,840) | 2.1 | 72.2, 67.2 | 21,374 (14,014) | 7.2 |
| now | 77.0, 74.4 | 4,489 (3,258) | 2.0 | 71.1, 69.4 | 13,067 (8,770) | 5.0 |
| now, of before | | **71 %** (63 to 79) | | | **61 %** (45 to 84) | |

- **As many right answers:** +0.4 and -0.7 on BEAM (from 4.4 lower to 4.5 higher), -1.1 and +2.3 on Memora (from 7.0 lower to 8.1 higher).
- **It costs 30 to 40 % less, not less than half.** The reuse didn't make the difference: with only the first question of each store the table above still gives 45 and 39 %. The words had been chosen with those questions, and the few very long ones among them weigh much. Over both halves together it is 57 % on BEAM (49 to 66) and 50 % on Memora (41 to 61).

`tasks` now deals at most one question of a chat or person to one reader. The grades and calls are in [`one-question.tsv`](one-question.tsv).

The rest of this page is as measured before, at `3342611`, but for [where BEAM loses its points](#where-real-agents-lose-points-on-beam).

## Results

| Test | Questions | Default recall | Large recall | Large, with the day before each memory | The same reader with everything |
| --- | ---: | ---: | ---: | ---: | ---: |
| LongMemEval-S, right answers | 150 of 500 | 77.3, 77.3 (70 to 83). Without the day: 70.7, 70.0 | not read. Without the day: 82.0, 80.0 (73 to 87) | **92.7, 92.7** (87 to 96) | not run |
| BEAM 100K, mean grade | 400, all of this length | 58.4, 56.4 (52 to 62) | **72.2, 69.9** (66 to 75) | 72.4, 70.7 (67 to 76) | 72.7, 72.1 on 200 of them. Large recall on the same 200: 70.5, 68.5 |
| Memora weekly, FAMA | 150, all of the week | 46.4, 45.6 | 58.9, 57.1 | **60.7, 61.3** | not run |

Two numbers are the two graders, Claude Haiku 5.5 and then Claude Sonnet 5.6. Claude Sonnet 5.6 read what memory returned and wrote the answers. Intervals are 95 %, over the questions alone.

"Default" is what an agent gets that asks for nothing in particular: up to 20 memories and 1,000 tokens, in fact about 700 on LongMemEval and 800 on the others (medians). "Large" asks for up to 200 memories and 32,000 tokens, and gets 7,400 on Memora, 8,400 on BEAM and
13,000 on LongMemEval. Tokens on this page are counted as four characters each. **The day before each memory was a trial:** we put it into the prompts afterwards. For facts, preferences and lessons the text of a recall didn't show it then. For events it did, and that is what LongMemEval saves.

### LongMemEval

150 questions, drawn by a fixed seed in the proportions of all 500 kinds, from those that no reader of ours had answered since round 48, which ran all 500. They are not blind: retrieval was tuned on one half of all questions, and 77 of these 150 are in it.
Each message of the user is saved as a memory of its own. Nothing is learned in the background, unlike on BEAM and Memora: that would take days of processor time for 500 histories. The conversations themselves aren't captured either.
An agent whose conversations are captured also gets excerpts of them, which do carry a date.

The same recalls were read in several ways:

| What the reader got | Default | Large |
| --- | ---: | ---: |
| **the text of the recall itself** | **116, 116 (77 %)** | not read |
| only the words of the memories, in the order of the recall | 106, 105 (71, 70 %) | 123, 120 (82, 80 %) |
| the same, with the day before each | 119, 120 (79, 80 %) | 139, 139 (93 %) |
| arranged by our test program as the test does: by conversation and date, with the assistant's reply next to the best messages | 123, 123 (82 %) | 145, 145 (97 %) |
| the same, Haiku 5.5 reads, first 80 questions | | 70, 69 of 80 (87 %). Sonnet: 76 of the same 80 |

The second row leaves out more than an agent would miss: the text of a recall has the day of each event in front, and a reference, and its last line says whether memory answers. **Read as it is, the default gives 116 and 116 (77 %)**, close to the third. It also cuts a memory after 400 bytes. The day brings 8.7 points (4.0 to 14.0) or 10.0 (5.3 to 15.3) with the default, and 10.7 (6.0 to 16.0) or 12.7 (7.3 to 18.0) with a large recall.
The fourth row is the one to compare with published numbers, since the test's own prompt for the reader names the date of each conversation. It adds the reply to the best 3 messages, or to the best 10 if the question asks what the assistant said, and in the large recall packs all into 12,000 tokens.

| Kind | Questions | Large, only the words | Large, with the day | Large, arranged | Default, only the words |
| --- | ---: | ---: | ---: | ---: | ---: |
| times | 40 | 24, 22 | 40, 40 | 40, 40 | 21, 21 |
| what the assistant said | 17 | 6, 5 | 6, 6 | 12, 13 | 5, 4 |
| several sessions | 39 | 39, 39 | 39, 39 | 39, 38 | 30, 30 |
| values that changed | 24 | 24, 24 | 24, 24 | 24, 24 | 22, 22 |
| preferences | 9 | 9, 9 | 9, 9 | 9, 9 | 7, 7 |
| what the user said | 21 | 21, 21 | 21, 21 | 21, 21 | 21, 21 |

**What decides is whether the evidence comes back.** For 125 of the questions we know which messages it is:

| Recall | All the evidence there, of 125 |
| --- | ---: |
| **default: 20 memories, 1,000 tokens** | 100 (80 %) |
| 20 memories, 2,000 tokens | 106 (85 %) |
| 50 memories, 4,000 tokens | 114 (91 %) |
| 100 memories, 7,000 tokens, no answer check | 123 (98 %) |
| 200 memories, no answer check | 125 (100 %) |

- When it was all there, the default recall gave 100 right answers of 100 with the day before each memory, and 87 without. When some was missing, 7 and 6 of 25.
- With the default the answer check returns nothing for 4 of the 125 questions that memory can answer. The second reading (`verifier-deep-v1`) isn't part of this test program. On BEAM and Memora it is on.
- [Round 52](../longmemeval/round52/README.md) gave 111 of 118 for a default recall. It was read with 32,000 tokens allowed, not with the 1,000 of the default, and arranged by the test program. The same 118 questions have all their evidence
  for 81 of 99 today, which is what [round 54](../longmemeval/round54/README.md) found on 419 questions (81 %).

### BEAM

All 20 chats of the shortest length (called 100K, in fact 101,000 to 226,000 tokens each), 20 questions for each. The score is the test's own: each answer is graded 0, 0.5 or 1 on each point it should have, and for the order of events the order counts. Grades of Haiku and of Sonnet:

| Kind of question | Default, 40 each | Large, 40 each | Large, 20 each, the chats of the next column | Whole chat, 20 each |
| --- | ---: | ---: | ---: | ---: |
| contradictions | 74, 74 | 75, 75 | 72, 72 | 82, 83 |
| order of events | 36, 32 | 52, 48 | 53, 49 | 64, 56 |
| single facts | 61, 58 | 76, 73 | 72, 67 | 93, 86 |
| following an instruction given earlier | 46, 47 | 84, 82 | 88, 89 | 86, 86 |
| values that changed | 60, 55 | 72, 69 | 80, 78 | 85, 80 |
| several sessions | 47, 43 | 63, 59 | 46, 41 | 41, 43 |
| following a preference | 85, 86 | 92, 92 | 94, 96 | 86, 91 |
| summaries | 25, 22 | 54, 51 | 53, 53 | 44, 42 |
| times | 67, 66 | 64, 64 | 55, 54 | 72, 72 |
| not answerable | 84, 81 | 89, 86 | 92, 88 | 72, 80 |
| **all** | **58, 56** | **72, 70** | **71, 69** | **73, 72** |

- **A large recall comes close to the whole chat.** It is 2.2 points lower (from 6.5 lower to 2.2 higher) or 3.6 (7.7 lower to 0.6 higher). With 200 questions that is not shown to be a difference, and not shown to be none. Single facts lose most. It needs 8,400 tokens instead of about 125,000.
  **These ten chats are nearly the shortest,** with 125,000 tokens on average. The other ten have 182,000, and there the comparison may come out differently.
  The reader of the whole chat had [other instructions](../../../../tools/public-tests/answers/reader-whole.md): the test's rules in our words, 20 questions at once, and the hint that the user of the chat may have said how answers should look. It was also graded in a call of its own.
- **A large recall gives 14 points more than the default** (10 to 17). By [our count of passages](../beam-and-memora/README.md), over the 354 questions for which it can be counted, memory holds 97 % of what the answers need, a large recall brings 91 %, one with 100 memories and 7,000 tokens 86 %, with 50 and 4,000 74 %, with 20 and 2,000 66 %, and the default 59 %.
- For 20 of the 360 questions that memory can answer, the answer check returns nothing: 8 over several sessions, 7 summaries, 5 others. They score 0 by default and 65 or 58 with a large recall, which has no check.
- **With the day before each memory** a large recall scores 0.3 or 0.8 higher (from 1.9 lower to 3.0 higher), so over all questions nothing is gained that can be told from chance. Those about times gain 8 (64 to 72), those that can't be answered lose 9 or 10. Excerpts of conversations, which carry a date already, are part of what comes back here.

### Memora

All 150 questions of the 10 people of the weekly part. The score is FAMA: the share of what an answer should have, minus a penalty for outdated facts in it. The first four rows were graded together, blind to which is which.

| What the reader got | Tokens | Remembering | Recommending | Reasoning | Mean |
| --- | ---: | ---: | ---: | ---: | ---: |
| **default** | 800 | 43, 41 | 52, 52 | 44, 43 | **46, 46** |
| **50 memories, 4,000 tokens allowed** | 2,000 | 60, 58 | 56, 57 | 50, 53 | **55, 56** |
| **large** | 7,400 | 72, 68 | 53, 52 | 52, 51 | **59, 57** |
| large, with the day before each memory (the trial) | 8,000 | 73, 73 | 58, 59 | 51, 52 | 61, 61 |
| large, Haiku 5.5 reads | 7,400 | 59, 58 | 54, 53 | 39, 38 | 51, 50 |

- **Outdated facts are the weak side.** With a large recall 85 % of what an answer to a "remembering" question should have is there, but 42 (Haiku) or 49 % (Sonnet) of what it should leave out is there, too. In 33 or 31 of 64 cases the answer mentions a task that was done or dropped,
  mostly in a list of what is already done. By [our count of passages](../beam-and-memora/README.md) 44 % of these outdated facts stay away from a large recall. Of those that come back, about 7 in 10 come with the news that ended them, so mostly the reader sees both. This page first said that the reader then doesn't connect them. In answers after a second recall it mostly does: [they name most outdated facts as outdated](#what-the-answers-say-about-outdated-facts), which costs points all the same. Of the answers with a large recall only those about to-dos and calendars were read.
- **Sums miss an item.** "How much did I spend on coffee this week?" mostly fails because one purchase of about ten is missing, sometimes a few. Learning is where it gets lost: memory holds 88 % of such single
  items, and a large recall returns 90 %, with those that only stand in excerpts. Right nine times in ten is too little for a sum of ten.
- **The day before each memory** brings 1.8 points (0.3 lower to 4.0 higher) or 4.2 (1.8 to 6.7) with a large recall, for 600 tokens more. The readers ask for it themselves ("most aren't dated, so I can't confirm that they fall in this week"). With the default it brought nothing
  that can be told from chance. The same answers graded twice differ by up to 3 points here ([below](#how-to-repeat-it)), so this gain is not certain.
- **50 memories bring most of the gain:** 8.7 points (5.3 to 12.4) or 10.1 (6.5 to 14.0) over the default, for a quarter of the tokens of the large recall.

## Next to what others publish

Read on 30 December 2026. **Nearly every number is the maker's own run**, with another reader and another grader, so the order within a few points means nothing. Two results show how much that matters:

- Mastra had the same 400 BEAM answers graded twice: 82.4 % by Gemini 3 Flash, 71.5 % by Claude Sonnet 5 ([Mastra](https://mastra.ai/research/observational-memory-beam)).
- With one reader, one grader and 10 memories for each question, [a study by other authors](https://arxiv.org/abs/2611.20144) gives Mem0 71.0 % on LongMemEval. Mem0 itself publishes 94.4 %.

**LongMemEval-S**, all 500 questions, a selection of the highest. The pages linked here list more, from 38 to 95.6. The ones with the least text are [below](#where-we-lead-where-we-are-behind-what-cant-be-said):

| System | Right | Tokens per question | Reader | Grader | Source |
| --- | ---: | ---: | --- | --- | --- |
| Synap | 95.6, 97.0 | 7,400 | Gemini 3.8 Flash; Gemini 4 Argon | GPT-4o; not told | [Maximem](https://maximem.ai/blog/synap-number-one-longmemeval) |
| **ours, large, arranged by the test program with dates and replies, 150 questions** | **96.7** (92.4 to 98.6) | 12,000 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 | this page |
| Graphon | 96.2; 92.8 | not told; 15,100 | not told | not told | [Graphon](https://graphon.ai/blog/ai-memory-benchmarks-2027) |
| Mastra | 94.9 | 30,000 | gpt-5-mini | GPT-4o | [as listed by Maximem](https://maximem.ai/blog/synap-number-one-longmemeval) |
| Hindsight | 94.6 | 43,600 | Gemini 3.1 Pro | Gemini 2.5 Flash-Lite | the same |
| Mem0 | 94.4 | 6,800 | not told | not told | the same |
| Supermemory | 94.0 | not told | Claude Sonnet 5.5 | GPT-4o | [as listed by EverMind](https://evermind.ai/blogs/top-ai-memory-systems-benchmarked-in-2026) |
| EverOS | 94.0 | not told | Gemini 3.6 Flash | GPT-4o-mini | the same |
| Honcho | 90.4 | 11,600 | Claude Haiku 4.5 | GPT-4o | as listed by Maximem |
| Zep | 90.2 | 4,400 | gpt-5.4 | gpt-5.4 | the same |
| ours, large, only the day added, 150 questions | 92.7 (87.3 to 95.9) | 13,600 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 | this page |
| ours, large, arranged, 80 questions | 86 to 88 (77 to 93) | 12,000 | Claude Haiku 5.5 | Haiku 5.5, Sonnet 5.6 | this page |
| ours, default, arranged, 150 questions | 82.0 (75 to 87) | 2,500 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 | this page |
| ours, large, without the day, 150 questions | 80 to 82 (73 to 87) | 13,000 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 | this page |
| **ours, default, and the agent may ask once more, 150 questions** | **88 to 89** (82 to 93) | 1,800 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 | [above](#since-then-the-day-in-the-text-and-a-second-recall) |
| **ours, default, 150 questions** | **77** (70 to 83) | 770 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 | this page |

The 2,500 tokens of "default, arranged" are the messages that the recall returned and the replies that the test program puts next to the best of them. An agent would ask for those with `get --around`. How much the others' programs add to what their memory returns isn't told. The last run of
ours with the official grader was [round 48](../longmemeval/round48/README.md): 88.6 % with gpt-5.4-mini and 85.0 % with GPT-4o, on the memory of 12 December, arranged in the same way.

**BEAM, 100K**, mean grade in percent. More systems, the longer chats and all sources are in [the older table](../beam-and-memora/README.md#what-others-publish):

| System | Score | Tokens per question | Reader | Grader |
| --- | ---: | ---: | --- | --- |
| past.dev | 92.1 | not told | gpt-5.6-luna | the same model |
| Mastra | 83.3; 78.4 | about 40,000 | Claude Opus 5.5; Gemini 3.8 Flash | Gemini 3 Flash |
| Exabase M-1 | 76.9 | not told | Gemini 3 Flash | not told |
| Hindsight | 73.4 | not told | not told | not told |
| **ours, the whole chat instead of memory, 10 chats** | **73, 72** | about 125,000 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 |
| ours, large, the same 10 chats | 71, 69 | 8,400 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 |
| **ours, large** | **72, 70** | 8,400 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 |
| Honcho | 63.0 | not told | Claude Haiku 4.5 | not told |
| **ours, default** | **58, 56** | 800 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 |
| Honcho's reader with the whole chat | 53 | | Claude Haiku 4.5 | not told |
| LIGHT, the memory in the paper | 35.8 | not told | its best model | its authors' |

Claude Sonnet as the grader gave the lowest number in Mastra's own test, 11 points below Gemini 3 Flash. We could not run Gemini, so we can't say what our answers would get there.

**BEAM, 100K, and LongMemEval with one reader and one grader for all** ([HEAMS](https://arxiv.org/html/2611.20144v1), whose authors also made MilaMem). It counts an answer as right when its mean grade is at least 0.5, so we counted ours that way, too:

| System | LongMemEval | BEAM 100K | Tokens per question, LongMemEval and BEAM |
| --- | ---: | ---: | ---: |
| MilaMem | 73.2 | 59.8 | 4,200 and 7,200 |
| HippoRAG | 71.2 | 61.3 | 6,500 and 12,000 |
| Mem0 | 71.0 | 50.5 | 1,800 and 1,400 |
| Letta | 54.6 | 51.5 | 3,100 and 4,700 |
| The whole text, no memory | 51.0 | 50.8 | 127,000 and 117,000 |
| **ours, default, another reader and other graders** | **82** arranged, 77 as it is | **59 to 63** | 2,500 or 770, and 800 |
| **ours, large, another reader and other graders** | **97** arranged, 93 with the day | **77 to 82** | 12,000 or 13,000, and 8,400 |
| ours, the whole chat, 10 chats | | 78 | |

Their reader was gpt-5.6-luna without any reasoning, their grader GPT-4o-mini. Ours is an agent that can think before it answers. Theirs got 51 % from the whole chat, ours 78 % counted the same way, on ten chats that are nearly the shortest. So a good part of our lead there is the reader. They gave each system 10 memories, and our large recall brings up to 200. What can be said: with the same reader, our large recall on BEAM comes within 2 to 4 points of the whole chat, on those ten.

**Memora, weekly.** The authors of the test ran the others ([arXiv:2604.20006](https://arxiv.org/html/2604.20006v1), table 3), on the same 150 questions, with GPT-4o-mini as the reader and the majority of
GPT-4.1, Claude Haiku 4.5 and Gemini 2.5 Flash as the grader. The mean is ours:

| System | Memories | Remembering | Recommending | Reasoning | Mean |
| --- | --- | ---: | ---: | ---: | ---: |
| ours, large, Sonnet 5.6 reads | up to 200 | 70 | 52 | 52 | 58 |
| **ours, 50 memories, Sonnet 5.6 reads** | up to 50, 2,000 tokens | 59 | 56 | 51 | **55** |
| ours, large, Haiku 5.5 reads | up to 200 | 59 | 54 | 39 | 50 |
| LangMem | up to 50 | 71 | 49 | 30 | 50 |
| Nemori | up to 50 | 65 | 53 | 19 | 46 |
| **ours, default, Sonnet 5.6 reads** | up to 20, 800 tokens | 42 | 52 | 44 | **46** |
| MemoryOS | up to 25 | 52 | 63 | 21 | 45 |
| MemoBase | a profile of 2,000 tokens | 44 | 69 | 18 | 44 |
| A-Mem | up to 50 | 72 | 35 | 2 | 36 |
| Mem0 | up to 50 | 40 | 53 | 16 | 36 |
| GPT-5.2 without a memory system | | 26 | 53 | 5 | 28 |

The numbers of memories of the others are the defaults in the test's published code. Ours are the means of both graders.

**What the best BEAM numbers rest on** (read on 30 December): at past.dev (92) the same model reads and grades, and its prompts have guidance drawn from the notes of the test itself. Mastra's 83 is with Claude Opus 5.5 as the reader. supermemory gives 75.3 on 391 questions: it left out nine that it found to be [faulty](https://supermemory.ai/blog/beam-benchmark-bugs.md), and counts the order of events by what is
named. [One study](https://arxiv.org/abs/2610.24671) gets only 78 to 80 with perfect search and a small reader.

## Where real agents lose points on BEAM

Agents (Claude Sonnet 5.6) with the real tools of `19ca23d`, 240 questions of the chats 1 to 12, two graders: **73.3 of 100** (74.9 and 71.7; 69 to 78). One reader for each chat (Claude Opus) looked up every lost point in the chat, the store and the calls, and a second one, for three of the chats, agreed on whose loss it is for 63 of 79.

| Why the points are missing | of 100 |
| --- | ---: |
| The test: the expected answer is wrong by its own chat (6.8), or one of several that are as good (5.7). Our grader was wrong: 0.4 | **12.9** |
| The agent had it and left it out (4.3) or misread it (1.7) | **6.0** |
| Memory had it, and it didn't come: as a memory (4.7), or only in the stored conversation (2.9) | **7.6** |
| Ended by mistake | 0.2 |
| Never learned or stored | 0 |

- **By kind:** preferences 94, contradictions, instructions and questions that can't be answered 81 to 82, times 78, single facts 75, changed values 73, several sessions 64, the order of events 52, summaries 51. The order of events loses most to the test (which five of twenty events?). Summaries lose most to memories that didn't come (27 of 49) and to what the agent leaves out (18).
- Claude Opus as the agent gets 4.4 more (80 questions, 1.5 to 7.4), more than half of what memory still loses.
- Of 100 questions that were asked twice without a change 45 and 42 lost points, 36 of them both times. The scores were 75.8 and 78.1 (from 1.3 lower to 5.7 higher), so a difference of a few points between two runs says little.

**Three ideas, tried in front of the server without a build. None is taken:**

| 100 questions, one for each agent and chat | with it | without |
| --- | ---: | ---: |
| Better fitting excerpts, and a tool that opens the message | 73.9 | 78.1 |
| A timeline of the conversations as a tool | 74.7 | 78.1 |
| 24 questions about instructions, three runs each: the user's standing wishes at the end of a recall | 84.0 | 79.5 (from 3.0 lower to 12.8 higher) |

- **The first two had looked 6 to 8 points better, and both together 10,** on questions of which half were others, and with several about the same chat for each agent. With the timeline 8 of 100 were answered without any call, so probably from what the agent had opened for an earlier one. So reuse is a likely part of that gain, and the other questions and chance may be the rest. Since then: one question of a store for each agent, and the plain version twice.
- **What the third one showed is not about BEAM:** `memory_context`, which an agent reads at the start, held none of the wishes "always ... when I ask about ...". They are saved as notes and only come when they are searched for.

The causes and grades by question, without any text, are in [`beam-causes.tsv`](beam-causes.tsv).

## How our setup differs

| | Theirs | Ours |
| --- | --- | --- |
| Reader | a model called through its interface, one question at a time | a sub-agent of a coding tool, 7 to 25 questions one after another (20 for the whole chat), told to treat each alone. On BEAM and Memora a few of them are about the same chat or person, so a reader could use what it read for another one. With the real tools a new run with one question of a chat for each agent gave the same score (78 of 100, from 76). **For the large recalls on BEAM chats 1 to 14, each reader had 14 questions of one kind.** The others were mixed. The gain over the default is about the same in both parts: 13.5 and 13.3 points there, 14.5 and 14.0 on chats 15 to 20. But the losses with the day on questions that can't be answered are larger there (12.5 and 8.9 points, 4 and 8 on the others). Over all questions it is the other way round: the day brings 1.6 and 2.6 points there, and costs 2.8 and 3.4 on the others. None of it can be told from chance |
| Prompt of the reader | each test's own | the same, but for the whole chat (see BEAM) |
| Grader | mostly GPT-4o, GPT-4o-mini or Gemini Flash, one question or criterion per call | two Claude models with the test's own rules, 6 to 19 answers per batch, mixed and without saying where an answer is from |
| Sample | LongMemEval 500; BEAM 100K to 10M; Memora also a month and a quarter | LongMemEval 150; BEAM only the shortest length; Memora only the week |
| Learning | a hosted model where it is told | our curator of 0.5 billion parameters on the processor. None for LongMemEval |

The reader and the graders are of one family. That could favour the answers. The two graders agree with each other in 972 of 980 grades of LongMemEval, and their means on BEAM and Memora differ by 0 to 3 points, but both could be mild in the same way.

## Where we lead, where we are behind, what can't be said

**Ahead, though with a newer reader:**

- **Memora, with as many memories as the others:** with 50 we get 55, and the best of the six measured systems has 50. With a smaller reader (Claude Haiku 5.5, still newer than their GPT-4o-mini and probably stronger) our large recall gets 50 as well, but with up to 200 memories.
  On questions that need sums and comparisons we have 39 with that reader and 52 with Sonnet, the best of theirs 30. How much of the lead is the reader can't be told from here.

**Level with the best:**

- **LongMemEval with a large recall that a program arranges:** 97 % is where the best published results are (94 to 97; all in the table above: 90 to 97), with 12,000 tokens. The sample is a third of the questions. What memory itself held gives 93 % with the day added. The rest are replies of the assistant, which this run didn't save and the program took from the test.

**Close to the whole chat:**

- **BEAM:** the same reader does nearly as well with 8,400 tokens from memory as with the whole chat of about 125,000. It is 2 to 4 points lower, which may be chance. Only ten chats were compared, nearly the shortest.

**Behind:**

- **What an agent gets that asks for nothing in particular.** 77 instead of 91 % on LongMemEval, 57 instead of 71 on BEAM, 46 instead of 58 on Memora, where that is less than LangMem's 50. It is also little text: 700 to 800 tokens. The others in the tables above use 1,400 on BEAM and 1,800 on LongMemEval at least, and mostly 4,000 to 40,000. With as little as 500 to 1,600 tokens each, [this list](https://evermind.ai/blogs/top-ai-memory-systems-benchmarked-in-2026) has 38 to 78 % on LongMemEval for four systems, without naming the reader, so there our 77 is near the top. An agent that asks once more gets [most of the rest](#since-then-the-day-in-the-text-and-a-second-recall).
- **BEAM, against the makers' own numbers:** 70 to 72 is below the 73 to 92 that four makers publish, with other readers and other graders. How much of that is the memory can't be told from here.
- **Outdated facts:** the best on "remembering" in Memora have 71 and 72. We need up to 200 memories for 70 and have 59 with 50, and it is the penalty for outdated facts that costs us most. In the answers after a second recall, which are other ones, about five of six of them are [named as outdated](#what-the-answers-say-about-outdated-facts), which costs points all the same.

**Can't be compared, or wasn't measured:** the longer chats of BEAM (500K to 10M), Memora's month and quarter, any other system with our reader and our graders, and speed or cost.

## What is left, in the order in which a long-lived agent would notice it

1. **A default recall is small.** It cost 11 to 14 points on each of the three tests. The answers are in memory: with 100 memories and 7,000 tokens 98 % of the LongMemEval questions have all their evidence, with 1,000 tokens 80 %. **[Mostly closed](#since-then-the-day-in-the-text-and-a-second-recall):** an agent is told when to ask once more. What is left is the price: one more call and 2,700 to 4,700 tokens for the questions that our readers asked again, and with the real tool 4,500 tokens for each question on BEAM and 13,000 to 16,000 on Memora, in 2 and 5 to 6.5 recalls.
2. **A memory didn't say when it was told.** [Closed](#since-then-the-day-in-the-text-and-a-second-recall), at no cost. It mattered less than this page said at first.
3. **Finished tasks and replaced values are still told as if they held, but less often than this page said at first.** After a second recall it is about 1 in 10 (21 to 30 of 256), and 1 in 6 for likes. Memora's count has 42 to 49 % of what should be left out in the answers to "remembering" questions, and 57 to 61 % over all questions, but that also has [what an answer names as done or removed](#what-the-answers-say-about-outdated-facts). Over years this grows: [after a simulated year](../../../../docs/plans/v2.2-facts-that-change-again.md) 47 of 114 changed facts keep an old value.
4. **Nothing comes back though memory knows it.** For 20 of the 360 BEAM questions with an answer the answer check returns nothing, and 15 of them are over several sessions or summaries. A reader gets 0 points there, and about 60 with a large recall. An agent takes it for "I was never told". **[Mostly closed](#since-then-the-day-in-the-text-and-a-second-recall) by the second recall:** 13 of these questions are in the chats 1 to 10. The agents asked again for all 13, and scored 63 and 61, as with a large recall. For 6 questions there that memory can't answer nothing came back either. They were asked again too, and 5 stayed right.
5. **What the assistant itself said** is found for 5 or 6 of 17 questions when only the user's messages are saved. An agent whose conversations are captured has the replies in memory. How often they come back wasn't measured here.
6. **One of ten small items is never learned,** so sums are wrong. An agent that keeps accounts notices it, one that keeps facts hardly.

Summaries (54) and the order of events (52) are low on BEAM as well, but the same reader has only 44 and 64 with the whole chat, so memory is only [part of the cause](#where-real-agents-lose-points-on-beam).

## How to repeat it

A script writes the prompts, mixes the answers for the graders and counts: [`right_answers.py`](../../../../tools/public-tests/answers/right_answers.py). Its first lines name the folders that it needs, and `pip install scipy`. It calls no model. The answers and grades come from agents that follow the
instructions next to it, for those who [answer](../../../../tools/public-tests/answers/reader.md), [read a whole chat](../../../../tools/public-tests/answers/reader-whole.md) and [grade](../../../../tools/public-tests/answers/grader.md).

1. **BEAM and Memora:** let memory learn and answer, as on [the page of the two tests](../beam-and-memora/README.md#how-to-run-it), with `--recalls 50:4000` for the middle size. The answer files now hold the text that an agent would see. After a change in recall alone, `--ask-again` on kept stores takes minutes.
   Then `prompts beam RUN FOLDER WAY CHATS` or `prompts memora RUN FOLDER WAY`. `WAY` counts from 0, the default recall. The others are in the order of `options` in the answer files.
2. **LongMemEval:** retrieve for the 150 questions, once for each size, then write the prompts. `LME` is a copy of [`spikes/lme-baseline`](../../../../spikes/lme-baseline) with its data. The default is `--k 20 --max-tokens 1000`. Large is `--k 200 --max-tokens 32000`:

   ```sh
   cut -f1 crates/agent-memory-testkit/external-results/right-answers/longmemeval.tsv | tail -n +2 > $RA_WORK/ids
   AGENT_MEMORY_WEIGHT_QUANT=bf16 agent-memory-bench longmemeval --data $LME/data --backend memory --model $AGENT_MEMORY_MODEL_DIR \
     --verifier $AGENT_MEMORY_VERIFIER_DIR --no-aside-keys --k 20 --max-tokens 1000 \
     --only "$(paste -sd, $RA_WORK/ids)" --out $RA_WORK/k20
   python3 tools/public-tests/answers/right_answers.py prompts lme RUN $RA_WORK/k20/rankings_hybrid_turn.jsonl $RA_WORK/ids text
   ```

   The first line has the embedder run with the weights with which the stored vectors of the test were made. `text` is the text of the recall, as an agent reads it. `plain` gives only the words of the messages, `dated` puts the day before each, and without any of these the test program arranges them as described above.
3. `dated RUN NEW STORES NAME` is the trial with the day before each memory, for BEAM and Memora.
   That is for text from before this day was in every memory. `again RUN LARGE` prepares the second recall. `LARGE` is a run made by `prompts` from a recall of `--recalls 100:6000` on BEAM and Memora, or of `--k 100 --max-tokens 6000` with `text` on LongMemEval: the readers of `RUN` get [other instructions](../../../../tools/public-tests/answers/reader-again.md), and what `LARGE` returned when they ask for it. `asked/RUN` has a file for each question that was asked again.
4. `tasks RUN 20` says which reader gets which prompts, in a mixed order: up to 20 for each, and never two of the same chat or person. Each reader is a fresh agent. For the whole chats `whole` writes them, and one agent reads one chat.
5. `rules TEST > rules.md` gives the test's own rules for the graders. `judge TAG SEED 12 RUN...` mixes the answers, without saying where they are from. Put the runs that are to be compared into one call.
6. `score TAG GRADER`. It names the items that a grader left out. One of ours skipped 68 without a word.
7. With the real tool: `live.py setup RUN BASE SERVER STORES NAME [PORT]` takes the questions of the run `BASE` and one server for each store, `up RUN` starts them, `right_answers.py tasks RUN 13` shares the questions out, and the agents get [their own instructions](../../../../tools/public-tests/answers/reader-live.md). `calls RUN` counts recalls and tokens, `down RUN` stops the servers, and `judge` and `score` work as above.

All points that the two graders gave are in [`beam.tsv`](beam.tsv), [`memora.tsv`](memora.tsv), [`longmemeval.tsv`](longmemeval.tsv), [`asked-again.tsv`](asked-again.tsv), [`real-tool.tsv`](real-tool.tsv) and [`one-question.tsv`](one-question.tsv), one line for each question (H is Haiku, S is Sonnet), without any text of the tests. The number of a question is that of the script: chat or person, then its place.
[`outdated-told.tsv`](outdated-told.tsv) has one line for each outdated fact that a grader marked: after one recall or "one or two", the question, the place of the check in Memora's list, who marked it, and what the two readers found. `both` means that the answer says both, and `-` that this reader didn't read it.

Graders repeat well: the same 280 BEAM answers graded a second time, by new graders, gave means that differ by 0.1 and 0.4 points, and the same 300 of LongMemEval counts that differ by 1 or 2 of 150. On Memora it is less even: the same three sets of 150 answers gave means that differ by 0.9 to 1.2 points with Haiku and 1.4 to 3.3 with Sonnet. Two runs of readers were not compared here. In [round 52](../longmemeval/round52/README.md) they differed by 1 or 2 of 118.
