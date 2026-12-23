# Making and scoring a blind set

A blind set measures Recall on text that nobody tuned for. It is used up once a result has led to a change.

1. Let authors who have not seen the repository write histories from a brief, such as
   [the last one](../../docs/plans/persona/v22-blind-3/brief.md). `check.py` tests the format.
2. Let another fresh reader check every expected answer.
3. `overlap.py` lists the texts closest to older sets and to training examples; `--also` adds examples that are not on `main` yet.
   Have those that say the same replaced by somebody who isn't told what they resembled, and repeat 2 and 3 for the new texts.
4. Seal the histories, with the rule for reading the result, and commit before the first run.
5. `score.sh` builds and runs a checkout; `table.py` summarizes a run or compares two.

A set is one `histories.json`. `layout.py` gives its texts their days and expected results, and the benchmark reads that file when
`AGENT_MEMORY_PERSONA_SET` names it (`persona --split audit`). Sets 1 and 2 have an older format, which `to_rust.py` turned into
Rust; `score.sh` still runs them.
