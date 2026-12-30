# Results on the seventh blind set

[The set and its rules](v22-blind-7/README.md) were sealed and on `main` before the first run. Each candidate is scored once. **The set is used up for the second reading:** a later candidate for that needs a new set.
Add a finished candidate of another kind below, also when it is worse. Totals can't be compared with other sets.

## `verifier-deep-v3`: level with `verifier-deep-v1`, not taken

The candidate is a new deep verifier (57 MB, `model.safetensors` sha256 `3b940537…`). Nothing else changes: both rows are `main` at `3342611` with the public `verifier-v5-multilingual` as the first checker and the answer check on, one after the other on the
same machine. By the set's own rule it had to decline clearly fewer of the 120 known preferences, and it doesn't ([below](#by-the-rules-of-the-set)). The project had also agreed, before the run, to merge it only with fewer wrong answers than `main` and no more known facts
declined. **It gives as many wrong answers and declines no fewer known facts**, so `main` keeps `verifier-deep-v1`.

| Second reading | Passed of 352 | No answer, all 128 | Declined of 208 known | Ordinary, no answer (80) | Same language: found of 32, no answer of 16 | Another language: found of 64, declined, no answer of 32 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `verifier-deep-v1` (`main`) | 304 | 16 | **7** | **11** | 25, 1 | 47, 5, 4 |
| `verifier-deep-v3` | 304 | 16 | 9 | 13 | **27, 0** | **48, 4, 3** |

Small banks, preferences and people. Each of the first four columns has two kinds of error: known ones declined, and questions without an answer that got one.

| Second reading | Small banks as saved (of 80, of 40) | Without tags | **Preferences** (of 120, of 60) | People (of 80, of 40) | Answer comes first: banks as saved of 80, preferences of 120, people of 80 | Called a conflict or a choice: preferences, people | Passed of 120, 120, 180, 120 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `verifier-deep-v1` (`main`) | 2, 15 | 2, 15 | 7, 35 | 3, 14 | 71, 105, 69 | 7, 4 | 100, 99, 131, 99 |
| `verifier-deep-v3` | 3, 15 | 3, 15 | 9, 33 | 2, 16 | 71, 103, 70 | 11, 5 | 99, 98, 127, 97 |

Messages, with the messages and with them left out:

| Second reading | Passed of 60 | Disagreement shown, of 30 | Known declined, of 30 | Called a conflict or a choice, of 30 known |
| --- | ---: | ---: | ---: | ---: |
| `verifier-deep-v1` (`main`) | 35, 33 | 13, 13 | 0, 2 | 3, 3 |
| `verifier-deep-v3` | 35, 34 | 18, 18 | 0, 1 | 3, 3 |

Over all 1,012 checks: wrong answers 95 and 95 of 308, known facts declined 23 and 27 of 628, passed 801 and 794. The candidate wins 40 checks and loses 47.

### By the rules of the set

The numbers in brackets are the checks won and lost and how likely such a gap is by luck.

| Condition | Against `verifier-deep-v1` |
| --- | --- |
| Clearly fewer known preferences declined | **no**: 9 and 7 (+4, −6, 75 %) |
| No loss on the 60 preferences without an answer | yes: 33 and 35 (+7, −5, 77 %) |
| No loss on the 128 questions without an answer | yes: 16 and 16 (+7, −7, 100 %) |
| No loss on the 352 checks | yes: 304 and 304 (+15, −15, 100 %) |
| No loss on the 40 questions about people without an answer | yes: 16 and 14 (+1, −3, 63 %) |

- **Neither better nor clearly worse.** 87 checks pass with only one of the two, 40 with the new one and 47 with today's.
- **The one hint of a gain is in disagreements:** 18 of 30 are shown, from 13 (+5, −0, 6 %). It comes with more known preferences called a conflict or a choice (11, from 7; +3, −7, 34 %).
- **Both are weak at preferences without an answer:** more than half of the 60 get one.
- 30 searches with keywords have no verdict in either row, because Recall takes them for text that asks nothing. Eight of them have no answer in memory and count as answered.
- The rows without a second reading and with the second-stage adapter, which the set's README names, were not run: the question was only whether the candidate replaces what `main` uses.

### Without the checks close to training texts

The start weights of the candidate had been trained on texts that come close to this set, and `verifier-deep-v1` probably on part of them too. So a second count leaves out every check whose question or answering memory comes close (`overlap.py --drop 0.6`) to such a text
(200 checks), to the public questions that were offered for training (106), to their translations (19), or that is one of the places below (19). Together these are 233 checks. Files that only measure (`*-dev.txt`, `asked-before.txt`) are not counted.
The list was written down before the run. It misses three checks whose memory holds a date (history 1 `milestone-order`, history 3 `milestone-order` and `milestone-interval`). Both rows pass all three, so the gaps stay the same without them.

| Second reading | Histories: passed of 259, no answer of 114, declined of 137 | Small banks as saved: declined of 73, no answer of 33 | Preferences: declined of 103, no answer of 51 | People: declined of 37, no answer of 21 | All: passed of 779, no answer of 252, declined of 469 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `verifier-deep-v1` (`main`) | 220, 13, 6 | 1, 13 | 7, 31 | 0, 6 | 609, 76, 17 |
| `verifier-deep-v3` | 217, 15, 8 | 2, 13 | 8, 30 | 0, 7 | 600, 78, 21 |

The picture is the same: 30 checks won, 39 lost.

### How blind this was

- The training texts that came close to the set were left out of the last training, except for a file of translated questions that was compared only afterwards (30 of its 4,000 lines come close). The candidate was final before its run. Whoever trained it saw line numbers of
  their own files and counts, never a text of the set. The run was made by the author of the sixth set, who doesn't work on Recall.
- **14 places of the set resemble a training text**, which a comparison by meaning found after the set was sealed. They were left in, because they repeat at most a question or a single fact. Clearly: `groups.json` bank 13 search 4, bank 4 search 1, bank 2 search 5 and bank 7
  search 11. Perhaps: `groups.json` bank 12 search 20, bank 13 memory 16, bank 2 search 9, bank 16 search 5 and bank 7 search 16, `banks.json` bank 8 search 9 and bank 9 search 10, `histories.json` history 0 `languages` 5, history 1 `ambiguity` and history 2 `languages` 1.
  All are counted from 0. None resembles an earlier blind set, Memora or BEAM (100K and 500K).

### Use the published first checker

There are two files named `verifier-v5-multilingual`. They have the same `config.json` and tokenizer, but different weights: 104 of 105 tensors differ, because the published one was [trained once more](../v2.2-open-checkers.md#the-published-files). This run used the published one,
which is the one that `model install` checks for.

| `model.safetensors` | blake3 | sha256 |
| --- | --- | --- |
| published in `models-v2.2-alpha` | `93a42541…` | `5df48926…` |
| our training of 23 December, in the project's shared folder | `095b43d0…` | `2d94bfa1…` |

The benchmark loads any folder that `AGENT_MEMORY_VERIFIER_DIR` names without that check, so check the file before a comparison.

The reports without texts are in the project's shared folder, `blind-set-7/main-3342611/main` and `candidate`, with the list of the checks that the second count leaves out.
