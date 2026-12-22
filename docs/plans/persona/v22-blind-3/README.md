# The third blind set

Eight new persona histories (`histories.json`, 352 checks), written on 2026-12-22 because the second set has scored every verifier
so far, and because it had two gaps: only 24 ordinary questions without an answer, and none in another language than the memory.

**Do not read `histories.json` while you work on Recall, a verifier or its training data**, and do not quote it in
notes or pull requests. `tools/blind-set/table.py` reports counts only.

| Group | Checks | What they ask |
| --- | ---: | --- |
| ordinary, no answer | 80 | Everyday questions that memory cannot answer. For 56 it holds a statement on the same subject, for 24 nothing. |
| another language | 96 | A question in English, Spanish or Portuguese about a memory in another of the three: 16 for each of the six directions, 64 with an answer and 32 without. |
| same language | 48 | The same questions in the language of the memory (32 and 16), to tell the language from the question. |
| other | 128 | Homes and preferences that change, dates, two linked facts, conflicts, ambiguous questions: as in the older sets. |

So 128 of the 128 absent checks are real questions (24 of 96 before). The older sets' checks of privacy, tools, rules and capacity are left out:
they hardly depend on the verifier, and both older sets still have them. **Totals can therefore not be compared with those sets.**

- **Authors:** two Claude sessions of different sizes (Opus for histories 1 to 4, Sonnet for 5 to 8). They got only
  [the brief](brief.md) and were told to open nothing else. The repository's `START_HERE.md` may have been in their context;
  they were told to disregard it. The settings are ones that no earlier set uses.
- **Readers:** three fresh sessions with the same limits checked the expected answers, the first two all of them and the last the
  replaced ones. They found no wrong one. Eleven unclear ones were changed.
- **Overlap:** all texts were compared, by words and by meaning, with every earlier set, the training scripts and examples on `main`, and
  the examples for the next multilingual verifier (thread "Fix recall across different languages", as of 23:10 UTC). In three rounds
  21, 16 and 3 items came too close, and editors gave them new content, the first two rounds without being told what they
  resembled. The public reading tests used in training were not compared.
- **All of them are language models** of the family that also built Recall and wrote its training examples, so habits of
  wording may be shared. No native speaker has read the Spanish and Portuguese texts.

## Fixed before scoring

- The files are sealed by `../v22-blind-3.sha256` and committed before the first run. Before the seal, an earlier version ran once on the memory
  backend without models, only to see that all 352 checks execute; no result was looked at.

  ```sh
  shasum -a 256 -c docs/plans/persona/v22-blind-3.sha256
  tools/blind-set/score.sh <clean checkout> docs/plans/persona/v22-blind-3 <out dir> <verifier dir>...
  python3 tools/blind-set/table.py <baseline out dir> <out dir> --as verifier-v4=<new verifier>
  ```

- **Baseline:** `2ae32c9`, the `main` of the day, plus this set and the code that reads it. It is scored once with the published
  `verifier-v4` and `verifier-v4.1-multilingual`, and with the unpublished v4.2 and v4.3 of both kinds, with and without verification on read.
- **Each finished candidate is scored once**, after its own choices are final. A second version of the same candidate
  needs a new set; so does any change made because of a result here. A candidate trained on new texts is compared with this set by
  `overlap.py --also` first.
- **A candidate is better** when, with verification on read, it answers fewer absent questions and passes no fewer checks.
- **A candidate is better across languages** when, in the group "another language", it declines fewer known answers and answers no more
  absent questions. Report the group "same language" beside it: a loss there counts as a loss.
- Always report both kinds of error, for each group. Differences of a few checks can be luck; `table.py` prints how likely that is for the total.
- The three language versions of a question are not independent: a memory that isn't found fails all three.
- Nothing in the histories is changed after the first run, also when an expected answer turns out to be debatable.
