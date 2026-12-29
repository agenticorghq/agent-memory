# Results on the fifth blind set

[The set and its rules](v22-blind-5/README.md) were committed as `a1bfb91` before the first run. Each candidate is scored once. All rows are one build, `b1adaac`, with the public
`verifier-v5-multilingual` and the answer check on. Add a finished candidate below, also when it is worse. Totals can't be compared with other sets.

| Second reading | Passed of 352 | No answer, all 128 | Declined of 208 known | Ordinary, no answer (80) | Same language: found of 32, no answer of 16 | Another language: found of 64, declined, no answer of 32 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| None | 297 | 24 | 9 | 14 | 28, 4 | 52, 5, 6 |
| The second-stage adapter | 312 | 11 | 13 | 7 | 28, 2 | 54, 7, 2 |
| `verifier-deep-v1` | 311 | 12 | 17 | 5 | 30, 2 | 58, 4, 5 |

Small banks as saved, 120 searches (80 known, 40 without an answer):

| Second reading | Passed of 120 | No answer (40) | Declined of 80 known | Found in the first ten | **Answer comes first** | In the first three | Called a conflict (80 known) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| None | 90 | 23 | 1 | 78 | **74** | 78 | 3 |
| The second-stage adapter | 97 | 15 | 2 | 77 | **73** | 77 | 3 |
| `verifier-deep-v1` | 97 | 14 | 3 | 76 | **72** | 76 | 3 |

- **A [second reading](../v2.2-deep-verifier.md) halves the wrong answers**, with either model: 24 to 11 and 12 of 128. Between the two no gap is more than luck (14 checks won, 15 lost).
- **Keywords without an answer always get one**: 10 of 10 such searches in the banks, with every row. Of the 30 questions without an answer 13, 5 and 4 get one.
- **Preferences are the weak side of `verifier-deep-v1`**: 7 of 24 known ones declined, against 2 without a second reading and none with the adapter.
- **How blind this was:** the first two rows had been scored before, with the same result, by the people who built the adapter; it had not seen the set. `verifier-deep-v1` was
  final five days before its run, and the set was written in between. On the day of the run its author saw one of the questions by mistake. Three of the 592 checks ask nearly what one of its training texts asks (cosine 0.8 or more, by a
  script that prints counts only); without them the rows are 296, 311 and 310 of 351.

A review of the code found that a stored message could hide a conflict between two memories. That was corrected without a look at this set. The corrected code (`c55644d`) was scored once too, and
all counts of `verifier-deep-v1` above are the same.

The reports without texts are in the project's shared folder, `blind-set-5/alone-b1adaac`, `adapter-b1adaac`, `deep-b1adaac` and `deep-c55644d`.
