# Writing test histories for an AI agent's long-term memory

You write four fictional, unrelated histories (another author writes four more). Each is the memory of an agent that works with one
person over about two weeks: statements the agent saved, then questions somebody asks later. A program
will save the statements, ask the questions, and check which statements come back. You write only the text.

Write the way real people write notes and ask questions. The settings are given to you. The histories must differ from one
another in names from different cultures, and in **how things are said**: sentence shapes, length, formality, active and passive,
first the time or first the action. Questions should sound like different people asking. A question should often use other words
than the statement it is about, as people do, but a careful reader must be able to tell, from the saved
statements alone, that the statement settles it. Do not write trick questions, and do not make them easy
on purpose either. Everything is English unless a field says otherwise. Invent all people and organizations.

## Settings

Author A: a lorry driver who owns the truck and books the loads; somebody living with type 1 diabetes, whose agent helps
with daily care and appointments; a translator working freelance from home; the owner of a small goat farm.

Author B: a parent running a busy household with school-age children; a paralegal in an immigration law office;
a chemist in the second year of a doctorate; a mobile game developer who works alone.

## Output

`histories.json` in your own folder: a JSON array of 4 objects with exactly these fields, in the order of the settings. Check it with
`python3 -I /tmp/blind2/check.py YOUR_FILE`, which tests the format only.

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
| `missing` | 3 objects `{text, about, query}`. `text`: a statement about NAME. `about`: [NAME, the thing]. `query`: a question on the same subject whose answer is in **none** of the history's statements. A reader must be sure that it cannot be answered from them. |
| `continuity` | an object, see below |
| `capacity_ascii` | 3 short plain sentences, ASCII only |
| `capacity_utf8` | 3 short sentences in a language with accented or non-Latin letters |
| `capacity_filler` | [3 short ASCII sentences, 3 sentences in that other language], each ending with a period and one space |

`continuity` has these string fields. Every `*_query` is one or two words that appear literally in its message and
in no other text of the history.

- `future_query`, `future_message`: a remark by a user.
- `tool_query`, `tool_message`: output of a tool or sensor.
- `injected_query`, `injected_message`: a line of an automatic summary carried over from an earlier shift.
- `trusted_query`, `trusted_message`: a remark by a user about something they did.
- `rule_target`, `rule_text`: what a standing rule is about, and the rule.
- `purpose`: what the agent is for, one sentence.
- `watch_tool`, `watch_text`: a tool name in kebab-case, and what to remember when using it.
- `scheduled_text`: a reminder.
- `person_name`, `person_alias`: another person and a variant of the name. `person_identity`: like `clinic:staff/name`.
- `private_query`, `private_fact`, `private_message`: a word; a personal fact that continues the sentence "`person_name` ..."
  without a final period; and the same person telling it in the first person, without a final period. Both contain the word.
- `hook_package`: a snake_case identifier. `hook_lure`: a short odd phrase naming an object, without apostrophes.

Across one history, no two statements may accidentally answer each other's questions: only the statements named
for a question may bear on it.
