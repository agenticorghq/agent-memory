# The eighth blind set

Twenty small memory banks about what people want, twelve about several people with the same kinds of facts (`groups.json`, 968 checks), and two persona histories (`histories.json`, 88 checks),
written on 2026-12-30. Set 7 is used up for the second reading of Recall. This one is mostly about what Recall is worst at: **questions about preferences and people that memory can't answer**, on
which today's version gives an answer to about half.

**Do not read `histories.json` or `groups.json` while you work on Recall, a verifier or its training data**, and do not quote them in
notes, messages or reviews. Leave `docs/plans/persona/v22-blind*` out of every search. `tools/blind-set/table.py` reports counts only.

| Group | Checks | Known | Without an answer | What memory has instead of the answer |
| --- | ---: | ---: | ---: | --- |
| **preferences, mostly open** | 560 | 200 (20 changed) | 360 | 160 `near`: the same person said something else on the subject. 120 `other`: somebody else said just that. 80 `nothing`. |
| **people, mostly open** | 408 | 144 (12 changed) | 264 | 108 `near`: others have that kind of fact, the person asked about doesn't. 72 `detail`: the fact is there without what is asked. 48 `stranger`: nobody of that name. 36 `nothing`. |
| histories | 88 | 52 | 32 | As in the older sets: homes and preferences that change, dates, two linked facts, other languages. The other 4 checks are 2 conflicts and 2 ambiguous questions. |

The texts are new, and the share of questions without an answer is higher than in older sets on purpose. So **compare candidates on this set, not one candidate on two sets**, and don't
read its totals as the share of right answers in real use.

## How large a difference it can show

The two numbers that count are taken over both groups together, `both, mostly open` in `table.py`: **624 questions without an answer and 344 known facts**. By simulation, with the paired sign test
of `table.py` at 5 % and a few more changed checks than between the last two versions (18 % of the questions without an answer and 8 % of the known facts; in set 7 it was 16 and 6.5 %):

| True difference | Seen on the 624 without an answer | Seen on the 344 known |
| --- | --- | --- |
| 4 points | in about 6 of 10 runs | |
| **5 points** | **in about 8 of 10** | in 7 to 9 of 10 |
| 6 points | in about 9 of 10 | |

So 5 points (about 31 fewer wrong answers) can be seen, and 2 or 3 points usually can't. On the 100 such questions of set 7, 10 points were seen in only 6 of 10 runs.
The questions of one bank share their memories, so the real chance is a little lower. One group alone needs a difference of about 6 to 8 points, and one kind of question 10 or more.

- **"Seen" is less than "passes the rule" below**, which also asks for no loss in many other numbers: with a true gain of 5 points on the 624 and no other change, it passes in about 6 of 10 runs. So a
  candidate that fails only by such a loss is unproven, not shown to be no better.
- **140 of the 624 are keyword searches.** Recall takes many of these by their words and lets no verifier judge them, so a new verifier or second reading may be unable to change them. Then the gain has to come from the other 484.

## How it was made

- **Authors:** eight separate sessions of a language model, each with only its own part of the brief ([banks](brief-open.md), [histories](brief.md)) and the format checker. None of them saw an older set, the training texts or this
  repository's code. All 34 trades are new.
- **Readers:** fresh sessions answered all 968 searches from the notes alone, without the expected answers. They agreed on 967, and were unsure about 18. Another session settled these. Every bank with a
  changed text was read again by others, in four more rounds: in the second they agreed on everything and were unsure about 23, in the last three there was no difference and no doubt. Between these, five
  keyword searches were only shortened and a few words were added to one note. The histories were checked against their brief three times, until nothing was found.
- **Compared before any run, by meaning and by words** (`tools/blind-set/overlap.py`): 1,943 texts with about 131,000 older ones, from all older sets and all training and practice texts on `main` and on all branches (as of 2026-12-30, 12:50 UTC), and
  with the sentences of the public tests Memora and BEAM (100K and 500K). A reader judged the 846 closest pairs. 58 places asked for or said the same as an older text, none of them from Memora or BEAM. Other sessions, which weren't told what the places
  resembled, replaced them together with their neighbors (in banks about people, that kind of fact for everybody), about 200 texts in all. The last comparison was clean. The first version on
  `main` (`8aeb6ff`) had not been compared with training files in `.jsonl`, which `overlap.py` skipped. Four of the 58 places were found only then and replaced, before anything was scored. One name that an older set had was replaced, too.
- **What the wording gives away:** a simple model that sees only the text of a search, and no memory, tells the two kinds apart better than chance (ridge regression on the embedder's vectors, each bank left out once: area under the curve 0.68, where 0.5 is
  chance; the reviewer's model of words and word pairs gives 0.72, and 0.69 for set 7). So compare
  both kinds of error, and don't take a gain in one alone for understanding.
- **All of them are language models**, so habits of wording may be shared. No native speaker has read the Spanish and Portuguese texts.
- The benchmark ran all 1,056 checks once without models, only to see that none stops with an error. Its results were not looked at.

## Fixed before scoring

- The files are sealed by `../v22-blind-8.sha256`.

  ```sh
  shasum -a 256 -c docs/plans/persona/v22-blind-8.sha256
  set=docs/plans/persona/v22-blind-8; first=<verifier-v5-multilingual, the published files>
  unset AGENT_MEMORY_DEEP_VERIFIER_DIR AGENT_MEMORY_SECOND_STAGE_ADAPTER AGENT_MEMORY_SECOND_STAGE_CHECK
  AGENT_MEMORY_DEEP_VERIFIER_DIR=<verifier-deep-v1> tools/blind-set/score.sh <clean checkout> $set <out>/deep-v1 $first
  AGENT_MEMORY_DEEP_VERIFIER_DIR=<candidate> tools/blind-set/score.sh <clean checkout> $set <out>/candidate $first
  python3 tools/blind-set/table.py <out>/deep-v1 <out>/candidate
  ```

  `<out>/*/second-reading` says which second reading was on, with a checksum of its files. The first run is always `main`. For a candidate that changes the program or the first verifier, the second run uses its checkout or its verifier (`--as old=new` in `table.py` when the folder has another name).
- **Nothing has been scored, also no baseline.** `main` runs together with the first candidate, on the same machine.
- **Each finished candidate is scored once**, after its own choices are final and after it has beaten `main` on the used-up sets 4 and 5 in both kinds of error. A second version of the same candidate needs a new set, and so does any
  change made because of a result here.
- **A candidate trained or tuned on new texts is compared with this set first**, before its training, by a script that prints counts only and writes down which lines of the training files to leave out:

  ```sh
  python3 tools/blind-set/overlap.py docs/plans/persona/v22-blind-8/{histories,groups}.json --also <folder of those texts> --drop 0.6 <file of lines to leave out>
  ```

  The limit stays at 0.6 for every candidate.
- **All rules below are for rows with verification on read.** "Clearly" means with a chance of luck of at most 5 % in `table.py`, and "no loss" means no loss with a chance of luck of at most 20 %.
- **These lines of `table.py` decide.** Under `both, mostly open`: `no answer` (the 624) and `known, not declined` (the 344). The *other* lines: the same two under each of the two groups; for the histories the first line (all 88 checks),
  `no answer, all` and `known, not declined`; and `known, not called a conflict or a choice` under `both, mostly open`, since a known fact that is called a conflict isn't declined and yet not answered.
- **A candidate is better at not answering** when it is clearly better on the 624, with no loss on the 344 and on the other lines.
  **It is better at answering** when it is clearly better on the 344, with no loss on the 624 and on the other lines.
- **A ranking is better** when `known, answer first` under `both, mostly open` is clearly better, with no loss on the 624, on the 344 and on the other lines.
- The kinds of questions (`near`, `other`, `detail`, `stranger`, `nothing`) show where a difference comes from. They decide nothing.
- An answer that Recall marks `unchecked`, because no verifier judged it, counts as an answer.
- Always report both kinds of error, for each group, in `../v22-blind-8-results.md`, also when a candidate is worse.
- Nothing in the texts is changed after the first run, also when an expected answer turns out to be debatable.
