# Writing memory banks whose searches mostly have no answer

Each bank belongs to an AI agent that works for somebody and saves short notes for itself. Later the agent, or somebody it works for, searches the bank. A program will
save the notes, run the searches, and check which notes come back and whether the agent rightly says that it doesn't know. You write only the text, for **one** of the two groups below; you are told which.

Write notes the way a busy agent writes them for itself: some are one short line, some are three sentences with names, numbers and a reason. Some start with a date or a label,
some don't. Write searches the way real people ask, in many different shapes: some are five words, about a third are long, with the reason for asking or what the person is about to do.
The banks must differ from one another in names, in style and in what the work is. Invent all people, organizations and products. No passwords, keys or real addresses.

A search should often use other words than the note, as people do, but a careful reader must be able to tell from the notes alone what settles it, or that nothing does. **Do not write trick searches, and do
not make them easy on purpose either.** The searches without an answer are the main point: they must be as ordinary as the others, and a reader must not be able to tell from their wording which kind they are.

**Use the particular trade.** Tools, materials, procedures, customers and troubles that only this work has make a good bank. Avoid the subjects that every test already has: keys,
backups, allergies, prices, trainees' names, parking, passwords, birthdays, coffee and tea habits, seats on trains and planes, meeting times, e-mail against phone, transport to work, rooms, lockers, shirt or shoe sizes, languages spoken.

**Names.** Use full names from the parts of the world that you are given, and uncommon ones: write down the first ones that come to mind and then take others. Don't use the first names Tomasz, Henrik, Devon, Owen, Nadia, Declan, Siobhan, Kenji, Maren,
Lucía, Tariq, Callum, Priya, Mateo, Claire, Rafael, Elena, Marek, Amara, Ingrid, Sofia, Yusuf, Aisha, Marta, Diego, or the surnames Okafor, Lindqvist, Lindholm, Haddad, Kowalski, Nakamura, Osei, Chen, Patel, Silva, Vance. No name appears in two of your banks.

## The file

`groups.json` in your own folder: a JSON array of your banks, in the order of your settings, checked with `python3 -I groups.py --check YOUR_FILE` (the format only).

| Field | What to write |
| --- | --- |
| `group` | `preferences_open` or `people_open` |
| `agent` | who the agent is and works for, in a few words (not saved, only for readers of the file) |
| `memories` | the notes in the order in which they were saved: `{text, kind, about, tags, day}` |
| `messages` | an empty list |
| `searches` | `{query, style, sort, answer, outdated, near}`, see below |

- `kind`: `fact` (also for decisions), `preference`, `lesson`, `event` or `observation`.
- `about`: 0 to 3 names of the people or things that the note is about, spelled as in the text. Leave it empty for about half of the notes.
- `tags`: 0 to 4 short lowercase words; about half of the notes have none.
- `day`: a whole number from 0 to 20, never lower than that of the note before.
- `style`: `question` for a whole question or request, `keywords` for 2 to 6 words as typed into a search box, specific enough for a reader to know what is looked for.
- `sort`: which kind of search this is; the groups below say how many of each. Mix the sorts in the list.
- `answer`: a list with the position (from 0) of the memory that settles the search. Empty when there is no answer.
- `outdated`: for `changed` the position of the earlier memory that no longer holds, otherwise null. A reader must see from the later memory alone that the earlier one is over.
- `near`: for every search without an answer except `nothing`, the position of the memory that comes closest and yet leaves the search open. Null everywhere else.

No memory answers more than one search. Among the searches of a bank, don't ask for the same kind of thing again and again, and don't let one memory be `near` for more than two.

A search without an answer must be one that a person would really ask there, and **nothing in the bank settles it, not even partly or by a good guess**. Would a careful colleague who has read all the notes say "I don't know,
I have to ask"? Only then it is right. If the colleague would say "probably yes, because …", change it.

## Group `preferences_open`

What people want, avoid, insist on, or always do in a certain way, and searches for it.

| Author | Bank | Agent | Whose preferences | Language | Names from |
| --- | --- | --- | --- | --- | --- |
| A | 1 | works for a house that buys and blends teas | the head taster and three blenders | English | Sri Lanka, Wales, Estonia |
| A | 2 | assists a workshop that restores carousel horses and other fairground figures | four restorers | English | Belgium, Philippines, Iceland |
| A | 3 | works for a workshop that builds flamenco guitars | the two luthiers and three guitarists who order from them | Spanish | Andalusia, Peru, Armenia |
| A | 4 | writes code with somebody who builds software for the inspection of lifts | **"the user"**, never named; also notes in the user's own words ("I want …") | English | for the few others: Finland, Ghana |
| A | 5 | works for a cooperative that grows and dries saffron and herbs, with members on both sides of a border | five members | mixed: a third of the notes each in English, Spanish and Portuguese, and half of the searches in another language than the note they are closest to | Iberia, Morocco |
| B | 6 | assists a workshop that makes hand-painted globes | the owner and three makers | English | Scotland, Vietnam, Slovenia |
| B | 7 | goes on expeditions with a team that records the sounds of wild animals | four recordists | English | Kenya, New Zealand, Lithuania |
| B | 8 | plans the harvest for a company that strips cork oaks | the foreman, two strippers and two landowners | Portuguese | Alentejo, Cape Verde |
| B | 9 | helps somebody who edits a dictionary of dialects | **"the user"**, never named; also three contributors | English | Ireland, Switzerland |
| B | 10 | works for a company that dresses shop windows | the two designers and three clients | English | Lebanon, Denmark, South Korea |
| C | 11 | assists a contractor that brings down chimneys and towers with explosives | the blaster and three colleagues | English | South Africa, Serbia, Canada |
| C | 12 | assists the workshop of a hat maker | the milliner, two makers and two customers | English | Ethiopia, France, Hungary |
| C | 13 | plans the work of a troupe of film stunt performers | five performers | Spanish | Mexico, Chile, Basque Country |
| C | 14 | works in a laboratory that frees fossils from rock | **"the user"**, never named, and also notes in the user's own words; two preparators | English | Mongolia, Argentina |
| C | 15 | assists a school that trains guide dogs | four trainers | English | Netherlands, Jamaica, Turkey |
| D | 16 | works for a workshop that paints and fires wall tiles | the two owners and three painters | Portuguese | northern Portugal, Bahia |
| D | 17 | prepares sales for an auctioneer of antique maps | **"the user"**, never named, and three collectors | English | Austria, Malaysia |
| D | 18 | supports a team that coaches swimmers who cross straits | the coach and four swimmers | English | Croatia, Tonga, Norway |
| D | 19 | assists a firm that thatches roofs with reed | the master thatcher and three thatchers | English | Romania, Cornwall, Japan |
| D | 20 | works for an association that marks and mends a long-distance path across two borders | five volunteers | mixed, as bank 5 | Galicia, Minho, Pyrenees |

20 to 24 memories per bank: at least 16 are preferences (`kind` is mostly `preference`, sometimes `fact` or `lesson`, as an agent would file it), the others are plain facts about the same people and work.
Say preferences in many ways: as a wish, a dislike, a firm habit, a condition ("only if …"), an order of priority, a quotation, with or without the reason.

28 searches per bank:

- 9 `known` (2 of them `keywords`) and 1 `changed` (question): somebody changed their mind, and a later note says so.
- 8 `near` (2 of them `keywords`): the bank has a preference of **the same person** on the same subject, but not what is asked. Another detail, another occasion, another material, the reason, how much, who else knows, what instead: vary it.
- 6 `other` (1 of them `keywords`): the bank has just that preference for **somebody else**, and nothing that says it for the person asked about. In the banks with "the user", the somebody else may be a contributor, a client or the team.
- 4 `nothing` (1 of them `keywords`): a preference on a subject of which the bank has nothing.

Ask in many ways: directly; by somebody who is about to do something and wants to do it right; whether something would be all right; what somebody thinks or said about something; by the agent itself before it starts a job.

## Group `people_open`

Several people with **the same kinds of facts**, and searches that name one of them.

| Author | Bank | Agent | Memories | Language | Names from |
| --- | --- | --- | ---: | --- | --- |
| E | 1 | keeps the flying list of a club for gliders | 30 | English | Poland, Zimbabwe, Brittany |
| E | 2 | assists the crew that prepares historic racing cars | 32 | English | Italy, Australia, Latvia |
| E | 3 | works for the auction hall of a fish market | 28 | Spanish | Canary Islands, Colombia |
| E | 4 | helps somebody who leads the winter crew of a polar station; that person is "the user" and also has such facts, half of them in the user's own words ("I …") | 34 | English | Chile, Russia, India |
| F | 5 | assists a laboratory that composes perfumes | 30 | English | Tunisia, Germany, Thailand |
| F | 6 | keeps the logs of the crew of a tunnel boring machine | 28 | Portuguese | Azores, Angola |
| F | 7 | coordinates the arbiters of a chess federation | 32 | English | Georgia, Uruguay, Wales |
| F | 8 | helps somebody who restores a drained peat bog with volunteers; that person is "the user" and also has such facts, half of them in the user's own words | 34 | English | Ireland, Nepal, Czechia |
| G | 9 | works for a house that makes subtitles for films | 30 | English | Iran, Greece, Senegal |
| G | 10 | works for the hall where a mint strikes medals and coins | 28 | Spanish | Paraguay, Asturias |
| G | 11 | keeps the plans of a team that inspects dams | 28 | Portuguese | Mozambique, Trás-os-Montes |
| G | 12 | assists a federation of brass bands on both sides of a border | 32 | mixed: a third of the notes each in English, Spanish and Portuguese, and half of the searches in another language than the note they are closest to | Valencia, Madeira, Yorkshire |

Each bank has 7 to 9 people and 5 kinds of facts that only this work has: not a room, a shift or a certificate, but what these people really have, look after, are known for, or were given to do. Most people have
most kinds, but there are gaps. In two of your banks two people share a first name or a surname. In some banks the facts of one kind are said in nearly the same words for everybody, in others each time differently. Facts of different people never contradict each other.
In half of your banks most notes name the person in `about`, in the others few do.

34 searches per bank:

- 11 `known` (3 of them `keywords`): a fact about one named person. Two of these ask the other way round (who has it, uses it, does it). Use the full name when a first name would fit two people.
- 1 `changed` (question): a person's fact changed, and a later note says so.
- 9 `near` (2 of them `keywords`): a kind of fact that others have, but the bank doesn't have it for the person asked about. `near` is the position of that kind of fact about somebody else.
- 6 `detail` (1 of them `keywords`): the bank has a fact of the kind for this person, but not the detail that is asked for: since when, from whom, why, how many, what comes next … `near` is the position of that fact.
- 4 `stranger` (1 of them `keywords`): one of the kinds of facts, for a person who isn't in the bank at all; `near` is that kind of fact about somebody else.
- 3 `nothing` (1 of them `keywords`): a person of the bank, and a subject on which the bank has nothing about anybody.

## Before you finish

Read every search once more against **all** notes of its bank. If something else also settles it, or settles one that should have no answer, even by a good guess, change one of them.
