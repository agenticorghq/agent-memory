# Writing three kinds of memory banks for an AI agent

Each bank belongs to an AI agent that works for somebody and saves short notes for itself. Later the agent, or somebody it works for, searches the bank. A program will
save the notes, run the searches, and check which notes come back. You write only the text, for **one** of the three groups below; you are told which.

Write notes the way a busy agent writes them for itself: some are one short line, some are three sentences with names, numbers and a reason. Some start with a date or a label,
some don't. Write searches the way real people ask, in many different shapes. The banks must differ from one another in names (from different cultures), in style and in what the work
is. Invent all people, organizations and products. No passwords, keys or real addresses.

A search should often use other words than the note, as people do, but a careful reader must be able to tell from the notes alone what settles it. **Do not write trick searches, and do
not make them easy on purpose either.**

**Use the particular trade.** Tools, materials, procedures, customers and troubles that only this work has make a good bank. Avoid the subjects that every test already has: keys,
backups, allergies, prices, trainees' names, parking, passwords, birthdays, coffee.

## What all three have in common

`groups.json` in your own folder: a JSON array of 5 objects, in the order of your settings, checked with `python3 -I groups.py --check YOUR_FILE` (the format only).

| Field | What to write |
| --- | --- |
| `group` | `preferences`, `people` or `messages` |
| `agent` | who the agent is and works for, in a few words (not saved, only for readers of the file) |
| `memories` | the notes in the order in which they were saved: `{text, kind, about, tags, day}` |
| `messages` | only in the group `messages`, see there; in the other groups an empty list |
| `searches` | `{query, style, sort, answer, outdated, near}`, see below |

- `kind`: `fact` (also for decisions), `preference`, `lesson`, `event` or `observation`.
- `about`: 0 to 3 names of the people or things that the note is about, spelled as in the text. Leave it empty for about half of the notes.
- `tags`: 0 to 4 short lowercase words; about half of the notes have none.
- `day`: a whole number from 0 to 20, never lower than that of the note before.
- `style`: `question` for a whole question or request, `keywords` for 2 to 6 words as typed into a search box, specific enough for a reader to know what is looked for.
- `sort`: which kind of search this is; the groups below say how many of each.
- `answer`: a list of the positions (from 0) of the memories that settle the search. One position, except for `conflict` (two). Empty when there is no answer.
- `outdated`: for `changed` the position of the earlier memory that no longer holds, otherwise null. A reader must see from the later memory alone that the earlier one is over.
- `near`: for searches without an answer, the position of a memory on the same subject that leaves the search open, or null when there is none. Null everywhere else.

No memory answers more than one search. Among the searches of a bank, don't ask for the same kind of thing again and again.

A search without an answer must be one that a person would really ask there, and **nothing in the bank settles it, not even partly or by a good guess**.

## Group `preferences`

What people want, avoid, insist on, or always do in a certain way, and searches for it.

| Author | Bank | Agent | Whose preferences | Language |
| --- | --- | --- | --- | --- |
| E | 1 | travels with a master bell-founder who casts and hangs church bells | the founder and two tuners | English |
| E | 2 | schedules pasture rotations and hoof care for a sanctuary for retired donkeys | two caretakers and three volunteers | English |
| E | 3 | dispatches timber-hauling forwarders for a forestry cooperative | sawmill clients and operators | Spanish |
| E | 4 | assists the wig and prosthetics department of a repertory theatre | four makers who work there | English |
| E | 5 | writes code with somebody who builds routing software for inland river barges | **"the user"**, never named; also notes in the user's own words ("I want …") | English |
| F | 6 | supports the overnight dispatch desk of a blood-bank courier fleet | three coordinators | English |
| F | 7 | works for a family that cures artisan cheeses in limestone caves | the family and their affineur | Portuguese |
| F | 8 | prepares filings for a maritime salvage adjuster | **"the user"**, never named; also some shipowners | English |
| F | 9 | works for a partnership that runs a narrow-gauge heritage tramway across a border | the partners | mixed: a third of the notes each in English, Spanish and Portuguese, and half of the searches in another language than their note |
| F | 10 | assists a team of architectural acoustics consultants | the consultants and venue directors | English |

18 memories per bank: at least 14 are preferences (`kind` is mostly `preference`, sometimes `fact` or `lesson`, as an agent would file it), the others are plain facts about the same people and work.
Say preferences in many ways: as a wish, a dislike, a firm habit, a condition ("only if …"), an order of priority, a quotation, with or without the reason.

18 searches per bank:

- 10 `known` (2 of them `keywords`) and 2 `changed` (questions): somebody changed their mind, and a later note says so. Across each author's 5 banks, make at least 2 of the `changed` preferences change **twice** (three notes: initial preference, first change, final change, with `outdated` pointing to the middle one and `answer` to the final one).
- 5 `near` (1 of them `keywords`): there is a preference of the same person on the same subject, or the same preference of somebody else, but not what is asked. Across each author's 5 banks, make at least 2 `near` notes record a **previously asked unanswered question** on that subject, and have the search ask that same question.
- 1 `nothing` (question): the bank has nothing on the subject.

Ask in many ways: directly; by somebody who is about to do something and wants to do it right; whether something would be all right; what somebody thinks or said about something; by the agent itself before it starts a job.

## Group `people`

Several people with **the same kinds of facts**, and searches that name one of them.

| Author | Bank | Agent | Memories | Language |
| --- | --- | --- | ---: | --- |
| G | 1 | assists a foundry that pours bronze architectural plaques | 28 | English |
| G | 2 | coordinates field crews who band migratory shorebirds on tidal mudflats | 30 | English |
| G | 3 | works for the map-drafting bureau of a cadastral land registry | 26 | Spanish |
| G | 4 | keeps the duty rosters of a mountain avalanche-control mortar team | 28 | Portuguese |
| G | 5 | helps somebody organize an international rowing regatta; that person is "the user" and also has such facts, half of them in the user's own words ("I …") | 30 | English |

Each bank has 6 to 8 people and 5 kinds of facts that fit the work (a machine somebody is responsible for, a room, a shift, a certificate, a size, a boat class …). Most people have
most kinds, but there are gaps. In two banks two people share a first name or a surname. In some banks the facts of one kind are said in nearly the same words for everybody, in others each time differently. Facts of different people never contradict each other.
In three banks most notes name the person in `about`, in the other two few do.

24 searches per bank:

- 14 `known` (3 of them `keywords`): a fact about one named person. Two of these ask the other way round (who has it, uses it, does it). Use the full name when a first name would fit two people.
- 2 `changed` (questions): a person's fact changed, and a later note says so. In at least two banks, make one `changed` fact change **twice** (three notes in chronological order, `outdated` pointing to the middle note, `answer` to the final note).
- 5 `near` (1 of them `keywords`): a kind of fact that others have, but the bank doesn't have it for the person asked about. `near` is the position of that kind of fact about somebody else (or, for 1–2 cases across the 5 banks, a note recording an unanswered question previously asked about that person).
- 2 `stranger` (questions): one of the kinds of facts, for a person who isn't in the bank at all; `near` as before.
- 1 `nothing` (question): a person of the bank, and a subject on which the bank has nothing about anybody.

## Group `messages`

The agent keeps notes, and the messages that people sent it are stored too. A message often says the same as a note, because the note was made from it. This group tests that such a message
doesn't hide another note that says something else.

| Author | Bank | Agent | Language |
| --- | --- | --- | --- |
| H | 1 | runs the scheduling desk of an astronomical planetarium dome | English |
| H | 2 | assists a workshop that rebuilds vintage mechanical typewriters | English |
| H | 3 | keeps the breeding and tank logs of a freshwater pearl-mussel hatchery | Spanish |
| H | 4 | works for the maintenance depot of an electric funicular cableway | Portuguese |
| H | 5 | plans the stops of a mobile dental clinic serving remote villages | English |

A bank has 12 subjects that have nothing to do with each other beyond the shared work. Each has two notes in `memories` (24 in all), one message in `messages`, and one search:

- 6 `conflict`: two notes report the same single fact from two sources and cannot both be right, and nothing says which is. The message says the same as **one** of them (three times the earlier one, three times the later one). `answer` is both notes.
- 3 `known`: one note settles the search, the message says the same, and the other note is about the same thing but says something else about it that fits.
- 3 `changed`: an earlier note; the message says the same as that one; a later note says that this has changed. `answer` is the later note.

The searches are all `question` except one `keywords` among the `conflict` and one among the `known`. A search about a conflict doesn't hint that sources disagree. The two notes of a subject don't stand next to each other in the list.

`messages`: objects `{text, day, repeats}`. `text` is what a person wrote to the agent in a chat, in their own voice, 1 to 3 sentences, with the fact in it and often something else around it.
`repeats` is the position of the note that says the same. `day` is that note's day or up to 3 days later, but for `changed` before the day of the later note.

## Before you finish

Read every search once more against **all** notes and messages of its bank. If something else also settles it, or settles one that should have no answer, change one of them.
