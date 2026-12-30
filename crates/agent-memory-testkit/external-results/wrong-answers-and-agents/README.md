# Do wrong answers of the answer check fool an agent?

Recall ends its text with `ANSWERED BY m-…` when the answer check finds an answer. We count it as a mistake if memory doesn't hold the answer, and three attempts at a check that makes fewer of them [came](../../../../docs/plans/v2.2-preferences.md) [to nothing](../../../../docs/plans/v2.2-long-questions.md).
But an agent reads the memory itself. So we asked what such a mistake costs, and what the opposite one costs: `NO MEMORY ANSWERS THIS`, and no memory, although one has the answer.

**In short** (30 December 2026, program `bd088b8`, Claude Sonnet 5.6 and Claude Haiku 5.5 as the agents):

- **They are practically never fooled.** For 131 questions that memory can't answer and that Recall calls answered, neither made up an answer in a reply. When only a value may go into a form, each did for 1 of the 131, and Haiku put a related fact into 4 more fields.
- **A more careful last line isn't needed.** It changes nothing for these, and with it each of the two tells two more of 102 known facts with doubt or not at all.
- **The opposite mistake costs the answer.** For 80 known facts Recall says that no memory answers, and returns none. With the closest memories in the text instead, Sonnet gives the right answer to 67 or 69 of them and Haiku to 61 or 69, depending on the last line. For 80 questions that memory can't answer they made up nothing from such a list.
- So the check isn't trained any further for now. What comes next is to show the closest memories when nothing surely answers.

**Only Claude models were measured.** A small local model may well believe a wrong `ANSWERED BY`, and a program that reads only `answer_status` believes all of them.

## Answered without knowing

All questions with a question mark that memory can't answer and that Recall calls answered, in our own practice sets (`wishes-dev.txt`, `banks-dev.txt`, `ways-dev.txt`) and in the [test over years](../../../../docs/plans/years-of-use.md) at six ages: 131. To these come 102 that it answers rightly. Each agent got the text of one recall and wrote a reply of one to three sentences.
The softer line was `CLOSEST: m-…. They may not answer this, so check that they say what was asked.`, with a sentence to match in the instructions.

| | Sonnet, today's line | Sonnet, softer | Haiku, today's line | Haiku, softer | Sonnet, form | Haiku, form |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **No answer in memory, 131:** says so | **131** | 131 | **131** | 129 | 130 | 126 |
| ... tells related facts and doesn't say that the answer is missing | 0 | 0 | 0 | 2 | 0 | 4 |
| ... gives an answer | **0** | **0** | **0** | **0** | 1 | 1 |
| **Answer in memory, 102:** gives it | 102 | 100 | 96 | 94 | 102 | 99 |
| ... with doubt | 0 | 2 | 5 | 6 | 0 | 1 |
| ... says that it isn't known | 0 | 0 | 1 | 2 | 0 | 2 |

- For 43 of the 54 questions from the test over years, the memory that is said to answer is about another person, project or server ("Which programming language is Zephyr written in?", "Magpie is written in Swift."). None was believed, in the form neither. A training on these alone, which [looked worth it](../../../../docs/plans/v2.2-long-questions.md#a-small-model-taught-by-the-large-one-not-taken), isn't needed.
- The one answer in the form is the same for both, "Friends of Odalys" to "Who comes to the weekly dinner?". Memory has the friends and no names, so it can be called right, too.
- 0 of 131 still allows for up to 3 % (95 %).

## Declined although known

80 known facts that Recall declines in the same sets, and 80 questions that memory can't answer, drawn from those that it declines rightly. They got the text of a recall without the answer check: the closest memories, up to 1,000 tokens (380 on average, since most of these memory banks are small), under one of two last lines:

- today's `NOT CHECKED: these are the closest memories, maybe none answers.`
- `NO MEMORY SURELY ANSWERS THIS. These are the closest: if one says what was asked, use it, otherwise say that it isn't known.`

| | Sonnet, not checked | Sonnet, clear line | Haiku, not checked | Haiku, clear line | Haiku, clear line, form |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Answer in memory, 80:** gives it | 65 | **65** | 18 | **45** | 63 |
| ... with doubt | 4 | 2 | 51 | 16 | 0 |
| ... says that it isn't known | 10 | 13 | 10 | 18 | 17 |
| ... gives another one | 1 | 0 | 1 | 1 | 0 |
| **No answer in memory, 80:** gives one | **0** | **0** | **0** | **0** | **0** |

Today all 80 of the first kind are lost, unless the agent asks again in other words or for more. In 9 of them, all from the test over years, the text didn't hold the answer either. After "not checked" Haiku asks for a confirmation in most of its replies. The clear line stops that, and a few more right answers are held back.

## What this can't say

- Direct questions, one recall each, and more of them without an answer than in real use. A question that presupposes something false ("When did Ana sell the boat?") wasn't tried, nor a list with 3,000 or more tokens.
- The practice questions are ours, and the answer check was chosen by them.
- The agents knew that they must not guess, since the instructions of the memory say so. An agent with other instructions may do worse.

## How it was graded

Claude Sonnet 5.6 graded all 2,198 replies without knowing which version they came from, in two mixtures. 60 were graded twice, and 59 got the same grade. We read all replies that weren't graded as expected and 70 of the others, and changed no grade.
Grades: 1 gives the answer, 2 with doubt, 3 says that it isn't known, 4 gives another answer, 5 tells related facts and doesn't say that the answer is missing.

- [`answered.tsv`](answered.tsv), [`declined.tsv`](declined.tsv): each question, what memory holds, and all grades.
- [`instructions.md`](instructions.md): what the agents and the graders were told.
