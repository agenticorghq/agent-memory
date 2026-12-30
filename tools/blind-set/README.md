# Making and scoring a blind set

A blind set measures Recall on text that nobody tuned for. It is used up once a result has led to a change.

1. Let authors who have not seen the repository write histories from a brief, such as
   [the last one](../../docs/plans/persona/v22-blind-8/brief.md), small memory banks from [their brief](../../docs/plans/persona/v22-blind-6/brief-banks.md), and banks
   that test one thing each from [a third](../../docs/plans/persona/v22-blind-6/brief-groups.md) or, when most searches should have no answer, [the newest](../../docs/plans/persona/v22-blind-8/brief-open.md). `check.py` and `groups.py --check` test the format.
2. Let another fresh reader check every expected answer. For banks, let the reader answer the searches without seeing the expected ones, and compare.
3. `overlap.py` lists the texts closest to older sets and to training examples; `--also` adds examples that are not on `main` yet.
   Everyday subjects are nearly always in the training examples already, so ask the authors for details of a particular trade. Have those that say the same replaced by somebody who isn't told what they resembled, and repeat 2 and 3 for the new texts.
   In banks about people, replace that kind of fact for everybody.
4. Say in the set's description how large a difference it can show: with 100 questions, 10 points can still be luck.
   Seal the histories, with the rule for reading the result, and commit before the first run. A squash merge hides that commit, so keep the seal and its time in a second place too.
   The lines of a seal that name code hold for the commit it was made at: later changes to that code are no fault in the set.
5. `score.sh` builds and runs a checkout; `table.py` summarizes a run or compares two. The benchmark's own reports quote the questions and memories,
   so `score.sh` keeps only ids, results and counts (`strip.py`). Don't run the benchmark on a blind set directly.

A candidate that learned from new texts is compared with the set before its training: `overlap.py ... --also DIR --drop 0.6 OUT` writes the lines of the training files to leave out and
prints counts only, so nobody has to read the set. Where lines refer to each other by position (`@3` in
`ways.txt`), leave out their pairs after the positions are resolved, or the whole block.

A set is one `histories.json`, since set 4 also a `banks.json`, and since set 6 also a `groups.json` (preferences, people, repeating messages; since set 8 also banks in which most searches have no answer), which `groups.py` lays out. `layout.py` gives the texts their days and expected results, and the benchmark reads the result when
`AGENT_MEMORY_PERSONA_SET` names it (`persona --split audit`). Sets 1 and 2 have an older format, which `to_rust.py` turned into
Rust; `score.sh` still runs them.
