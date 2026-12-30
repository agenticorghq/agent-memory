# The seventh blind set

Eight new persona histories (`histories.json`, 352 checks), ten small memory banks (`banks.json`, 240 checks) and twenty banks that each test
one thing (`groups.json`, 420 checks), written on 2026-12-30. Sets 1 to 6 are used up. This one is for the next version of Recall's answer check (`T-A1410`), which should decline
fewer known preferences than [`verifier-deep-v1`](../../v2.2-deep-verifier.md) without more wrong answers, and it also covers questions that were asked before without an answer yet,
questions about the past, answers spread over several conversations, and facts that changed more than once.

**Do not read `histories.json`, `banks.json` or `groups.json` while you work on Recall, a verifier or its training data**, and do not quote them in
notes, messages or pull requests. Leave `docs/plans/persona/v22-blind*` out of every search. `tools/blind-set/table.py` reports counts only.

| Group | Checks | What they ask |
| --- | ---: | --- |
| ordinary, no answer | 80 | Everyday questions that memory cannot answer (including 16 where the question was previously asked and left open). For 56 it holds a statement on the same subject, for 24 nothing. |
| another language | 96 | A question in English, Spanish or Portuguese about a memory in another of the three: 64 with an answer and 32 without. |
| same language | 48 | The same questions in the language of the memory (32 and 16). |
| other | 128 | Homes and preferences that change, dates and past `as_of` snapshots, two linked facts across conversations, conflicts, ambiguous questions. |
| small banks | 2 × 120 | Ten banks of 5 to 30 memories with 12 searches each, 8 with an answer (including 4 facts that changed twice) and 4 without (including 4 previously asked unanswered questions); as saved and without tags. |
| **preferences** | 180 | What people want, avoid or insist on: 120 known (20 of them changed, 6 changed twice) and 60 without an answer (including 7 previously asked unanswered questions). |
| **people** | 120 | Five banks of 6 to 8 people with the same kinds of facts, asked by name: 80 known (10 changed, 2 changed twice), 40 without an answer (including 2 previously asked unanswered questions). |
| **messages** | 2 × 60 | Two notes on each subject, and a stored message that repeats one of them: 30 conflicts, 15 facts, 15 changes. |

The format, size and rules match [the sixth set](../v22-blind-6/README.md) exactly, so there are again 352 history checks (128 without an answer, 208 known facts), 2 × 120 small-bank checks, and 420 group checks (1,012 checks in all; about a third have no answer in memory). The texts are new, so **compare candidates on this set, not one candidate on two sets**.

- **Authors:** eight separate sessions of a language model (Authors A–H), two each for histories, small banks and preferences, one for people and one for messages. Each session received only its own brief ([histories](brief.md), [small banks](brief-banks.md), or [groups](brief-groups.md)) and the format checker, and read no older blind sets or training files. All 38 trades are new and disjoint from sets 1 to 6.
- **Readers:** four fresh read-only QA sessions checked every history, bank, preference, person and message entry (all 1,012 checks). They caught 2 minor phrasing nits in `histories.json`, 2 borderline `near` leaks, 4 conflict pairs in `messages` where one source sounded authoritative, and 4 partial first-name leftovers from name deduplication; all were fixed and re-validated with `check.py`, `groups.py --check`, `layout.py` and `groups.py`. Independent review by `@noah` follows before merge.
- **Overlap:** all 1,715 new texts (of 4 or more words) and all 175 extracted person/entity names were checked programmatically against 97,819 older texts from every earlier blind set (`v22-blind` through `v22-blind-6`), the persona practice/audit suites (`crates/agent-memory-testkit/src/persona/**`, `docs/plans/persona/m*`), all training files on `main` (`tools/train-*/**/*.txt`, `crates/agent-memory-testkit/tests/data/**/*.txt`), and `tools/**/*.py` (including `tools/public-tests/beam.py`):
  - **Name reuse:** 18 person names that appeared in older sets (11 in structured fields + 7 in full-text 2-word scan) and 3 names shared across authors within set 7 were replaced with verified-unused names, bringing name reuse against the older corpus and duplicate towns within set 7 to **0**.
  - **Exact masked sentence matches:** 6 `ask_address` questions (made alike by the format itself, e.g. "Where does X live?") and 0 story/fact sentences.
  - **Rare-word IDF overlap (same `by_words` algorithm as `tools/blind-set/overlap.py`) and 5-gram check:** 0 copied stories or sentences; the top lexical matches are format-mandated `ask_address` and `ask_timeline` templates or single shared trade nouns in unrelated contexts.
  - **Semantic & public-test overlap pass:** `tools/blind-set/overlap.py` flagged 34 semantic-overlap items against older sets and 2 colliding person names against public tests (0 matching texts). All 34 items (plus same-kind neighbors in `groups.json` banks 10–14) and both person names were replaced with fresh trade-specific subjects and verified-unused names; all 81 affected checks were answered blindly by fresh read-only readers without expected answers (81/81 match) before resealing.
- **All of them are language models**, so habits of wording may be shared. No native speaker has read the Spanish and Portuguese texts.

## Fixed before scoring

- The files are sealed by `../v22-blind-7.sha256`. Before the seal, every file passed `check.py`, `groups.py --check`, `layout.py` and `groups.py` (producing 53 replay runs and 1,012 checks).

  ```sh
  shasum -a 256 -c docs/plans/persona/v22-blind-7.sha256
  set=docs/plans/persona/v22-blind-7; first=<verifier-v5-multilingual, the published files>
  unset AGENT_MEMORY_DEEP_VERIFIER_DIR AGENT_MEMORY_SECOND_STAGE_ADAPTER AGENT_MEMORY_SECOND_STAGE_CHECK
  tools/blind-set/score.sh <clean checkout> $set <out>/none $first
  AGENT_MEMORY_SECOND_STAGE_ADAPTER=<adapter file> tools/blind-set/score.sh <clean checkout> $set <out>/adapter $first
  AGENT_MEMORY_DEEP_VERIFIER_DIR=<verifier-deep-v1> tools/blind-set/score.sh <clean checkout> $set <out>/deep-v1 $first
  AGENT_MEMORY_DEEP_VERIFIER_DIR=<candidate> tools/blind-set/score.sh <clean checkout> $set <out>/candidate $first
  python3 tools/blind-set/table.py <out>/deep-v1 <out>/candidate
  ```

  `<out>/*/second-reading` says which one was on, with a checksum of its files.
- **Nothing has been scored yet, also no baseline.** The rows to compare with run on a host with the verifier models installed, keeping counts only (`strip.py` / `table.py`).
- **Each finished candidate is scored once**, after its own choices are final: a verifier, a second reading, or a change to Recall such as its ranking. A second version of
  the same candidate needs a new set; so does any change made because of a result here.
- **A candidate trained or tuned on new texts is compared with this set first**, before its training, by a script that prints counts only and writes down which lines of the training files to leave out:

  ```sh
  python3 tools/blind-set/overlap.py docs/plans/persona/v22-blind-7/{histories,banks,groups}.json --also <folder of those texts> --drop 0.6 <file of lines to leave out>
  ```

  The limit stays at 0.6 for every candidate.
- **All rules below are for rows with verification on read.** "Clearly" means with a chance of luck of at most 5 % in `table.py`, and "no loss" means no loss with a chance of luck of at most 20 %.
- **A second reading is better at preferences** when it declines clearly fewer of the 120 known ones than `verifier-deep-v1`, with no loss on the 60 without an answer.
  **It is better altogether** when there is also no loss on the 128 absent questions, on the 352 checks, and on the 40 questions about people without an answer.
- **A verifier is better** when it answers clearly fewer of the 128 absent questions, with no loss on the 352 checks.
- **A ranking is better** when, in the small banks as saved, the answer comes first clearly more often, with no loss on all checks there and on the 352.
- **A better handling of conflicts** shows clearly more of the 30 disagreements with the messages, with no loss on the known facts about people (`not called a conflict or a choice`) and on the 352 checks.
- **Across languages** is better when clearly fewer of the 64 known answers are declined, with no loss on the 32 absent ones and on the 48 checks in the same language.
- **Known facts and changes in the last three groups:** `Passed` only asks that the right memory is among the first ten and that Recall calls the question `answerable`. Whether it comes before an outdated one is in `Answer comes first`.
- An answer that Recall marks `unchecked`, because no verifier judged it, counts as an answer.
- Always report both kinds of error, for each group, in `../v22-blind-7-results.md`, also when a candidate is worse.
- Nothing in the texts is changed after the first run, also when an expected answer turns out to be debatable.
