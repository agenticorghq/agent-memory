# Results on the fourth blind set

[The set and its rules](v22-blind-4/README.md) were committed as `3e9dd72` before the first run. One block per scored build; each candidate is scored once, next to
the default verifier in the same build. The seal also lists the code that lays the set out and scores it; that code may change later (`replay.rs` did, in one line about shutdown),
the files in `v22-blind-4/` may not. Add a finished candidate below the baseline, also when it is worse. Totals can't be compared with other sets.

**Baseline:** `3e9dd72`, whose engine is `main` at `f6c441e`. **`main` after #56:** `77da0c9`, whose engine is `main` at `57f60f0`; it compares memories
in the background in a new way, and was taken back on `main` for the false conflicts below. Compare later candidates with the baseline. All rows use `verifier-v5-multilingual`.

| Build, verify on read | Passed of 352 | No answer, all 128 | Declined of 208 known | Ordinary, no answer (80) | Same language: found of 32, no answer of 16 | Another language: found of 64, declined, no answer of 32 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline, on | 245 | 62 | 31 | 34 | 29, 11 | 39, 22, 17 |
| Baseline, off | 198 | 128 | 0 | 80 | 31, 16 | 53, 0, 32 |
| `main` after #56, on | 244 | 62 | 31 | 34 | 29, 11 | 39, 22, 17 |
| `main` after #56, off | 198 | 128 | 0 | 80 | 31, 16 | 53, 0, 32 |

Small banks as saved, 120 searches (80 known, 40 without an answer):

| Build, verify on read | Passed of 120 | No answer (40) | Declined of 80 known | Found in the first ten | **Answer comes first** | In the first three | Called a conflict (80 known) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline, on | 83 | 20 | 14 | 65 | **44** | 60 | 0 |
| Baseline, off | 76 | 39 | 2 | 76 | **38** | 57 | 2 |
| `main` after #56, on | 80 | 20 | 14 | 65 | **44** | 59 | 5 |
| `main` after #56, off | 67 | 39 | 2 | 72 | **35** | 55 | 11 |

- **In a small bank the memory that answers comes first for about half of the searches** (44 of 80 with the verifier, 38 without), although it is nearly always
  among the first ten without it. This is the weakest point that the older sets did not show.
- **Half of the searches without an answer get one** (20 of 40): 18 of the 30 with a memory on the same subject, 2 of the 10 without. Keywords are worse than questions: 8 of 10
  against 12 of 30.
- **Tags hardly matter.** Without them, one answer fewer comes first; everything else is the same.
- **Since #56 more memories of a small bank are taken for conflicts**, though none was written into a bank: 11 of the 80 known searches instead of 2 without the verifier on read, 5
  instead of none with it. Without the verifier 11 searches are lost and 2 won, which is hardly luck; with it 3 are lost. The 352 other checks don't show it (1 lost).
- **On the 352 checks the verifier does worse than on the [third set](v22-blind-3-results.md#verifiers-from-data-that-anyone-may-use)**: 62 instead of 50 questions
  without an answer are answered, and 31 instead of 15 known facts declined. The texts differ, so part of this may be a harder set; part may be that some training texts were close to the third one.
- **Limits:** 80 known searches in 10 banks are few, so a gap of 5 can be luck. The texts are by language models, and no native speaker has read them.

The training texts that came with #56 were compared with the set after the seal; none is close.

The reports without texts are in the project's shared folder, `blind-set-4/base-3e9dd72` and `blind-set-4/main-57f60f0`; `table.py` reads them, so a candidate can
be compared check by check.
