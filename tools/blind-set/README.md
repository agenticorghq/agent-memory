# Making and scoring a blind set

A blind set measures Recall on text that nobody tuned for. It is used up once a result has led to a change.

1. Let authors who have not seen the repository write histories from a brief, such as
   [the last one](../../docs/plans/persona/v22-blind-2/brief.md). `check.py` tests the format.
2. Let another fresh reader check every expected answer.
3. `overlap.py` lists the texts closest to older sets and to training examples. Have those that say the same replaced.
4. `to_rust.py` writes the scene files. Seal them, with the rule for reading the result, and commit before the first run.
5. `score.sh` builds and runs a checkout; `table.py` summarizes a run or compares two.
