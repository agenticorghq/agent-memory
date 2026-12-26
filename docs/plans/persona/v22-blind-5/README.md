# The fifth blind set

Eight new persona histories (`histories.json`, 352 checks) and ten small memory banks (`banks.json`, 240 checks), written on 2026-12-26. The
fourth set was used during Stage 1/Stage 2 evaluation; this set is sealed unopened for paired Stage 1 vs Stage 1 + Stage 2 evaluation (`T-A678`).

**Do not read `histories.json` or `banks.json` while you work on Recall, a verifier or its training data**, and do not quote them in
notes or pull requests. `tools/blind-set/table.py` reports counts only.

| Group | Checks | What they ask |
| --- | ---: | --- |
| ordinary, no answer | 80 | Everyday questions that memory cannot answer. For 56 it holds a statement on the same subject, for 24 nothing. |
| another language | 96 | A question in English, Spanish or Portuguese about a memory in another of the three: 64 with an answer and 32 without. |
| same language | 48 | The same questions in the language of the memory (32 and 16). |
| other | 128 | Homes and preferences that change, dates, two linked facts, conflicts, ambiguous questions. |
| **small banks** | 2 × 120 | Ten banks of 5 to 30 memories (158 in all) with 12 searches each: 8 with an answer and 4 without. |

The first four groups have the exact form of [the fourth set](../v22-blind-4/README.md), and `table.py` counts them apart from the banks, so there are again
352 checks with 128 questions without an answer and 208 known facts. The texts are new, so **compare verifiers on this set, not
one verifier on both sets**.

**Small banks.** Seven are in English, one in Spanish, one in Portuguese, and one mixes the three, also between search and memory. The
search is made as over MCP: a query, no `about`, the server's default limits. A quarter of the searches is keywords instead of a question. In five banks
every memory has tags, in the others about half. Each bank runs twice, **as saved** and **without its tags**, to show what tags do.
For each search with an answer one memory settles it, and three things are counted: whether it is answered at all, whether that memory
is among the first ten, and whether it **comes first**. In the eight larger banks one search is about something that a later note changed; there the later one must come first.

- **Authors:** four isolated subagent sessions (two for histories 1 to 4 and 5 to 8, two for banks 1 to 5 and 6 to 10). They received only
  [the brief for histories](brief.md) or [for banks](brief-banks.md) and were instructed to read no other repository files. No earlier brief has these settings.
- **Readers:** one fresh isolated session checked every expected answer in `histories.json` and found `0` wrong, `1` unclear, and `1` badly worded; both were reworded.
  Another fresh isolated session answered all 120 searches of `banks.json` without seeing the expected answers and agreed on **120/120**.
- **Overlap:** all 815 new texts were compared by IDF-weighted lexical overlap and entity/name collision against 65,692 existing texts across all earlier blind sets,
  `tools/train-*`, and `crates/agent-memory-testkit/tests/data/` (`0` name collisions). A fresh isolated judge reviewed the top 45 lexical pairs (`35` format-only,
  `10` flagged across 7 items). All 7 items were replaced by an isolated author who was not told what they resembled, and one replacement with a residual lexical match
  was replaced again. (Full semantic embedding overlap via `tools/blind-set/overlap.py` requires `torch`, `transformers`, and `granite-r2`, which are not installed in the
  local authoring sandbox; it can be run on the evaluation worker prior to scoring if desired.)
- **All of them are language models**, so habits of wording may be shared. No native speaker has read the Spanish and Portuguese texts.

## Fixed before scoring

- The files are sealed by `../v22-blind-5.sha256` and committed before the first run. Before the seal, they ran once on the memory
  backend without models, only to see that all checks execute; no result was looked at.

  ```sh
  shasum -a 256 -c docs/plans/persona/v22-blind-5.sha256
  tools/blind-set/score.sh <clean checkout> docs/plans/persona/v22-blind-5 <out dir> <verifier dir>...
  python3 tools/blind-set/table.py <baseline out dir> <out dir> --as verifier-v5-multilingual=<new verifier>
  ```

- **Each finished candidate is scored once**, after its own choices are final: a verifier, or a change to Recall such as its ranking. A second version of
  the same candidate needs a new set; so does any change made because of a result here.
- **A candidate trained or tuned on new texts is compared with this set first**: `overlap.py histories.json banks.json --also <folder of those texts>`. A
  fresh session reads its output and names only the training texts to drop, because the output quotes this set. A script may do the same without
  a reader, if it drops texts by a limit fixed beforehand and prints counts only.
- **A verifier is better** when, with verification on read, it answers fewer of the 128 absent questions and passes no fewer of the 352 checks.
- **A ranking is better** when, in the small banks as saved, the answer comes first more often, no fewer checks pass there, and no fewer of the 352 pass.
- **Across languages** the rule of the third and fourth sets holds: fewer known answers declined, no more absent questions answered, and no loss in the same language.
- An answer that Recall marks `unchecked`, because no verifier judged it, counts as an answer.
- Always report both kinds of error, for each group. Differences of a few checks can be luck; `table.py` prints how likely that is. The two
  runs of a bank are not independent, nor are the three language versions of a question.
- Nothing in the texts is changed after the first run, also when an expected answer turns out to be debatable.
