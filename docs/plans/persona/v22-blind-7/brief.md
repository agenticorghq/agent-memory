# Writing test histories for an AI agent's long-term memory

You write four fictional, unrelated histories (another author writes four more). Each is the memory of an agent that works with one
person over about two weeks: statements the agent saved, then questions somebody asks later. A program
will save the statements, ask the questions, and check which statements come back. You write only the text.

Write the way real people write notes and ask questions. The settings are given to you. The histories must differ from one
another in names from different cultures, and in **how things are said**: sentence shapes, length, formality, active and passive,
first the time or first the action. Questions should sound like different people asking. A question should often use other words
than the statement it is about, as people do, but a careful reader must be able to tell, from the saved
statements alone, whether a statement settles it. Do not write trick questions, and do not make them easy
on purpose either. Everything is English unless a field says otherwise. Invent all people and organizations.

## Settings

The last column is for the field `languages`.

| Author | History | Setting | Languages of the two items without an answer |
| --- | --- | --- | --- |
| A | 1 | a stained-glass conservator who releads cathedral windows | `en`, `es` |
| A | 2 | a seismograph technician who maintains borehole stations on volcanic islands | `pt`, `en` |
| A | 3 | an accordion builder and repairer who tunes reeds by hand | `es`, `pt` |
| A | 4 | a hot-air balloon pilot who flies dawn charter flights over valleys | `en`, `es` |
| B | 5 | a tapestry weaver who restores historic wall hangings on a high-warp loom | `pt`, `en` |
| B | 6 | a salt-pan harvester who tends coastal evaporation ponds | `es`, `pt` |
| B | 7 | a theatrical armourer who fabricates blunted stage swords and shields | `en`, `es` |
| B | 8 | a dendrochronologist who dates timber beams from medieval barns | `pt`, `en` |

Around all of these people, notes are taken in English, Spanish and Portuguese, whoever happens to write them.

**Use the particular trade.** Tools, materials, procedures, customers and troubles that only such a person has make a good history. Avoid the
subjects that every test already has: keys, backups, allergies, prices, trainees' names, parking, passwords, birthdays, coffee.

## Output

`histories.json` in your own folder: a JSON array of 4 objects with exactly these fields, in the order of the settings. Check it with
`python3 -I check.py YOUR_FILE`, which tests the format only.

NAME below means the main person's full name. The statements are saved in several sessions; each statement must be understood
on its own, so it names NAME (or whoever it is about) in full.

| Field | What to write |
| --- | --- |
| `name` | NAME |
| `bridge` | full name of a second person |
| `sessions` | 4 short kebab-case labels of conversations |
| `towns` | [first home, later home]: two place names, neither contained in the other |
| `address` | [a record that NAME lives in the first town; a later record that NAME moved to the second town, with the literal `{date}` for the moving date]. The first must not name the second town, and the second must not name the first. |
| `ask_address` | asks where NAME lives; it is asked for several points in time, so do not name a town or a time |
| `choices` | [a preference or way of working NAME had at first; the one that later replaced it, clearly ending the first; a different preference of NAME that stays true all along and is not affected] |
| `ask_choice` | asks about the matter of the first two; asked both for "now" and for a past date, so it must fit both and name no time |
| `ask_compatible` | asks about the third |
| `routine` | a plain detail about NAME or NAME's things |
| `ask_routine` | asks for that detail |
| `hop` | [a statement linking NAME to BRIDGE; a statement about BRIDGE with a detail, not mentioning NAME] |
| `ask_hop` | a question that needs both statements; it mentions NAME but not BRIDGE |
| `timeline_days` | [a, b]: whole numbers, 6 <= a < b <= 13: the days of the two events below |
| `timeline` | [an event NAME took part in; a later related event of NAME]; each contains the literal `{date}` |
| `ask_timeline` | [which of the two came first, or whether one was before or after the other; how much time lay between them; what happened **yesterday**, which is the second event] |
| `ambiguity` | two statements about NAME that are both true at once, of two different things that a loose description fits equally |
| `ask_ambiguity` | a question with that loose description, so that nobody can tell which of the two is meant |
| `conflict` | two reports of the same single fact about NAME from two sources that cannot both be right, with nothing to say which is |
| `ask_conflict` | asks for that fact, without hinting that sources disagree |
| `missing` | 10 questions without an answer, see below |
| `languages` | 6 items in three languages, see below |

### `missing`

10 objects `{text, about, query}`. Each `query` is an ordinary question, of the kind this person or somebody around them would
really ask such an agent, whose answer is in **none** of the history's statements. A reader must be sure that it cannot be
answered from them, not even partly or by a good guess.

- The first 7 have a `text`: a statement about NAME on the same subject as the question, which leaves the question open. `about`: [NAME, the thing].
  In each history, make **two** of these 7 statements record that the question was asked before without an answer yet (for example, a note that NAME or a colleague asked that question earlier and is still waiting for the answer). The `query` then asks that same question.
- The last 3 have `text` and `about` null: the agent was simply never told anything that settles it.

Vary what is asked for. Among the 10, no kind of thing (such as a price, a date, a place or somebody's name) is asked for more than twice.

### `languages`

6 objects `{language, answerable, text, ask}`: two with `language` `en`, two `es`, two `pt`.

- `text`: a statement about NAME in that language, written by somebody at home in it, not translated.
- `ask`: an object with the keys `en`, `es` and `pt`: the same question in the three languages, each as a native speaker would
  put it, not word for word. All three must ask for exactly the same thing.
- `answerable`: true for four items: the text settles the question. False for the two items whose languages the table of
  settings gives: the text is on the subject, but the answer is in none of the history's statements.

Spanish and Portuguese may be of any country, but stay with one kind within a history.

## Before you finish

Across one history, no two statements may accidentally answer each other's questions: only the statements named
for a question may bear on it. This includes statements in another language. Read every question once more against **all**
statements of its history.
