# Right answers on LongMemEval, BEAM and Memora, next to what others publish

[The page on BEAM and Memora](../beam-and-memora/README.md) says how much of what an answer needs comes back from memory. Other platforms publish how many **answers are right**,
after a language model has read what memory returned. This page measures that for our `main` of 30 December 2026 (`3342611`), as close to the published setups as is possible without a paid run.

**In short**

- **With a large recall the answers are right about as often as anywhere:** 97 % on LongMemEval (published: 94 to 97), 58 of 100 on Memora (the best measured there: 50), and 70 to 72 on BEAM, where the same reader gets 72 to 73 from the whole chat.
- **With the default recall they are not:** 82 %, 47 and 57. That is what an agent gets that asks for nothing in particular, with 800 to 2,700 tokens. **This is the largest gap that is left, 11 to 15 points on each test.** The answers are in memory, but not in what comes back.
- **On BEAM four makers publish more than we get** (73 to 92), with other readers and graders. Nobody has measured all of us in one setup, so an order of the best can't be given.
- What comes next is [ranked below](#what-is-left-in-the-order-in-which-a-long-lived-agent-would-notice-it).

No text of BEAM or LongMemEval is on this page or in the scripts, and nothing was trained on any of the three tests.

## Results

| Test | Questions | Default recall | Large recall | The same reader with everything |
| --- | ---: | ---: | ---: | ---: |
| LongMemEval-S, right answers | 150 of 500 | 82.0 % (75 to 87) | **96.7 %** (92 to 99) | not run |
| BEAM 100K, mean grade | 400, all of this length | 58.4, 56.4 (52 to 62) | **72.2, 69.9** (66 to 75) | 72.7, 72.1 on 200 of them. Large recall on the same 200: 70.5, 68.5 |
| Memora weekly, FAMA | 150, all of the week | 45.6, 47.5 | **58.0, 58.5** | not run |

Two numbers are the two graders, Claude Haiku 5.5 and then Claude Sonnet 5.6. On LongMemEval they agree. Claude Sonnet 5.6 read what memory returned and wrote the answers.

Tokens are counted as four characters each. "Large" asks for up to 200 memories and 32,000 tokens. "Default" is what an agent gets that asks for nothing in particular: 20 memories, 1,000 tokens. Intervals are 95 %, over
the questions alone.

### LongMemEval

150 of the 382 questions that no earlier round of ours had used for development, drawn by a fixed seed in the proportions of all 500 kinds. Each message of the user is a memory of its own, and the
replies of the assistant are read with the messages they answer. Nothing is learned in the background here, unlike on BEAM and Memora: that would take days of processor time for 500 histories.

| What memory returned | All the evidence there, of 125 | Right of 150, Haiku and Sonnet as graders |
| --- | ---: | ---: |
| **default: 20 memories, 1,000 tokens** | 100 (80 %) | **123 and 123 (82 %)** |
| 20 memories, 2,000 tokens | 106 (85 %) | not read |
| 50 memories, 4,000 tokens | 114 (91 %) | not read |
| 100 memories, 7,000 tokens, no answer check | 123 (98 %) | not read |
| **200 memories, packed into 12,000 tokens, no answer check** | 125 (100 %) | **145 and 145 (97 %)** |
| the same, Haiku 5.5 reads, first 80 questions | | 70 and 69 of 80 (87 %). Sonnet: 76 of the same 80 |

- **What decides is whether the evidence comes back.** When it was all there, the default recall gave 100 right answers of 100. When some was missing, 7 of 25.
- With the default the answer check returns nothing for 4 of the 125 questions that memory can answer.
- By kind, large: knowledge updates 24 of 24, several sessions 39 or 38 of 39, times 40 of 40, preferences 9 of 9, what the user said 21 of 21, **what the assistant said 12 or 13 of 17** (default: 9).
- [Round 52](../longmemeval/round52/README.md) gave 111 of 118 for a default recall. It was read with 32,000 tokens allowed, not with the 1,000 of the default. The same 118 questions have all their evidence
  for 81 of 99 today, which is what [round 54](../longmemeval/round54/README.md) found on 419 questions (81 %). So the 82 % here is the number for the real default.

### BEAM

All 20 chats of the shortest length (100,000 tokens each), 20 questions for each. The score is the test's own: each answer is graded 0, 0.5 or 1 on each point it should have, and for the order of events the order counts. Grades of Haiku and of Sonnet:

| Kind of question, 40 each | Default | Large | Whole chat, 20 each |
| --- | ---: | ---: | ---: |
| contradictions | 74, 74 | 75, 75 | 82, 83 |
| order of events | 36, 32 | 52, 48 | 64, 56 |
| single facts | 61, 58 | 76, 73 | 93, 86 |
| following an instruction given earlier | 46, 47 | 84, 82 | 86, 86 |
| values that changed | 60, 55 | 72, 69 | 85, 80 |
| several sessions | 47, 43 | 63, 59 | 41, 43 |
| following a preference | 85, 86 | 92, 92 | 86, 91 |
| summaries | 25, 22 | 54, 51 | 44, 42 |
| times | 67, 66 | 64, 64 | 72, 72 |
| not answerable | 84, 81 | 89, 86 | 72, 80 |
| **all** | **58, 56** | **72, 70** | **73, 72** |

- **A large recall is as good as the whole chat**, within what 200 questions can show: 2.2 points less (from 6.5 less to 2.2 more) or 3.6 less (7.7 less to 0.6 more). It needs 8,400 tokens instead of about 150,000.
- **A large recall gives 14 points more than the default** (10 to 17). By [our count of passages](../beam-and-memora/README.md) memory holds 97 % of what the answers need, a large recall brings 91 %, one with 100 memories and 7,000 tokens 86 %, with 50 and 4,000 74 %, and the default 59 %.
- For 20 of the 360 questions that memory can answer, the answer check returns nothing: 8 over several sessions, 7 summaries, 5 others. They score 0 by default and 58 to 65 with a large recall, which has no check.
- **With the date before each memory** (the trial described under Memora) the score of a large recall is 0.3 or 0.8 higher (from 1.9 lower to 3.0 higher), so there is no gain over all questions. Those about times gain 8 (64 to 72), those that can't be answered lose 8 to 10.

### Memora

All 150 questions of the 10 people of the weekly part. The score is FAMA: the share of what an answer should have, minus a penalty for outdated facts in it.

| What the reader got | Remembering | Recommending | Reasoning | Mean |
| --- | ---: | ---: | ---: | ---: |
| **default** | 42, 40 | 50, 58 | 45, 45 | **46, 48** |
| **large** | 68, 66 | 54, 58 | 52, 51 | **58, 59** |
| large, Haiku 5.5 reads | 59, 58 | 54, 53 | 39, 38 | 51, 50 |
| large, with the date before each memory (a trial, see below) | 75, 70 | 58, 71 | 52, 53 | 62, 65 |
| default, with the dates | 43, 40 | 53, 58 | 45, 45 | 47, 48 |

Each cell has the grades of Haiku and of Sonnet.

- **Outdated facts are the weak side.** With a large recall 84 % of what an answer to a "remembering" question should have is there, but 51 to 60 % of what it should leave out is there, too. In 31 of 64 cases a task that was done or dropped is
  still named among the open ones. In [our count of passages](../beam-and-memora/README.md) the news that ended a fact comes back for 84 % of these, so mostly the reader sees both and doesn't connect them.
- **Sums miss an item.** "How much did I spend on coffee this week?" mostly fails because one purchase of about ten is missing, sometimes a few. Learning is where it gets lost: memory holds 88 % of such single
  items, and a large recall returns 90 %, with those that only stand in excerpts. Right nine times in ten is too little for a sum of ten.
- **The text of a recall doesn't say when a fact was told.** Excerpts of conversations carry a date and memories don't, though the store knows it: 0 of 30,000 lines. The readers say so themselves ("most aren't dated, so I can't confirm that they
  fall in this week"). We put the date before each memory and had all 300 questions answered again. With a large recall that brings 4 points (1.5 to 6.4) or 6 (3.0 to 9.2), depending on the grader, for 600 tokens more. With the default it brings nothing that can be told from chance.

## Next to what others publish

Read on 30 December 2026. **Nearly every number is the maker's own run**, with another reader and another grader, so the order within a few points means nothing. Two results show how much that matters:

- Mastra had the same 400 BEAM answers graded twice: 82.4 % by Gemini 3 Flash, 71.5 % by Claude Sonnet 5 ([Mastra](https://mastra.ai/research/observational-memory-beam)).
- With one reader, one grader and 10 memories for each question, [a study by other authors](https://arxiv.org/abs/2611.20144) gives Mem0 71.0 % on LongMemEval. Mem0 itself publishes 94.4 %.

**LongMemEval-S**, all 500 questions:

| System | Right | Tokens per question | Reader | Grader | Source |
| --- | ---: | ---: | --- | --- | --- |
| Synap | 95.6, 97.0 | 7,400 | Gemini 3.8 Flash; Gemini 4 Argon | GPT-4o; not told | [Maximem](https://maximem.ai/blog/synap-number-one-longmemeval) |
| **ours, large, 150 questions** | **96.7** (92.4 to 98.6) | 12,000 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 | this page |
| Graphon | 96.2; 92.8 | not told; 15,100 | not told | not told | [Graphon](https://graphon.ai/blog/ai-memory-benchmarks-2027) |
| Mastra | 94.9 | 30,000 | gpt-5-mini | GPT-4o | [as listed by Maximem](https://maximem.ai/blog/synap-number-one-longmemeval) |
| Hindsight | 94.6 | 43,600 | Gemini 3.1 Pro | Gemini 2.5 Flash-Lite | the same |
| Mem0 | 94.4 | 6,800 | not told | not told | the same |
| Supermemory | 94.0 | not told | Claude Sonnet 5.5 | GPT-4o | [as listed by EverMind](https://evermind.ai/blogs/top-ai-memory-systems-benchmarked-in-2026) |
| EverOS | 94.0 | not told | Gemini 3.6 Flash | GPT-4o-mini | the same |
| Honcho | 90.4 | 11,600 | Claude Haiku 4.5 | GPT-4o | as listed by Maximem |
| Zep | 90.2 | 4,400 | gpt-5.4 | gpt-5.4 | the same |
| **ours, large, 80 questions** | **86 to 88** (77 to 93) | 12,000 | Claude Haiku 5.5 | Haiku 5.5, Sonnet 5.6 | this page |
| **ours, default, 150 questions** | **82.0** (75 to 87) | 2,700 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 | this page |

The 2,700 tokens of our default are the 1,000 that the recall returned and the replies that the test's harness puts next to the best three messages. An agent would ask for those with `get --around`. The last run of
ours with the official grader was [round 48](../longmemeval/round48/README.md): 88.6 % with gpt-5.4-mini and 85.0 % with GPT-4o, on the memory of 12 December.

**BEAM, 100K**, mean grade in percent. More systems, the longer chats and all sources are in [the older table](../beam-and-memora/README.md#what-others-publish):

| System | Score | Tokens per question | Reader | Grader |
| --- | ---: | ---: | --- | --- |
| past.dev | 92.1 | not told | gpt-5.6-luna | the same model |
| Mastra | 83.3; 78.4 | about 40,000 | Claude Opus 5.5; Gemini 3.8 Flash | Gemini 3 Flash |
| Exabase M-1 | 76.9 | not told | Gemini 3 Flash | not told |
| Hindsight | 73.4 | not told | not told | not told |
| **ours, the whole chat instead of memory, 10 chats** | **72, 73** | about 150,000 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 |
| **ours, large** | **72, 70** | 8,400 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 |
| Honcho | 63.0 | not told | Claude Haiku 4.5 | not told |
| **ours, default** | **58, 56** | 800 | Claude Sonnet 5.6 | Haiku 5.5, Sonnet 5.6 |
| Honcho's reader with the whole chat | 53 | | Claude Haiku 4.5 | not told |
| LIGHT, the memory in the paper | 35.8 | not told | its best model | its authors' |

Claude Sonnet as the grader was the strictest of seven in Mastra's own test, 11 points below Gemini 3 Flash. We could not run Gemini, so we can't say what our answers would get there.

**BEAM, 100K, and LongMemEval with one reader and one grader for all** ([HEAMS](https://arxiv.org/html/2611.20144v1), whose authors also made MilaMem). It counts an answer as right when its mean grade is at least 0.5, so we counted ours that way, too:

| System | LongMemEval | BEAM 100K | Tokens per question, LongMemEval and BEAM |
| --- | ---: | ---: | ---: |
| MilaMem | 73.2 | 59.8 | 4,200 and 7,200 |
| HippoRAG | 71.2 | 61.3 | 6,500 and 12,000 |
| Mem0 | 71.0 | 50.5 | 1,800 and 1,400 |
| Letta | 54.6 | 51.5 | 3,100 and 4,700 |
| The whole text, no memory | 51.0 | 50.8 | 127,000 and 117,000 |
| **ours, default, another reader and other graders** | **82** | **59 to 63** | 2,700 and 800 |
| **ours, large, another reader and other graders** | **97** | **77 to 82** | 12,000 and 8,400 |
| ours, the whole chat, 10 chats | | 78 | |

Their reader was gpt-5.6-luna and got 51 % from the whole chat, ours got 78 % counted the same way. So a good part of our lead there is the reader. What can be said: on BEAM our large recall is as good as reading the whole chat with the same reader.

**Memora, weekly.** The authors of the test ran the others ([arXiv:2604.20006](https://arxiv.org/html/2604.20006v1), table 3), on the same 150 questions, with GPT-4o-mini as the reader and the majority of
GPT-4.1, Claude Haiku 4.5 and Gemini 2.5 Flash as the grader. The mean is ours:

| System | Remembering | Recommending | Reasoning | Mean |
| --- | ---: | ---: | ---: | ---: |
| **ours, large, Sonnet 5.6 reads** | 67 | 56 | 52 | **58** |
| **ours, large, Haiku 5.5 reads** | 59 | 54 | 39 | **50** |
| LangMem | 71 | 49 | 30 | 50 |
| **ours, default, Sonnet 5.6 reads** | 41 | 54 | 45 | **47** |
| Nemori | 65 | 53 | 19 | 46 |
| MemoryOS | 52 | 63 | 21 | 45 |
| MemoBase | 44 | 69 | 18 | 44 |
| A-Mem | 72 | 35 | 2 | 36 |
| Mem0 | 40 | 53 | 16 | 36 |
| GPT-5.2 without a memory system | 26 | 53 | 5 | 28 |

Ours are the means of both graders.

## How our setup differs

| | Theirs | Ours |
| --- | --- | --- |
| Reader | a model called through its interface, one question at a time | a sub-agent of a coding tool, 7 to 25 questions one after another, told to treat each alone. On BEAM and Memora a few of them are about the same chat or person |
| Prompt of the reader | each test's own | the same |
| Grader | mostly GPT-4o, GPT-4o-mini or Gemini Flash, one question or criterion per call | two Claude models with the test's own rules, 12 to 19 answers per batch, mixed and without saying where an answer is from |
| Sample | LongMemEval 500; BEAM 100K to 10M; Memora also a month and a quarter | LongMemEval 150; BEAM only the shortest length; Memora only the week |
| Learning | a hosted model where it is told | our curator of 0.5 billion parameters on the processor. None for LongMemEval |

The reader and the graders are of one family. That could favour the answers. The two graders agree with each other in 377 of 380 grades of LongMemEval, and their means on BEAM and Memora differ by 0 to 3 points, but both could be mild in the same way.

## Where we lead, where we are behind, what can't be said

**Ahead, though with a newer reader:**

- **Memora:** 58 with our large recall, and the best of the six measured systems has 50. With a smaller reader (Claude Haiku 5.5, still newer than their GPT-4o-mini and probably stronger) we have 50 as well. On questions that need sums and comparisons we have 39 with that reader and 52 with Sonnet, the best of theirs 30.

**Level with the best:**

- **LongMemEval with a large recall:** 97 % is where the best published results are (94 to 97), with 12,000 tokens. The sample is a third of the questions, and the assistant's replies are put back by the test's harness.
- **BEAM, against the whole chat:** the same reader does about as well with 8,400 tokens from memory as with the whole chat of about 150,000. The difference is 2 or 4 points and may be chance.

**Behind:**

- **What an agent gets that asks for nothing in particular.** 82 instead of 97 % on LongMemEval, 57 instead of 71 on BEAM, 47 instead of 58 on Memora. No published result that we know was made with so little text: the least is about 1,400 tokens, most use 4,000 to 40,000.
- **BEAM, against the makers' own numbers:** 70 to 72 is below the 73 to 92 that four makers publish, with other readers and other graders. How much of that is the memory can't be told from here.
- **Outdated facts:** the best on "remembering" in Memora has 71 or 72, we have 67, and it is the penalty for outdated facts that costs us most.

**Can't be compared, or wasn't measured:** the longer chats of BEAM (500K to 10M), Memora's month and quarter, any other system with our reader and our graders, and speed or cost.

## What is left, in the order in which a long-lived agent would notice it

1. **A default recall is too small, and doesn't say that there is more.** It costs 11 to 15 points on each of the three tests. The answers are in memory: with 100 memories and 7,000 tokens 98 % of the LongMemEval questions have all their evidence, with 1,000 tokens
   80 %. On BEAM summaries (23 against 53), instructions to follow (46 against 83) and questions over several sessions (45 against 61) suffer most. What to try: a larger default, or a last line such as "40 more memories are related, ask with k = 100". A larger default costs each caller tokens on each question, so that is a decision and not only a fix.
2. **Finished tasks and replaced values are still told as if they held.** On Memora half of what an answer should leave out is in it. The newer fact mostly comes back too, but nothing connects the two. Over years this grows: [after a simulated year](../../../../docs/plans/v2.2-facts-that-change-again.md) 47 of 114 changed facts keep an old value.
3. **Nothing comes back though memory knows it.** For 20 of the 360 BEAM questions with an answer the answer check returns nothing, and 15 of them are over several sessions or summaries. A reader gets 0 points there, and about 60 with a large recall. An agent takes it for "I was never told".
4. **A memory doesn't say when it was told.** With the date in front, questions about times gain 8 points on BEAM, and Memora as a whole 4 to 6. It isn't free: over all of BEAM nothing is gained, since questions that memory can't answer lose 8 to 10 points there. With 40 questions of each kind both may partly be chance. So try it on the blind sets first.
5. **One of ten small items is never learned,** so sums are wrong. An agent that keeps accounts notices it, one that keeps facts hardly.
6. **What the assistant itself said** is found for 12 or 13 of 17 questions, by default for 9.

Summaries (54) and the order of events (52) are low on BEAM as well, but the same reader has only 44 and 64 with the whole chat, so memory is only part of the cause.

## How to repeat it

One script does it: [`right_answers.py`](../../../../tools/public-tests/answers/right_answers.py). Its first lines name the folders that it needs. The instructions for the agents that [answer](../../../../tools/public-tests/answers/reader.md) and [grade](../../../../tools/public-tests/answers/grader.md)
stand next to it.

1. Let memory learn and answer, as on [the page of the two tests](../beam-and-memora/README.md#how-to-run-it). The answer files now hold the text that an agent would see. After a change in recall alone, `--ask-again` on kept stores takes minutes.
2. `prompts beam RUN FOLDER WAY CHATS` or `prompts memora RUN FOLDER WAY` writes the prompts with the test's own wording. `WAY` counts from 0, the default recall.
3. `tasks RUN 20` says which reader gets which prompts. Each reader is a fresh agent.
4. `judge TAG SEED 12 RUN...` mixes the answers for the graders, without saying where they are from. Put the runs that are to be compared into one call.
5. `score TAG GRADER`. It names the items that a grader left out. One of ours skipped 68 without a word.

Graders repeat well: the same 280 BEAM answers graded a second time, by new graders, gave means that differ by 0.1 and 0.4 points. Two runs of readers were not compared here. In [round 52](../longmemeval/round52/README.md) they differed by 1 or 2 of 118.
