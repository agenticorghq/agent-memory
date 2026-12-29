# The sixth blind set

Eight new persona histories (`histories.json`, 352 checks), ten small memory banks (`banks.json`, 240 checks) and twenty banks that each test
one thing (`groups.json`, 420 checks), written on 2026-12-29. Sets 1 to 5 are used up. This one is for the next second reading of Recall, which should decline
fewer known preferences than [`verifier-deep-v1`](../../v2.2-deep-verifier.md) without more wrong answers, and it has the cases that the older sets lack.

**Do not read `histories.json`, `banks.json` or `groups.json` while you work on Recall, a verifier or its training data**, and do not quote them in
notes, messages or pull requests. Leave `docs/plans/persona/v22-blind*` out of every search. `tools/blind-set/table.py` reports counts only.

| Group | Checks | What they ask |
| --- | ---: | --- |
| ordinary, no answer | 80 | Everyday questions that memory cannot answer. For 56 it holds a statement on the same subject, for 24 nothing. |
| another language | 96 | A question in English, Spanish or Portuguese about a memory in another of the three: 64 with an answer and 32 without. |
| same language | 48 | The same questions in the language of the memory (32 and 16). |
| other | 128 | Homes and preferences that change, dates, two linked facts, conflicts, ambiguous questions. |
| small banks | 2 × 120 | Ten banks of 5 to 30 memories with 12 searches each, 8 with an answer and 4 without; as saved and without tags. |
| **preferences** | 180 | What people want, avoid or insist on: 120 known (20 of them changed) and 60 without an answer. |
| **people** | 120 | Five banks of 6 to 8 people with the same kinds of facts, asked by name: 80 known (10 changed), 40 without an answer. |
| **messages** | 2 × 60 | Two notes on each subject, and a stored message that repeats one of them: 30 conflicts, 15 facts, 15 changes. |

The first five groups have the exact form of [the fifth set](../v22-blind-5/README.md), and `table.py` counts the last three apart, so there are again 352 checks with
128 questions without an answer and 208 known facts. The texts are new, so **compare candidates on this set, not one candidate on two sets**.

**Preferences.** Ten banks with 18 notes each, seven in English, one in Spanish, one in Portuguese and one that mixes the three, also between search and note. In two of them the person is only "the user", as in
the notes of a working agent. The older sets have 24 questions about known preferences each, too few to tell a gain from luck. With 120, a candidate that declines 12 % instead of 29 % shows a
gap with a chance of luck under 5 % in 97 of 100 sets like this one, with 24 questions in 20 of 100 (simulated, when it also loses 4 % of what the other one finds). This is for that one number, not for all conditions below together.
Preferences without an answer are there because a model can also stop declining by saying yes to everything.

**People.** Three banks in English, one in Spanish, one in Portuguese. 25 of the questions without an answer ask one person for a kind of fact that only others have, 10 ask about somebody
who isn't in the bank. The facts of two people never contradict each other here, so every "conflict" is wrong.

**Messages.** Three banks in English, one in Spanish, one in Portuguese. Each bank runs twice, with its messages and without them (`messages left out`), so that the difference shows what the messages do.
The message repeats one side of a conflict (in half of them the earlier note, in half the later one), a fact that still holds, or a fact that a later note ends. When two notes disagree, Recall
passes if it returns both and says `conflict`. `table.py` also counts `Disagreement shown`: both came back, with `conflict` or `ambiguous`. With `answerable` the disagreement is hidden.

- **Authors:** eight separate sessions of two language models, two each for histories, small banks and preferences, one for people and one for messages. They got only [the brief for histories](brief.md),
  [for small banks](brief-banks.md) or [for the three groups](brief-groups.md) and the format check, in a folder outside the repository. The briefs name trades that no
  earlier brief has, and ask to stay away from subjects that every test already has.
- **Readers:** one fresh session checked every expected answer of `histories.json`: 0 wrong, 0 unclear, 3 badly worded. Three others answered all 480 searches of the banks (each search once, without its variants)
  without seeing the expected answers, and agreed on **480 of 480**. After the first three rounds of changes below, fresh sessions answered every search of the changed banks again (210, 108 and 24) and agreed on all of them, and the changed histories were checked
  again. The independent reviewer of this change, also a language model, then read every bank and history with the expected answers in view and found no wrong answer, and read what changed after that once more. Where a reader had a doubt about the wording, another session decided and reworded what was justified. In
  three conflicts of one bank a reader still found one source stronger than the other, though nothing says which is right.
- **Overlap:** the texts were compared with about 78,000 older ones, by meaning and by words: every earlier set, all training texts on `main`, and the new training texts on preferences of the thread that trains the next second reading (`863a3a0`). Texts of fewer
  than four words (nine keyword searches) are not compared. A fresh judge read the closest pairs, 572 in four rounds. An author who wasn't told what they resembled replaced the subjects of 50, 17, 2 and 4 places, with everything that belongs to them. Eight people whose
  names had been used before got new ones. **Six places that the judge found close with less certainty are still in**: three in two banks of people, one side of a conflict in a history, one note on a preference and one search of the group `messages`.
- **All of them are language models**, so habits of wording may be shared, and full agreement also means that the questions are plain ones. No native speaker has read the Spanish and Portuguese texts.

## Fixed before scoring

- The files are sealed by `../v22-blind-6.sha256`. The seal, its commit and the time are also in the project's shared folder (`blind-set-6/seal.txt`), written before the first run, because
  a squash merge hides the separate commit. Before the seal, the set ran once on the memory backend without models, only to see that all 1,012 checks execute; no result was looked at.

  ```sh
  shasum -a 256 -c docs/plans/persona/v22-blind-6.sha256
  set=docs/plans/persona/v22-blind-6; first=<verifier-v5-multilingual, the published files>
  unset AGENT_MEMORY_DEEP_VERIFIER_DIR AGENT_MEMORY_SECOND_STAGE_ADAPTER AGENT_MEMORY_SECOND_STAGE_CHECK
  tools/blind-set/score.sh <clean checkout> $set <out>/none $first
  AGENT_MEMORY_SECOND_STAGE_ADAPTER=<adapter file> tools/blind-set/score.sh <clean checkout> $set <out>/adapter $first
  AGENT_MEMORY_DEEP_VERIFIER_DIR=<verifier-deep-v1> tools/blind-set/score.sh <clean checkout> $set <out>/deep-v1 $first
  AGENT_MEMORY_DEEP_VERIFIER_DIR=<candidate> tools/blind-set/score.sh <clean checkout> $set <out>/candidate $first
  python3 tools/blind-set/table.py <out>/deep-v1 <out>/candidate
  ```

  `<out>/*/second-reading` says which one was on, with a checksum of its files.
- **Nothing has been scored yet, also no baseline.** The rows to compare with (no second reading, the adapter, `verifier-deep-v1`) run in the same build and at the same time as
  the first candidate. A baseline before that would show whoever trains the candidate where this set is hard. A later candidate in another build gets new rows from that build.
- **Each finished candidate is scored once**, after its own choices are final: a verifier, a second reading, or a change to Recall such as its ranking. A second version of
  the same candidate needs a new set; so does any change made because of a result here.
- **A candidate trained or tuned on new texts is compared with this set first**, before its training, by a script that prints counts only and writes down which lines of the training files to leave out. Where
  lines refer to each other by position (`@3` in `ways.txt`), leave out their pairs after the positions are resolved, or the whole block, since a deleted line moves the others:

  ```sh
  python tools/blind-set/overlap.py docs/plans/persona/v22-blind-6/{histories,banks,groups}.json --also <folder of those texts> --drop 0.6 <file of lines to leave out>
  ```

  At 0.6 this finds about four in five short texts that say the same, and fewer that say it in another language, so it lowers an advantage and doesn't rule it out. The limit stays at 0.6 for every candidate.
- **All rules below are for rows with verification on read.** "Clearly" means with a chance of luck of at most 5 % in `table.py`, and "no loss" means no loss with a chance of luck of at most 20 %: 5 more
  wrong answers and none fewer is a loss (6 %), also 4 and none (12 %), but 3 and none (25 %) is not. A smaller loss is
  reported, but doesn't decide: a candidate that is exactly as good shows some loss in about half of all runs.
- **A second reading is better at preferences** when it declines clearly fewer of the 120 known ones than `verifier-deep-v1`, with no loss on the 60 without an answer.
  **It is better altogether** when there is also no loss on the 128 absent questions, on the 352 checks, and on the 40 questions about people without an answer.
- **A verifier is better** when it answers clearly fewer of the 128 absent questions, with no loss on the 352 checks.
- **A ranking is better** when, in the small banks as saved, the answer comes first clearly more often, with no loss on all checks there and on the 352.
- **A better handling of conflicts** shows clearly more of the 30 disagreements with the messages, with no loss on the known facts about people (`not called a conflict or a choice`) and on the 352 checks.
- **Across languages** is better when clearly fewer of the 64 known answers are declined, with no loss on the 32 absent ones and on the 48 checks in the same language.
- **Known facts and changes in the last three groups:** `Passed` only asks that the right memory is among the first ten and that Recall calls the question `answerable`. Whether it comes before an outdated one is in `Answer comes first`.
- An answer that Recall marks `unchecked`, because no verifier judged it, counts as an answer.
- Always report both kinds of error, for each group, in `../v22-blind-6-results.md`, also when a candidate is worse. Differences of a few checks can be luck; `table.py` prints how likely that is. The two
  runs of a bank are not independent, nor are the three language versions of a question, nor quite the searches of one bank.
- Nothing in the texts is changed after the first run, also when an expected answer turns out to be debatable.
