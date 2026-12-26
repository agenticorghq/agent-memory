# Writing small memory banks of working AI agents

You write five fictional, unrelated memory banks (another author writes five more). Each belongs to an AI agent that does real
work for somebody and has saved a few short notes for itself: about projects, servers, people, decisions and preferences. Later the
agent searches its bank. A program will save the notes, run the searches, and check which notes come back. You write only the text.

Write notes the way a busy agent writes them for itself: some are one short line, some are three sentences with names, paths, versions,
numbers and a reason. Some start with a date or a label, some don't. The banks must differ from one another in names, in style and in
what the work is. Invent all people, organizations, products and host names; public tools (such as Postgres or GitHub) may
keep their names. No passwords, keys or real addresses.

## Banks

| Author | Bank | Agent | Memories | Tags | Language |
| --- | --- | --- | ---: | --- | --- |
| C | 1 | helps a small ceramics cooperative track kiln schedules and wholesale orders | 5 | all | English |
| C | 2 | manages CI pipelines and build runners for a mobile game studio | 9 | half | English |
| C | 3 | coordinates logistics and equipment rentals for an independent film production office | 13 | all | Spanish |
| C | 4 | maintains the telemetry and firmware pipeline for a fleet of weather stations | 19 | half | English |
| C | 5 | supports the operations lead of a regional cold-chain grocery distributor | 26 | all | English |
| D | 6 | tracks solar inverter telemetry and home battery automation for a rural household | 7 | half | English |
| D | 7 | assists the engineering team of a municipal water treatment utility | 11 | all | Portuguese |
| D | 8 | helps a clinical genomics core facility manage sample tracking and sequencing runs | 16 | half | English |
| D | 9 | coordinates field-service technicians for an industrial refrigeration manufacturer across three countries | 22 | all | mixed, see below |
| D | 10 | helps maintainers of a multi-tenant documentation platform triage issues and releases | 30 | half | English |

Tags: with `all`, every memory has 1 to 4 tags. With `half`, about half of the memories have tags and the others have an empty list.
Tags are lowercase and short, as agents use them: several memories of a bank share some of them.

Bank 9: a third of the notes is in English, a third in Spanish and a third in Portuguese. At least 4 of its 8 searches with an answer, and 2 of its 4
searches without one, are in another language than the note they are about. In the other banks notes and searches have the bank's language.

## Output

`banks.json` in your own folder: a JSON array of 5 objects with exactly these fields, in the order above. Check it with
`python3 -I tools/blind-set/check.py YOUR_FILE`, which tests the format only.

| Field | What to write |
| --- | --- |
| `agent` | who the agent is and works for, in a few words (not saved, only for readers of the file) |
| `memories` | the notes in the order in which they were saved, see below |
| `searches` | 12 searches, see below |

### `memories`

Objects `{text, kind, about, tags, day}`.

- `kind`: `fact` (also for decisions), `preference`, `lesson`, `event` or `observation`. Use at least three kinds in banks of 9 or more.
- `about`: 0 to 3 names of the people, projects or things that the note is about, spelled as in the text. Leave it empty for about half of them.
- `day`: a whole number from 0 to 20, never lower than that of the note before.

The notes of a bank belong together: the same people, servers and projects come up several times, so that several notes are close to each
search and only one settles it. That is what makes a small bank hard to search. Don't add notes that merely fill the bank.

### `searches`

Objects `{query, style, answer, outdated, near}`, 12 per bank.

- **8 with an answer:** `answer` is the position of the memory that settles the search, counted from 0. Exactly one memory does.
- In banks of 9 or more memories, one of the 8 asks for something that has changed: a later note says so (a decision reversed, a server
  moved, a person who left). `answer` is the later note and `outdated` the position of the earlier one. A reader must see from the later
  note alone that the earlier one no longer holds. Everywhere else `outdated` is null.
- **4 without an answer:** `answer` is null, and nothing in the bank settles the search, not even partly or by a good guess. For 3 of them `near` is the position of a
  memory on the same subject that leaves the search open. For the last one `near` is null: the bank has nothing on the subject. Searches with an answer have `near` null.
- `style`: `question` for a whole question, as a person or the agent itself would ask it, or `keywords` for 2 to 6 words, as typed
  into a search box. In each bank 2 of the 8 and 1 of the 4 are `keywords`. Keywords must be specific enough for a reader to know what is looked for.
- No memory is the answer to more than two searches. In banks of 9 or more, the 8 answers are 8 different memories, from all over the list.

A search should often use other words than the note, as people do, but a careful reader must be able to tell from the notes alone
what settles it. Do not write trick searches, and do not make them easy on purpose either. Among the 12 searches of a bank, no kind of
thing (such as a price, a date, a place or somebody's name) is looked for more than three times.

## Before you finish

Read every search once more against **all** memories of its bank. If a second memory also settles it, or settles one that should have no
answer, change one of them.
