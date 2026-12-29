# Results on the fourth blind set

[The set and its rules](v22-blind-4/README.md) were committed as `3e9dd72` before the first run. One block per scored build; each candidate is scored once, next to
the default verifier in the same build. The seal also lists the code that lays the set out and scores it; that code may change later (`replay.rs` did, in one line about shutdown),
the files in `v22-blind-4/` may not. Add a finished candidate below the baseline, also when it is worse. Totals can't be compared with other sets.

**Baseline:** `3e9dd72`, whose engine is `main` at `f6c441e`. **`main` after #56:** `77da0c9`, whose engine is `main` at `57f60f0`; it compares memories
in the background in a new way, and was taken back on `main` for the false conflicts below. Compare later candidates with the baseline. **Small memories (#59):**
`54e9849`, merged with this set for the run ([what it changes](../v2.2-small-banks.md)); it still had #56, so compare it with the row above it. **`main` with #59 and without #56:** `c68c9f3`. **Notes about different things:** `495c37b`, the comparison of
#56 after [a new training](../v2.2-wrong-links.md#notes-about-different-things), on top of `c68c9f3`. **Plain changes:** `dce3087`, trained once more, for
[the same sentence with another value](../v2.2-wrong-links.md#the-same-sentence-with-another-value). Compare both with `c68c9f3`. All these rows use the first `verifier-v5-multilingual`. **Published:** the verifier of that name that was
[trained again and published](../v2.2-open-checkers.md#the-published-files) on 26 December, next to the first one in one build of `main` at `443f581` (`v2.2.0-alpha.3`), without the second check.

| Build, verify on read | Passed of 352 | No answer, all 128 | Declined of 208 known | Ordinary, no answer (80) | Same language: found of 32, no answer of 16 | Another language: found of 64, declined, no answer of 32 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline, on | 245 | 62 | 31 | 34 | 29, 11 | 39, 22, 17 |
| Baseline, off | 198 | 128 | 0 | 80 | 31, 16 | 53, 0, 32 |
| `main` after #56, on | 244 | 62 | 31 | 34 | 29, 11 | 39, 22, 17 |
| `main` after #56, off | 198 | 128 | 0 | 80 | 31, 16 | 53, 0, 32 |
| Small memories (#59), on | 259 | 64 | 16 | 32 | 29, 11 | 56, 7, 21 |
| Small memories (#59), off | 210 | 128 | 0 | 80 | 32, 16 | 64, 0, 32 |
| `main` at `c68c9f3`, on | 260 | 64 | 16 | 32 | 29, 11 | 56, 7, 21 |
| `main` at `c68c9f3`, off | 210 | 128 | 0 | 80 | 32, 16 | 64, 0, 32 |
| Notes about different things, on | 260 | 64 | 16 | 32 | 29, 11 | 56, 7, 21 |
| Notes about different things, off | 208 | 128 | 0 | 80 | 32, 16 | 64, 0, 32 |
| Plain changes, on | 259 | 64 | 16 | 32 | 29, 11 | 56, 7, 21 |
| Plain changes, off | 208 | 128 | 0 | 80 | 32, 16 | 64, 0, 32 |
| `v2.2.0-alpha.3`, first verifier, on | 259 | 64 | 16 | 32 | 29, 11 | 56, 7, 21 |
| `v2.2.0-alpha.3`, first verifier, off | 208 | 128 | 0 | 80 | 32, 16 | 64, 0, 32 |
| **Published**, on | 266 | 51 | 22 | 28 | 28, 7 | 56, 4, 16 |
| **Published**, off | 209 | 128 | 0 | 80 | 32, 16 | 64, 0, 32 |
| Second reading by the adapter, on | 284 | 30 | 24 | 17 | 30, 6 | 50, 9, 7 |
| Second reading by `verifier-deep-v1`, on | 286 | 33 | 25 | 17 | 28, 6 | 58, 6, 10 |
| … after its review, on | 286 | 33 | 25 | 17 | 28, 6 | 58, 6, 10 |
| A name hides nothing, on | 266 | 51 | 22 | 28 | 28, 7 | 56, 4, 16 |
| A name hides nothing, off | 209 | 128 | 0 | 80 | 32, 16 | 64, 0, 32 |

Small banks as saved, 120 searches (80 known, 40 without an answer):

| Build, verify on read | Passed of 120 | No answer (40) | Declined of 80 known | Found in the first ten | **Answer comes first** | In the first three | Called a conflict (80 known) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline, on | 83 | 20 | 14 | 65 | **44** | 60 | 0 |
| Baseline, off | 76 | 39 | 2 | 76 | **38** | 57 | 2 |
| `main` after #56, on | 80 | 20 | 14 | 65 | **44** | 59 | 5 |
| `main` after #56, off | 67 | 39 | 2 | 72 | **35** | 55 | 11 |
| Small memories (#59), on | 80 | 20 | 14 | 65 | **51** | 62 | 5 |
| Small memories (#59), off | 72 | 39 | 2 | 77 | **58** | 74 | 6 |
| `main` at `c68c9f3`, on | 83 | 20 | 14 | 65 | **51** | 63 | 0 |
| `main` at `c68c9f3`, off | 77 | 39 | 2 | 77 | **58** | 74 | 1 |
| Notes about different things, on | 84 | 20 | 14 | 65 | **53** | 63 | 0 |
| Notes about different things, off | 78 | 39 | 2 | 77 | **59** | 74 | 0 |
| Plain changes, on | 82 | 20 | 14 | 65 | **51** | 62 | 2 |
| Plain changes, off | 77 | 39 | 2 | 77 | **58** | 74 | 1 |
| `v2.2.0-alpha.3`, first verifier, on | 82 | 20 | 14 | 65 | **51** | 62 | 2 |
| `v2.2.0-alpha.3`, first verifier, off | 77 | 39 | 2 | 77 | **58** | 74 | 1 |
| **Published**, on | 82 | 21 | 12 | 67 | **55** | 65 | 2 |
| **Published**, off | 76 | 39 | 2 | 77 | **58** | 74 | 2 |
| Second reading by the adapter, on | 87 | 10 | 20 | 60 | **50** | 59 | 1 |
| Second reading by `verifier-deep-v1`, on | 94 | 13 | 11 | 69 | **58** | 68 | 1 |
| … after its review, on | 95 | 13 | 10 | 70 | **58** | 69 | 1 |

- **A second reading of the best memories** ([what it is](../v2.2-deep-verifier.md)) was scored at `b1adaac` on top of the public `verifier-v5-multilingual`, once with the adapter that
  `recall.second_stage_check` turns on and once with `verifier-deep-v1`. Compare both with **Published**, on. The two are level on the 352 checks (22 won, 20 lost). In the small banks the memory that answers comes first more often with `verifier-deep-v1` (10 won, 2 lost). The adapter's
  authors had seen the result of its first version on this set. The training texts of `verifier-deep-v1` were compared with the set before training, by a script that drops what is too close
  and prints counts only. A review then found that a stored message could
  hide a conflict, which was corrected without a look at this set; "after its review" is that code (`c55644d`). Reports: `blind-set-4/adapter-b1adaac`, `deep-b1adaac` and `deep-c55644d`.
- **A name in the question that hides no memory** ([why](../v2.2-small-banks.md#a-name-in-the-question)) was scored at `20e9eed`. Compare it with **Published**: every check has the same result, in the small banks too. Report: `blind-set-4/unbound-20e9eed`.
- **In a small bank the memory that answers comes first for about half of the searches** (44 of 80 with the verifier, 38 without), although it is nearly always
  among the first ten without it. This is the weakest point that the older sets did not show.
- **Half of the searches without an answer get one** (20 of 40): 18 of the 30 with a memory on the same subject, 2 of the 10 without. Keywords are worse than questions: 8 of 10
  against 12 of 30.
- **Tags hardly matter.** Without them, one answer fewer comes first; everything else is the same.
- **Since #56 more memories of a small bank are taken for conflicts**, though none was written into a bank: 11 of the 80 known searches instead of 2 without the verifier on read, 5
  instead of none with it. Without the verifier 11 searches are lost and 2 won, which is hardly luck; with it 3 are lost. The 352 other checks don't show it (1 lost).
- **After the new training no search of a small bank was called a conflict any more**, with or without the verifier on read. On the 352 checks nothing changed with it; without it two of
  the 8 real conflicts were no longer reported. The training after that, which finds 63 instead of 25 of 64 plain changes of our own, calls 2 of the 80 searches a conflict with the verifier on read and 1 without.
  What was wrong with the one before came from a check on a real server, not from this set. These gaps are small enough to be luck. What the new comparison is for, fewer wrong links and more outdated facts closed, is
  [measured elsewhere](../v2.2-wrong-links.md#result).
- **On the 352 checks the verifier does worse than on the [third set](v22-blind-3-results.md#verifiers-from-data-that-anyone-may-use)**: 62 instead of 50 questions
  without an answer are answered, and 31 instead of 15 known facts declined. The texts differ, so part of this may be a harder set; part may be that some training texts were close to the third one.
- **With #59 the memory that answers comes first for 58 of 80 searches without the verifier, from 35** (26 won, 3 lost), and for 51 with it, from 44 (8 won, 1 lost,
  which can just be luck). On the 352 checks 13 are won and 1 lost without the verifier, 20 won and 5 lost with it, most of them questions in another
  language than the memory: 7 known facts declined instead of 22. Searches without an answer are not better: still 20 of 40 in small banks, 64 instead of 62 of 128.
- **The published verifier answers 13 fewer of the 128 questions without an answer and declines 6 more known facts.** Of the 352 checks it wins 27 and loses 20, which can be luck.
  In small banks nothing changes but that the memory that answers comes first for 55 searches instead of 51.
- **Seen after the score:** whoever built #59 printed a report with its texts by mistake and so read the searches and memories of one of the ten banks. The engine
  was finished and did not change afterwards. The reports with texts were also in the project's shared folder for about two
  minutes. A later candidate by the same author should be judged without that bank.
- **Limits:** 80 known searches in 10 banks are few, so a gap of 5 can be luck. The texts are by language models, and no native speaker has read them.

The training texts that came with #56 were compared with the set after the seal; none is close. The 104 subjects added since were compared with it before training, by readers who saw nothing else,
and the lines that came too close are not in.

The reports without texts are in the project's shared folder, `blind-set-4/base-3e9dd72`, `main-57f60f0`, `small-memory-54e9849`, `main-c68c9f3`, `wrong-links-495c37b`, `plain-changes-dce3087` and `published-443f581`; `table.py` reads them, so a candidate can
be compared check by check.
