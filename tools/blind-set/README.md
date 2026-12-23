# Making and scoring a blind set

A blind set measures Recall on text that nobody tuned for. It is used up once a result has led to a change.

1. Let authors who have not seen the repository write histories from a brief, such as
   [the last one](../../docs/plans/persona/v22-blind-4/brief.md), and small memory banks from [their brief](../../docs/plans/persona/v22-blind-4/brief-banks.md).
   `check.py` tests the format.
2. Let another fresh reader check every expected answer. For banks, let the reader answer the searches without seeing the expected ones, and compare.
3. `overlap.py` lists the texts closest to older sets and to training examples; `--also` adds examples that are not on `main` yet.
   Have those that say the same replaced by somebody who isn't told what they resembled, and repeat 2 and 3 for the new texts.
4. Seal the histories, with the rule for reading the result, and commit before the first run.
5. `score.sh` builds and runs a checkout; `table.py` summarizes a run or compares two. The benchmark's own reports quote the questions and memories,
   so `score.sh` keeps only ids, results and counts (`strip.py`). Don't run the benchmark on a blind set directly.

A set is one `histories.json`, and since set 4 also a `banks.json`. `layout.py` gives the texts their days and expected results, and the benchmark reads the result when
`AGENT_MEMORY_PERSONA_SET` names it (`persona --split audit`). Sets 1 and 2 have an older format, which `to_rust.py` turned into
Rust; `score.sh` still runs them.
