# Results on the second v2.2 blind set

[The set and its rules](v22-blind-2/README.md) were committed as `02173c3` before the first run. One row per scored
build; each build is scored once. Add a finished candidate below the baseline, also when it is worse.

| Build | Verifier | Verify on read | Passed | Answered when absent | Declined although known |
| --- | --- | --- | ---: | ---: | ---: |
| `851af42` (baseline) | `verifier-v4` | yes | 316/352 | 8/96 | 10/144 |
| | `verifier-v4` | no | 307/352 | 27/96 | 0/144 |
| | `verifier-v4.1-multilingual` | yes | 304/352 | 19/96 | 9/144 |
| | `verifier-v4.1-multilingual` | no | 307/352 | 27/96 | 0/144 |
| `a942c1e` (`main` after #40) | **`verifier-v4.2`** | yes | **318/352** | **9/96** | **8/144** |
| | **`verifier-v4.2-multilingual`** | yes | **311/352** | **15/96** | **11/144** |
| | `verifier-v4` | yes | 311/352 | 8/96 | 13/144 |
| | `verifier-v4.1-multilingual` | yes | 303/352 | 19/96 | 9/144 |
| | any of the four | no | 308/352 | 27/96 | 0/144 |
| `fa83d4a` ([thinner verifiers](../v2.2-thinner-verifier.md), on `main` after #43) | **`verifier-v4.3`** | yes | **319/352** | **8/96** | **11/144** |
| | **`verifier-v4.3-multilingual`** | yes | **311/352** | **17/96** | **10/144** |
| | `verifier-v4.2` | yes | 318/352 | 9/96 | 8/144 |
| | `verifier-v4.2-multilingual` | yes | 311/352 | 15/96 | 11/144 |
| | either v4.3 | no | 309/352 | 27/96 | 0/144 |
| `76c334c` ([across languages](../v2.2-across-languages.md), with `main` after #48), no longer blind: the results above led to these two | `verifier-v4.4-multilingual` | yes | 316/352 | 14/96 | 9/144 |
| | `verifier-v4.5-multilingual` | yes | 315/352 | 17/96 | 9/144 |
| | either | no | 307 and 308/352 | 27/96 | 0/144 |

- **Baseline:** `851af42` is the last `main` before #37, which has a known small loss in Recall from false conflicts.
- **About as hard as the first set.** The same build passes 308, 303, 301 and 305 there, in the order of the rows, which are also
  the published numbers, so the script measures the same thing.
- **Without verification on read, all 24 questions that memory cannot answer are answered.** With it, `verifier-v4` answers 7
  of them and `verifier-v4.1-multilingual` 19.
- **`verifier-v4.2-multilingual` is better by the rule of this set**: fewer wrong answers and more checks passed than v4.1, on the
  baseline and on the same build. It declines 2 more known answers. Of the checks that changed against the baseline, 18 were won
  and 11 lost, a gap that luck gives in 26 of 100 cases.
- **`verifier-v4.2` is not**: it passes more checks and declines fewer known answers, but answers 9 absent questions, not fewer than 8.
  14 won and 12 lost against the baseline is no difference.
- **What they got better and worse at.** Of the 24 questions that memory cannot answer, the multilingual verifier answers 11 (19
  before) and the English one 5 (7). Of 8 short phrases that have nothing to do with memory, both now find something for 4
  (0 and 1 before). [Why](../v2.2-answerability-results.md#what-is-still-weak).
- **The thinner `verifier-v4.3` and `verifier-v4.3-multilingual` are as good as the v4.2 they copy**, which is what they are for: faster,
  no better. Every gap is one that luck gives: wrong answers 4 new and 5 gone for the English one, 3 new and 1 gone for the
  multilingual one. They do differ in kind. Of the 24 questions that memory cannot answer they answer more, 7 (was 5) and 14 (was 11); of the
  8 short phrases that have nothing to do with memory fewer, 1 and 3 (was 4 and 4). The v4.2 rows were scored again on the
  same build and did not move.
- **`verifier-v4` lost 7 checks and won 2 since the baseline.** Six of the 7 are about time. The likely reason is that `main` no longer
  has the English word lists that recognized comparisons of dates, and v4 was never taught to recognize them. `verifier-v4.2` was, but
  passes only 2 of these 6; `verifier-v4.2-multilingual` passes all.
- **To see what a new verifier does by itself**, pass the published ones to `score.sh` in the same run: `main` has changed
  since the baseline, too.
- **To compare with the baseline check by check**, `table.py` needs its output files. They can be made again: a build gives the same
  counts on every run, and scoring the baseline again uses nothing up.
