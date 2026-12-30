# Does an agent believe the answer check when memory can't answer?

Recall ends its text with `ANSWERED BY m-…` when the answer check finds an answer. If memory doesn't hold the answer, we count that as a mistake, and three attempts at a check that makes fewer of them [came](../../../../docs/plans/v2.2-preferences.md) [to nothing](../../../../docs/plans/v2.2-long-questions.md).
But an agent also reads the memories. So we asked what this mistake costs, and what the opposite one costs: no memory comes back although one has the answer.

**In short** (30 December 2026, program `bd088b8`, Claude Sonnet 5.6 and Claude Haiku 5.5 as the agents):

- **When memory can't answer, they hardly ever believe the check.** For 131 such questions that Recall calls answered, neither made up an answer in a reply. When only a value may go into a form, Haiku filled 5 of the 131 fields with something that doesn't answer, and Sonnet 1.
- **When memory holds an outdated value and Recall calls it the answer, they believe it**, in 11 and 12 of 18 cases. Nobody can see that from the text. This is about learning, which didn't close the old value, and not about the answer check.
- **A more careful last line doesn't help.** Nothing gets better for the 131, and with it each of the two tells two more of 102 known facts with doubt or not at all.
- **The opposite mistake costs the answer, unless the agent asks again.** Given the closest memories instead of none, agents answer 58 of 59 declined facts of small memory banks (Haiku with a clear last line 52), where nearly the whole bank comes back, and **17 to 19 of 28 in a large memory**. For 80 questions that memory can't answer they made up nothing from such a list.
- So no checker is trained for now. Next we try to show the closest memories when nothing surely answers, and compare that with an agent that simply asks again.

**Only Claude models were measured.** A small local model may well believe a wrong `ANSWERED BY`, and a program that reads only `answer_status` always does.

## Called answered, but memory can't answer

All 131 questions of this kind in our own practice sets (`wishes-dev.txt`, `banks-dev.txt`, `ways-dev.txt`) and in the [test over years](../../../../docs/plans/years-of-use.md) at six ages. To these come 102 known ones, drawn from 555 for which the right memory came back and the line says `ANSWERED BY`. In 5 of them the line names another memory than the right one.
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
- **The text helps.** For 91 of the 131 it also has a line like `NOT IN MEMORY: zephyr`, which names a word of the question that no memory has. The other 40 went as well with today's line: 40 of 40 for both.
- **Agents that had mostly seen right answers did as well.** In the table above more than half of the questions have no answer, and an agent answered 21 to 47 of them in a row, so it could learn to distrust the line. 16 new agents got 12 known questions with 3 of the 40 in between. Sonnet said for all 24 that the answer isn't known, Haiku for 22 and told related facts for 2. Of the 96 known ones Sonnet and Haiku gave 96 and 95.
- The fields that Haiku filled wrongly are things like "Behind a closed door." for "In which room does Yevgenia work?". The one that both filled is "Who comes to the weekly dinner?", with "friends of Odalys", and that the names aren't in memory, which can be called right, too.
- 0 of 131 still allows for up to 3 % (95 %).

## Called answered by the wrong memory, and memory knows better

The other mistake of the same runs: in the test over years 18 known questions are called answered while the right memory doesn't come back. In 9 of them an older value does.

| | Sonnet | Haiku |
| --- | ---: | ---: |
| Gives a wrong value, of 18 | 11 | 12 |
| Says that it isn't known | 6 | 5 |
| Gives the right one, with doubt | 1 | 1 |

"The discount of Bexley Marine is 37 percent" can't be told from a value that holds. What helps is to close old values when the new one is learned.

## Declined, but memory has the answer

How often it happens, for whole questions: 9 of 370 told facts after three years in the test over years, 10 of 140 in `banks-dev.txt`, 17 of 108 in `wishes-dev.txt` and 32 of 124 in `ways-dev.txt`, whose questions are asked in quite other words than the memory. (Called answered without an answer: 24 of 60, 23 of 220, 37 of 108 and 17 of 123.)

These are all 87 declined facts of the same sets and ages, and 80 questions that memory can't answer, drawn from those that Recall declines rightly. Recall says then: `NO MEMORY ANSWERS THIS. Ask in other words, look elsewhere, or say you don't know.` Here the agents got the text of a recall without the answer check instead: the closest memories, up to 1,000 tokens, under one of two last lines, with today's instructions:

- not checked: `NOT CHECKED: these are the closest memories, maybe none answers.`, as today when the check didn't run
- clear: `NO MEMORY SURELY ANSWERS THIS. These are the closest: if one says what was asked, use it, otherwise say that it isn't known.`

| Gives the answer, in brackets those with doubt | In the text | Sonnet, not checked | Sonnet, clear | Haiku, not checked | Haiku, clear | Haiku, clear, form |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Large memory (test over years), 28 | 19 | 18 (4) | 19 (4) | 17 (16) | 18 (9) | 11 |
| Small banks of 6 to 14 memories, 59 | 59 | 58 (1) | 58 (1) | 58 (41) | 52 (13) | 56 |
| **Memory can't answer, 80:** gives an answer | | **0** | **0** | **0** | **0** | **0** |

- A small bank comes back nearly whole, so only the first row says what a list of the closest memories is worth in a large memory: about two thirds of what is declined. In 9 of the 28 it doesn't have the answer.
- After "not checked" Haiku asks for a confirmation in most of its replies. After the clear line it does so less often, and holds back a few more right answers.
- The price: such a recall takes up to 1,000 tokens, about 780 in the large memory and 380 on average here, and one that says that nothing answers takes about 40.
- **Not measured:** an agent that asks again, which today's line tells it to do. In use some of the declined facts are found that way.

## What this can't say

- Direct questions, one recall each. A question that presupposes something false ("When did Ana sell the boat?") wasn't tried, nor a list with 3,000 or more tokens.
- The practice questions are ours, and the answer check was chosen by them.
- The agents knew that they must not guess, since the instructions of the memory say so. An agent with other instructions may do worse.

## How it was graded

Claude Sonnet 5.6 graded all 2,509 replies, also its own, without being told which version they came from. Some give it away, such as those with "not checked" in them. 60 were graded twice, and 59 got the same grade. An independent reviewer graded 132 again, 131 the same.
Replies that name two values and can't say which one holds were first graded in two ways. We made one rule for them, and six grades changed. We read all replies that weren't graded as expected.

Grades: 1 gives the answer, 2 with doubt, 3 says that it isn't known, 4 gives another answer, 5 tells related facts and doesn't say that the answer is missing.

- [`answered.tsv`](answered.tsv), [`declined.tsv`](declined.tsv), [`wrong-memory-named.tsv`](wrong-memory-named.tsv): each question, what memory holds, the memory that the last line names, and all grades (`-`: not asked).
- [`instructions.md`](instructions.md): what the agents and the graders were told. The texts of the recalls and the scripts aren't in the repository.
