# The second v2.2 blind set

Eight new persona histories (`scenes-a.rs`, `scenes-b.rs`, 352 checks), written on 2026-12-22 because
[the first blind set](../v22-blind/README.md) had been scored. It is for comparing `main` with the retrained
answer checkers (verifiers).

**Do not read the two scene files while you work on Recall, a verifier or its training data**, and do not quote them in
notes or pull requests. `tools/blind-set/table.py` reports counts only.

- **Authors:** two Claude sessions of different sizes (Opus for part a, Sonnet for part b) wrote four histories each. They
  got only [the brief](brief.md) and were told to open nothing else. The repository's `START_HERE.md` may have been in
  their context; they were told to disregard it. The brief is the one of the first set, with settings no earlier set uses.
- **Second reader:** a fresh session with the same limits checked every expected answer. It found no wrong one and two
  unclear wordings, which were changed.
- **Overlap:** all texts were compared, by words and by meaning, with every earlier persona set, the training scripts and
  examples on `main`, the learning tests, and the training examples of the branch for `verifier-v4.2`
  (`claude/project-thread-wqibyo`, `2025ef1`). Twelve items came too close or used a pattern too often. A fresh editor
  gave them new content without being told what they resembled. One name was replaced. What remains alike comes from the format, such as "Where does X live?".
  The public reading tests used in training were not compared.
- **All of them are language models** of the family that also built v2.2 and wrote its training examples, so habits of
  wording may be shared. The replay and the kinds of question are those of the earlier sets; only the text is new.

## Fixed before scoring

- The files are sealed by `../v22-blind-2.sha256` and committed before the first run.
- Seed and options are those of the first blind set. `tools/blind-set/score.sh` runs them:

  ```sh
  shasum -a 256 -c docs/plans/persona/v22-blind-2.sha256
  tools/blind-set/score.sh <clean checkout> docs/plans/persona/v22-blind-2 <out dir> <verifier dir>...
  python3 tools/blind-set/table.py <baseline out dir> <out dir> --as verifier-v4=<new verifier>
  ```

- **Baseline:** `851af42`, the last `main` before #37, which has a known small loss in Recall from false conflicts. It is scored
  once with `verifier-v4` and `verifier-v4.1-multilingual`, with and without verification on read.
- **Each finished candidate is scored once**, after its own choices are final. A second version of the same candidate
  needs a new set; so does any change made because of a result here.
- Reported per row: checks passed of 352, questions answered although memory has no answer (`injected`), and known answers
  that were declined. The last two belong together: declining everything would make the second one perfect.
- **A candidate is better** when, with verification on read, it answers fewer absent questions and passes no fewer checks.
  Differences of a few checks can be luck; `table.py` prints how likely that is.
- Only 24 of the 96 absent checks are real questions that memory cannot answer. The others test privacy, sources and dates.
- Nothing in the histories is changed after the first run, also when an expected answer turns out to be debatable.
