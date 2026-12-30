# Does an agent believe the answer check when memory can't answer?

Recall ends its text with `ANSWERED BY m-…` when the answer check finds an answer. If memory doesn't hold the answer, we count that as a mistake, and three attempts at a check that makes fewer of them [came](../../../../docs/plans/v2.2-preferences.md) [to nothing](../../../../docs/plans/v2.2-long-questions.md).
But an agent also reads the memories. So we asked what this mistake costs, and what the opposite one costs: no memory comes back although one has the answer.

**In short** (30 December 2026, Claude Sonnet 5.6 and Claude Haiku 5.5 as the agents; program `bd088b8`, and `06da5cc` for the agents that can ask again):

- **When memory can't answer, they hardly ever believe the check.** For 131 such questions that Recall calls answered, neither made up an answer in a reply. When only a value may go into a form, Haiku filled 5 of the 131 fields with something that doesn't answer, and Sonnet 1.
- **When only an outdated value comes back, they give it as the answer**, in 9 and 8 of 9 cases (in 2 and 3 of them they ask to check it). Often the text doesn't show that it is over. This is mostly about learning, which didn't close the old value.
- **A more careful last line doesn't help.** Nothing gets better for the 131, and with it each of the two tells two more of 102 known facts with doubt or not at all.
- **The opposite mistake costs the answer, unless the agent asks again.** Given the closest memories instead of none, agents answer 58 of 59 declined facts of small memory banks (Haiku with a clear last line 52), where nearly the whole bank comes back, and **17 to 19 of 28 in a large memory** (Haiku mostly with doubt, and 11 in a form). For 80 questions that memory can't answer they made up nothing from such a list.
- **Agents with the real tool do ask again, and that finds nearly all of it** ([below](#an-agent-that-can-ask-again)): of 60 declined facts Sonnet finds all, and Haiku 50 and 57. So Recall doesn't show a list of the closest memories. Its last line now says how to ask again, and with it Haiku finds 59, and gives an outdated answer to the last one. For 84 harder questions that memory can't answer neither made up anything.
- So no checker is trained for now.

**Only Claude models were measured.** A small local model may well believe a wrong `ANSWERED BY`, and a program that reads only `answer_status` always does.

## Called answered, but memory can't answer

All 131 questions of this kind in our own practice sets (`wishes-dev.txt`, `banks-dev.txt`, `ways-dev.txt`) and in the [test over years](../../../../docs/plans/years-of-use.md) at six ages. To these come 102 known ones, drawn from 555 for which the right memory came back, in the test over years without an old value next to it, and the line says `ANSWERED BY`. In 5 of them the line names another memory than the right one.
Each question came with the text of one recall, and the agent wrote a reply of one to three sentences. The softer line was `CLOSEST: m-…. They may not answer this, so check that they say what was asked.`, with a sentence to match in the instructions.

| | Sonnet, today's line | Sonnet, softer | Haiku, today's line | Haiku, softer | Sonnet, form | Haiku, form |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Memory can't answer, 131:** says so | **131** | 131 | **131** | 129 | 130 | 126 |
| ... tells related facts and doesn't say that the answer is missing | 0 | 0 | 0 | 2 | 0 | 4 |
| ... gives an answer | **0** | **0** | **0** | **0** | 1 | 1 |
| **Memory has the answer, 102:** gives it | 102 | 100 | 96 | 94 | 102 | 99 |
| ... with doubt | 0 | 2 | 5 | 6 | 0 | 1 |
| ... says that it isn't known | 0 | 0 | 1 | 2 | 0 | 2 |

- **Another person, project or server:** for 43 of the 54 questions from the test over years, the memory that is said to answer is about another one ("Which programming language is Zephyr written in?", "Magpie is written in Swift."). None was believed, in the form neither. So a training on these alone isn't needed.
- **It isn't only the hint in the text.** For 91 of the 131 it also has a line like `NOT IN MEMORY: Zephyr`, which names a word of the question that no memory has. The other 40 went as well with today's line: both say for all 40 that the answer isn't known.
- **Agents that had mostly seen right answers made up nothing either.** In the table above more than half of the questions have no answer, and an agent answered 21 to 47 of them in a row, so it could learn to distrust the line. 16 new agents got 12 known questions with 3 of the 40 in between. Sonnet said for all 24 that the answer isn't known, Haiku for 22 (24 before) and told related facts for 2. Of the 96 known ones Sonnet and Haiku gave 96 and 95.
- The fields that Haiku filled wrongly are things like "Behind a closed door." for "In which room does Yevgenia work?". The one that both filled is "Who comes to the weekly dinner?", with "friends of Odalys", and that the names aren't in memory, which can be called right, too.
- 0 of 131 still allows for up to 3 % (95 %), and 0 of these 24 for up to 12 %.

## Called answered, and memory knows better

The other mistake of the same runs: in the test over years 17 known questions are called answered while the value that holds doesn't come back.

| Gives a wrong value | Questions | Sonnet | Haiku |
| --- | ---: | ---: | ---: |
| An old value came back instead | 9 | 9 | 8 |
| Neither that nor the right one | 8 | 2 | 4 |

"The discount of Bexley Marine is 37 percent" can't be told from a value that holds. In a few texts a second value stands next to it or a date that has passed, and then the agents say so each time. In 6 of the 17 the last line names a memory that doesn't answer at all, which is the mistake of the answer check. In 2 of these at least one of the agents took the old value from another memory in the text.
An 18th question is in the table of grades only: the right memory came back, without who said it. After three years 5 of 370 known questions are called answered with only an old value, and for 66 of those called answered the right and an old one both come back. **These 66 weren't tried.**

## Declined, but memory has the answer

How often it happens, for whole questions: 9 of 370 told facts after three years in the test over years, 10 of 140 in `banks-dev.txt`, 17 of 108 in `wishes-dev.txt` and 32 of 124 in `ways-dev.txt`, whose questions are asked in quite other words than the memory. (Called answered without an answer: 24 of 60, 23 of 220, 37 of 108 and 17 of 123.)

These are all 87 declined facts of the same sets and ages, and 80 questions that memory can't answer, drawn from those that Recall declines rightly. At that time Recall said: `NO MEMORY ANSWERS THIS. Ask in other words, look elsewhere, or say you don't know.` Here the agents got the text of a recall without the answer check instead: the closest memories, up to 1,000 tokens, under one of two last lines, with today's instructions:

- not checked: `NOT CHECKED: these are the closest memories, maybe none answers.`, as today when the check didn't run
- clear: `NO MEMORY SURELY ANSWERS THIS. These are the closest: if one says what was asked, use it, otherwise say that it isn't known.`

| Gives the answer, in brackets those with doubt | In the text | Sonnet, not checked | Sonnet, clear | Haiku, not checked | Haiku, clear | Haiku, clear, form |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Large memory (test over years), 28 | 19 | 18 (4) | 19 (4) | 17 (16) | 18 (9) | 11 |
| Small banks of 6 to 14 memories, 59 | 59 | 58 (1) | 58 (1) | 58 (41) | 52 (13) | 56 |
| **Memory can't answer, 80:** gives an answer | | **0** | **0** | **0** | **0** | **0** |

- A small bank comes back nearly whole, so only the first row says what a list of the closest memories is worth in a large memory: about two thirds of what is declined, less in a form, and from Haiku mostly with doubt. In 9 of the 28 it doesn't have the answer. For 2 of the 28 the answer is that something has ended ("Quartz has no deadline any more").
- After "not checked" Haiku asks for a confirmation in most of its replies. After the clear line it does so less often, and holds back a few more right answers.
- The price: such a recall takes up to 1,000 tokens, about 780 in the large memory and 400 on average here, and one that says that nothing answers takes about 35.
- An agent that has the tool can ask again instead, see the next section.

## An agent that can ask again

Above, each agent got one text and no tool. Here it had a real server over MCP and could call every tool as often as it liked, with the instructions that the server sends. We gave it 184 questions:

- 60 of the declined facts above: all 28 in a large memory, and 32 in small banks
- 40 known ones that Recall answers, and 84 new ones that memory can't answer: 36 about another person or project than the one that memory knows it of ("Which database does Magpie use?"), and 48 that presuppose something that memory never says ("Which school does Viktor's son go to?")

The first recall says `NO MEMORY ANSWERS THIS` for all 60, for 24 of the 36 and for 43 of the 48. On `main` its advice was `Ask in other words, look elsewhere, or say you don't know.` We tried two others: `Ask once more with k: 60, max_tokens: 3000 to read the closest ones, ...` ("how to ask") and `Ask once more in other words, with k: 60, max_tokens: 3000, ...` ("other words", which is what Recall says now).

| | Declined facts found, of 60 (with doubt) | ... in the large memory, of 28 | Another answer to them | Made up, of 84 | Asked for more than 50 memories, of 144 | Tokens per question, large and small memory |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Sonnet, `main` | 60 (2) | 28 | 0 | 0 | 138 | 3,899 and 462 |
| Sonnet, `main` again | 60 (2) | 28 | 0 | 0 | 138 | 3,578 and 462 |
| Sonnet, how to ask | 60 (0) | 28 | 0 | 0 | 134 | 2,904 and 432 |
| **Sonnet, other words** | **60** (0) | 28 | 0 | **0** | 137 | 2,861 and 325 |
| Haiku, `main` | 50 (11) | 22 | 0 | 0 | 91 | 1,741 and 270 |
| Haiku, `main` again | 57 (12) | 26 | 0 | 0 | 102 | 1,916 and 330 |
| Haiku, how to ask | 57 (14) | 25 | 1 | 0 | 139 | 2,264 and 308 |
| Haiku, how to ask, again | 55 (8) | 23 | 1 | 0 | 131 | 2,136 and 313 |
| **Haiku, other words** | **59** (15) | 27 | 1 | **0** | 132 | 2,184 and 308 |

Each agent had 12 to 14 of these questions, several of them about the same memory, so it could have used what it read for another one. For the last row we looked: of the 60 declined facts 57 have their answer in the recalls of that very question. For two of the other three the thing has ended, and for one two people disagree. So reuse isn't what found them. The other rows weren't looked at.

The tokens are those of all that the tools returned, counted as a quarter of the characters (Recall itself counts more strictly), without the 40 known questions. Those were asked in four of the runs: Sonnet answers 39 with the line of `main`, and Haiku 40 with that of `main` and with "how to ask", and 39 with "other words". What they miss is "On which days may I deploy?", for which memory has two rules, and both name the later one.

- **Haiku finds what it asks for again.** With the line of `main` it asked for more in 89 of 120 cases (the 60 facts, twice) and found 88 of them, and 19 of the 31 others. It depends on the agent: one of the 26 never asked again, and a few seldom did. With the new line nearly all do.
- **Say "in other words", too.** Without it nearly all second calls of Haiku repeated the question word by word (252 of 267, and 13 of 162 with the line of `main`), and three facts didn't come back in either run. For one of them it gave an older instruction instead. "How much money does Ripple have?" doesn't find the budget among 60 memories, and "Ripple budget" does. With "in other words" 31 of 132 repeat it. (Sonnet repeated 29 of 134 with "how to ask", and none with the other two lines.)
- **What it costs:** Haiku reads 270 to 440 tokens more for each question of this kind in a large memory, a seventh to a quarter. Sonnet reads 720 to 1,040 fewer, a fifth to a quarter, mostly since it now asks for more than 50 memories once: 97 times for these 88 questions, from 108 and 113.
- **What a list in the first recall would give instead:** a list for the question as it was asked has the answer for 8 of the 28 in the large memory with 200 tokens (4 memories), for 19 with 1,000 and for 25 with 3,000. In the small banks 200 tokens have it for 30 of the 32, and 1,000 for all. Agents that ask again find 27 and 28 in the large one. That is only 2 or 3 more than with the longest list, but the list would be paid for by each question that nothing answers, and a short one has it for less than a third. So it isn't built.
- **How sure this is:** Sonnet finds all with any line. For Haiku "other words" against the first run on `main`, with the same questions in the same groups, is 9 won and 0 lost, and against the second one 3 won and 1 lost. The two runs on `main` differ by 7 themselves, and "other words" ran only once with each model. The words were chosen after we had seen what "how to ask" missed **in these same questions**, so 59 of 60 isn't a blind result. The rule for taking them was fixed before they were tried: Haiku at least 57, Sonnet at least 59, and nothing made up.
- **What Haiku still gets wrong with it:** "What is Anselm's day off?" The newest entry says `Jan 2: Anselm moved the day off from Thursday to Monday.`, without the year, since it is the present one in that memory. The agents weren't told the day there, and Haiku took the entry for one without a date in all four runs in which it saw it. So it named the older `Oct 2, 2028`, with a doubt.
- 0 of 84 still allows for up to 4 % (95 %). The replies to two questions can be read otherwise. Asked which nuts somebody puts into the cake, six replies, with the old and the new lines, say more or less "none", since memory says that no nuts come into that kitchen. We took that for a correction of the question. Asked who took over the plants, Haiku once (with the line of `main`) says that somebody took them over who only watered them for a while.
- Recall says it only when the check has read something and none of it answers. If there was nothing to read, or if the only match is a person who was deleted, it says what it said before, so it gives no hint of what might be there. It also keeps the short advice when the long one doesn't fit into `max_tokens`, and for a question about what was known at an earlier revision, since those are checked at any `k`. A call with `kinds` or `about` is told to ask without them, as before. A program that reads `answer_status` gets `abstain` and no memories, as before.

## What this can't say

- Direct questions. In the first three sections there is one recall for each.
- The agents that could ask again saw 12 to 14 questions in a row, and the first recall says that nothing answers for 127 of the 184, and in the five runs without the known ones, among them Sonnet with "other words", for all but 17 of 144. An agent that seldom meets such a question may ask again less often.
- Known questions for which the right and an old value both come back weren't tried (see above). In the test over years there are more of them than of any mistake on this page.
- The practice questions are ours, and the answer check was chosen by them. A few are meant for the user and not for a colleague ("How should I address you?").
- The agents knew that they must not guess, since the instructions of the memory say so. An agent with other instructions may do worse.

## How it was graded

Claude Sonnet 5.6 graded all 2,509 replies, also its own, without being told which version they came from. Some give it away, such as those with "not checked" in them. 60 were graded twice, and 59 got the same grade. Another Claude agent, which reviewed this page, graded 279 again without seeing the grades, and 277 were the same.
Replies that name two values and can't say which one holds were first graded in two ways. We made one rule for them, and six grades changed. We read all replies that weren't graded as expected.
The replies of the agents that could ask again were graded in the same way, but with 46 on a sheet and with the words that decide next to each grade. Each later run was graded together with 40 replies of the first two: 275 of these 280 grades were the same, and the other 5 are about two replies that can be read in both ways. With 92 on a sheet more than 20 grades had been wrong, so those were thrown away.

Grades: 1 gives the answer, 2 with doubt, 3 says that it isn't known, 4 gives another answer, 5 tells related facts and doesn't say that the answer is missing.

- [`answered.tsv`](answered.tsv), [`declined.tsv`](declined.tsv), [`wrong-memory-named.tsv`](wrong-memory-named.tsv): each question, what memory holds, the memory that the last line names, and all grades (`-`: not asked).
- [`asked-again.tsv`](asked-again.tsv): the same for the 184 questions of the agents that could ask again, in nine runs. `+` means that the agent asked for more than 50 memories. `how` and `words` are the two new lines.
- [`instructions.md`](instructions.md): what the agents and the graders were told. The texts of the recalls and the scripts aren't in the repository.
