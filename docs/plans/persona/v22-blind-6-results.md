# Results on the sixth blind set

[The set and its rules](v22-blind-6/README.md) were committed as `62d78e2` before the first run. Each candidate is scored once. **The set is used up for the second reading:** a later candidate for that needs a new set.
Add a finished candidate of another kind below, also when it is worse. Totals can't be compared with other sets.

## `verifier-deep-v2` with new reading rules: worse, not merged

The [candidate](../v2.2-preferences.md) is a new deep verifier together with a change of Recall that reads more memories (`efcfd6b`). `main` is `d779138`. The first checker is the public `verifier-v5-multilingual` in every row,
with the answer check on. **Rows 2 to 4 are the candidate's program too**, so they are not what `main` does with these second readings.

| Program and second reading | Passed of 352 | No answer, all 128 | Declined of 208 known | Ordinary, no answer (80) | Same language: found of 32, no answer of 16 | Another language: found of 64, declined, no answer of 32 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `main`, `verifier-deep-v1` | **271** | **41** | 21 | **24** | 26, 6 | 51, 6, 11 |
| candidate, none | 249 | 64 | 13 | 40 | 24, 9 | 48, 6, 15 |
| candidate, the second-stage adapter | 268 | 41 | 19 | 28 | 27, 6 | 50, 4, 7 |
| candidate, `verifier-deep-v1` | 247 | 68 | 13 | 41 | 27, 10 | 52, 1, 17 |
| candidate, `verifier-deep-v2` | 257 | **63** | **6** | 38 | 28, 8 | 50, 1, 17 |

Small banks as saved, preferences and people. Each cell has two kinds of error: known ones declined, and questions without an answer that got one.

| Program and second reading | Small banks (of 80, of 40) | **Preferences** (of 120, of 60) | People (of 80, of 40) | Answer comes first: banks of 80, preferences of 120, people of 80 | Called a conflict or a choice, of the same | Passed of 120, 180, 120 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `main`, `verifier-deep-v1` | 11, 16 | 11, 41 | 14, 17 | 55, 69, 40 | 2, 13, 6 | 88, 115, 83 |
| candidate, none | 14, 15 | 13, 37 | 14, 19 | 53, 75, 41 | 1, 27, 11 | 87, 103, 76 |
| candidate, the second-stage adapter | 18, 9 | 18, 24 | 15, 8 | 50, 75, 44 | 1, 33, 7 | 89, 105, 90 |
| candidate, `verifier-deep-v1` | 7, 18 | 7, 46 | 10, 20 | 55, 72, 41 | 1, 15, 9 | 91, 112, 81 |
| candidate, `verifier-deep-v2` | 7, 16 | 8, 43 | 17, 11 | 55, 78, 41 | 2, 18, 7 | 93, 111, 85 |

Messages, with the messages and with them left out:

| Program and second reading | Passed of 60 | Disagreement shown, of 30 | Known declined, of 30 | Called a conflict or a choice, of 30 known |
| --- | ---: | ---: | ---: | ---: |
| `main`, `verifier-deep-v1` | 30, 28 | 5, 5 | 0, 2 | 3, 3 |
| candidate, none | 28, 25 | 7, 7 | 0, 3 | 5, 5 |
| candidate, the second-stage adapter | 26, 21 | 9, 9 | 0, 5 | 8, 8 |
| candidate, `verifier-deep-v1` | 30, 29 | 6, 6 | 0, 1 | 4, 4 |
| candidate, `verifier-deep-v2` | 29, 28 | 7, 7 | 0, 1 | 5, 5 |

### By the rules of the set

The numbers in brackets are the checks won and lost and how likely such a gap is by luck.

| Condition | Against `main` with `verifier-deep-v1` | Against `verifier-deep-v1` in the candidate's program |
| --- | --- | --- |
| Clearly fewer known preferences declined | **no**: 8 and 11 (+8, −5, 58 %) | **no**: 8 and 7 (+2, −3, 100 %) |
| No loss on the 60 preferences without an answer | yes: 43 and 41 (+5, −7, 77 %) | yes: 43 and 46 (+6, −3, 51 %) |
| No loss on the 128 questions without an answer | **no: 63 and 41 (+2, −24, under 0.01 %)** | yes: 63 and 68 (+11, −6, 33 %) |
| No loss on the 352 checks | **no: 257 and 271 (+18, −32, 6 %)** | yes: 257 and 247 (+21, −11, 11 %) |
| No loss on the 40 questions about people without an answer | yes: 11 and 17 (+9, −3, 15 %) | yes: 11 and 20 (+9, −0, 0.4 %) |

- **It is not better at preferences, and worse altogether.** The aim was fewer declined preferences and fewer wrong answers together. What came out is a trade: fewer than a third of the declined known facts of `main` (6 and 21 of 208, +16, −1), for half as many
  wrong answers again.
- **The loss comes from the reading rules more than from the model.** In the candidate's program `verifier-deep-v1` is as bad (68), and no better than no second reading (64). [Which rule does what](../v2.2-preferences.md#which-part-did-it), on the used-up sets 4 and 5.
- **The new model does tell people apart better:** 11 of the 40 questions about people without an answer, from 20 with the older model and the same rules. In return 17 of 80 known ones are declined, from 10 (+3, −10, 9 %).
- **Every row is weak at preferences without an answer:** 24 to 46 of 60 get one.
- **No row shows disagreements well:** 5 to 9 of 30.
- **How blind this was:** the set was sealed before the last training. Training texts that came close to it (0.6 or more in `overlap.py`, which prints counts only) had been taken out before. The candidate was final and reviewed before its run, and nobody who worked on it had read
  the set. Every row ran once, on the same machine, one after the other. No answer ran out of time. In every row the same 14 searches with keywords have no verdict, because Recall takes them for text that asks nothing. Four of them have no answer in memory
  and count as answered.

The reports without texts are in the project's shared folder, `blind-set-6/main-deep-v1`, `none`, `adapter`, `deep-v1` and `candidate`.
