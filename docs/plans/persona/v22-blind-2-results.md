# Results on the second v2.2 blind set

[The set and its rules](v22-blind-2/README.md) were committed as `02173c3` before the first run. One row per scored
build; each build is scored once. Add a finished candidate below the baseline, also when it is worse.

| Build | Verifier | Verify on read | Passed | Answered when absent | Declined although known |
| --- | --- | --- | ---: | ---: | ---: |
| `851af42` (baseline) | `verifier-v4` | yes | 316/352 | 8/96 | 10/144 |
| | `verifier-v4` | no | 307/352 | 27/96 | 0/144 |
| | `verifier-v4.1-multilingual` | yes | 304/352 | 19/96 | 9/144 |
| | `verifier-v4.1-multilingual` | no | 307/352 | 27/96 | 0/144 |

- **Baseline:** `851af42` is the last `main` before #37, which has a known small loss in Recall from false conflicts.
- **About as hard as the first set.** The same build passes 308, 303, 301 and 305 there, in the order of the rows, which are also
  the published numbers, so the script measures the same thing.
- **Without verification on read, all 24 questions that memory cannot answer are answered.** With it, `verifier-v4` answers 7
  of them and `verifier-v4.1-multilingual` 19.
- **To see what a new verifier does by itself**, pass the published ones to `score.sh` in the same run: `main` has changed
  since the baseline, too.
- **To compare with the baseline check by check**, `table.py` needs its output files. They can be made again: a build gives the same
  counts on every run, and scoring the baseline again uses nothing up.
