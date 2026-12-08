# I3 (fixes): event dates, facts in timeline position, outdated facts, facts generator

No dataset text here, and no paid call was made in this cycle: extraction replays the recorded I2 outputs
(`extract_cache_v2`, 18,464 sessions, `gpt-4o-mini`) and every figure is a free metric. Raw numbers:
`f1_*.json`, `f3_contradictions.json`, `coverage*.json`, `coverage.md`, `retrieval.md`, `qa_batches_*.json`,
`s1_*.md`, `s3_*.md`. Tools: `tools/lme_i3_pack.py`, `lme_i3_eval.py`, `lme_i3_contradictions.py`,
`lme_i3_batches.py`; the bench subcommands `event-dates` and `extract-sessions`, and the bench flags
`--no-date-events` and `--no-supersede-extracted` (both give the I2 behaviour, for before and after).

**Replays use the I2 prompt key.** The recorded outputs are keyed by a hash of (schema, system prompt, input).
The I3 extraction prompt (`Profile::Conversation`) differs from the I2 text (rule 2 on dates, rule 7 on
single-valued predicates), so its key differs and a replay under it is a miss, an error, never a silent reuse
of an old output. The I2 text is kept byte for byte as `Profile::ConversationI2` (`--prompt conversation-i2`;
a test pins its hash and another that an I2 recording is not replayed under the new prompt). Every replay in
this document ran with `--prompt conversation-i2`: the I2 recordings, extracted with the I2 prompt. The new
prompt only affects future extractions (a live run would write new recordings, with a cost).

## Summary

| Fix | What changed | Fit-half measure (free) | Confirm half |
| --- | --- | --- | --- |
| F1 event dates | the validator dates an event the model left on the episode's day by the one date its text names (absolute date, `yesterday`, `N days/weeks ago`, `last <weekday>`, month and day); prompt rules tightened for future extractions | events dated away from the session day: 37.8 % to 37.9 % (3,085 to 3,093 of 8,170) | 36.8 % to 36.8 % (3,014 to 3,016 of 8,195) |
| F2 facts in timeline position | each fact is a history item of its own, dated by its `valid_from`, in date order among the packed sessions; official template unchanged | evidence by text or facts, all turns: 99.0 to 99.0 (cap 4,000) | 96.7 to 96.2 (one question), `day` variant 96.7 |
| F3 outdated facts | `LIVES_IN`, `WORKS_AT`, `WORKS_AS` registered as cardinality one with synonyms read as them; the link stage supersedes extracted claims across sessions | contradictory pairs among packed facts: 0 before, 0 after (none existed) | 0 before, 0 after |
| F4 facts generator | tuning `fg=N`: a recall that names `kinds` draws N candidates per generator, so a facts-only recall is not limited to the 50 shared ones | facts per question 54 to 108; facts alone cite all evidence turns for 93.3 % to 93.8 % | 89.1 % to 91.0 % |

The honest reading: F1 and F3 are built, tested and generic, but the recorded extraction gives them almost
nothing to work on (below); F4 doubles the facts and lifts facts-only coverage; F2 changes the shape of the
context at equal coverage. None of this is a QA result: the GPT-4o check is deferred to the owner.

## F1: event dates at apply time

`ingest::validate` (V10) now sets `valid_from` of an `event` from its text when the model left it on the
episode's UTC day and the text names exactly one earlier day (`read/recall/dates.rs`, built on the I1 temporal
spotter's calendar helpers). Never resolved, by construction: two different dates in one text, `a couple of`,
`a few`, approximate counts (`about three weeks ago`), months and years ago, weekends, seasons, a date after the
episode, a sentence that sounds like a plan or a wish (`will`, `plans`, `thinking of`, `going to`...), a
recurring date (birthday, anniversary, `born`), and every kind other than event. `EngineConfig.date_events`
(default on) switches it.

Replay of the I2 cache (fit half: 9,026 unique sessions, 8,170 events; confirm: 9,130 and 8,195), events whose
`valid_from` is on another day than the session:

| half | before | after |
| --- | ---: | ---: |
| fit | 37.8 % (3,085) | 37.9 % (3,093) |
| confirm | 36.8 % (3,014) | 36.8 % (3,016) |

The whole cache (`f1_event_dates.json`, 16,679 events): the model dated 35.9 % away from the session day, 64.1 %
(10,686) are on the session day, and the text rule resolves **10** of them (0.06 %). Why so few: of the 10,686,
8,883 contain no date expression at all (the user gave no time), 798 say `recently`, `today` or `this week`,
845 carry an ISO date that is already the session's own day or sits in a plan, 95 say `last <weekday or unit>`
and 19 an `N units ago` that is approximate or a plan. The "about half the events carry the session date" of I2
is mostly information the conversation does not contain, which no apply-time rule can add.

Spot checks of the 10 (paraphrased), all past-tense reports with one date: a sale announced on a February day
(the session was in May); a bakery visit 8 days before the session; a job interview and two shoe-care events on
the days before it; a nature-reserve trip, a bird sighting and a feeder installed on stated dates of the same
spring. Two checks changed the rules: a birthday date, a `born on` date and a `task` from last Tuesday's call
were dated by the first version and are now left alone (a recurring or stated-in-passing date is not when the
event happened), as were `plans to clean shoes worn on ...` and `about three weeks ago`.

Prompt (future extractions, `prompt.rs`): the text and `valid_from` must name the same day; when the user gives
no time or an expression that does not give one day, `valid_from` is the reference time, no date is written and
none is guessed, and the user's own words stay in the text so the validator can resolve them.

## F2: facts in timeline position

`lme_i3_pack.py`: each fact is `### Session N:` / `Session Date: <fact date>` / `Session Content:` and one
assistant turn `Note: <fact text>`, with the dataset's own date format, numbered after sorting by date like the
official builder; the sessions around them are the I1 packing (2 whole sessions plus rounds) in what the facts
leave of the same 16k cap. The facts take at most 4,000 tokens, in retrieval order. `day` is the ablation with
one dated item per fact day (`Notes:` and `- <fact>` lines): fewer headers.

Coverage on the same I2 facts (54 per question), `coverage.md`: by text or facts, all evidence turns, ALL
retrieval-scored questions:

| | I2 (one notes block) | F2 per-fact items | F2 `day` items |
| --- | ---: | ---: | ---: |
| fit | 99.0 (text 93.3) | 99.0 (91.8) | 99.0 (93.3) |
| confirm | 96.7 (91.0) | 96.2 (90.0) | 96.7 (91.0) |

Per-fact items cost about 100 characters of template each, which comes out of the sessions' text; the fit half
ties and the confirm half is one temporal-reasoning question lower (98.4 to 96.9 within it). The `day` format
keeps coverage on both halves.

Structure tests (`lme_i3_batches.py`, the dry run): every item parses as an official history item; numbering 1..n;
every fact item is an engine-retrieved fact's text under that fact's own date in the dataset format; facts and
sessions together are in date order; the facts fit their cap; sessions verbatim; no label field; the history
under the cap; eight negative controls (label leak, edited fact, invented fact, fact under another date, fact
moved out of date order, facts over their cap, wrong question date, edited turn) are all caught.

## F3: outdated facts

Mechanism (tests in `tests/extraction.rs` and `ingest/tests.rs`, both backends): `model::predicates` registers
`LIVES_IN`, `WORKS_AT` and `WORKS_AS` (cardinality one, family attribute) and reads synonyms (`RESIDES_IN`,
`EMPLOYED_BY`, `HAS_JOB_TITLE`, ...) as them (`canonical`, applied by the validator); the existing link-stage
supersession (storage §3.3) then ends the older value at the newer `valid_from` across sessions.
`EngineConfig.supersede_extracted` (default on) switches it for extracted memories. The history stays:
`as_of` before the change returns the old value (a test), and S1's gates hold (below).

Measure (`lme_i3_contradictions.py`: same subject, single-valued predicate, different object, both current,
among the facts the reader context packs): **0 pairs before and 0 after**, on both halves, with the I2 facts
(54 per question) and with the F4 facts (81 packed). It was 0 before the change: only 97 to 100 of the 500
questions' retrieved facts (0.10 to 0.17 per question) carry a single-valued predicate, and no question had two
values of one. The contradictions behind I2's knowledge-update losses are in free-text facts and under
multi-valued verbs (`HAS`, `OWNS`, `PREFERS`), which no registry entry can safely call single-valued: the
loose count (same subject and predicate, different object, any predicate) is 2,272 pairs on the fit half, nearly
all legitimately different things. The change did alter the facts of 6 of 500 questions (3 with a triple hidden:
a job, and two residences, one of them an office wrongly tagged `LIVES_IN`).

A first version also registered `NAMED` and `HAS_BIRTHDAY`; the run showed "the cat is named X" ended by "the
dog is named Y" (one subject, two named things), so both were removed. The remaining lever is upstream: a live
extraction that offers `current_memories` lets the model supersede by ref (V7); in the recorded run none were
offered. That needs a new, paid extraction.

## F4: the facts generator

`RecallTuning.facts.generator_size` (`fg=N` in `--tune`; default off): when a recall names `kinds`, each
generator (lexical, vector, graph) returns N candidates instead of 50 before the kinds filter. In a store where
raw events and extracted facts match alike, the top 50 of every list are about half events; the facts-only
second recall of the benchmark was limited by it, not by `k = 100`. Test: 120 events and 40 facts that match a
query equally, a facts-only recall returns fewer than 40 facts without `fg` and all 40 with it, and a recall
without `kinds` is unchanged. The ranking metrics of the mixed ranking are unchanged (`retrieval.md`: best and
bestfg rows equal the I2 ones).

Facts per question (recall `k = 100`, `max_tokens = 8,000`, the two recalls of I2): **54.1 to 108.2** (fit),
52.0 to 107.8 (confirm). Facts alone (every retrieved fact, no cap), share of questions whose facts cite ALL
evidence turns, by type, before to after (`coverage.md` has fit and confirm, all and any):

| type (confirm half) | n | before | after |
| --- | ---: | ---: | ---: |
| ALL | 211 | 89.1 | 91.0 |
| single-session-user | 32 | 90.6 | 96.9 |
| single-session-assistant | 3 | 100.0 | 100.0 |
| single-session-preference | 15 | 73.3 | 73.3 |
| multi-session | 61 | 86.9 | 88.5 |
| temporal-reasoning | 64 | 89.1 | 90.6 |
| knowledge-update | 36 | 97.2 | 97.2 |

Fit half ALL: 93.3 to 93.8. Overall evidence coverage (text or facts) is saturated and does not move: 99.0 and
96.7 for I2, F2+F4 `day` 99.0 and 96.7, per-fact items at the 4,000 cap 99.0 and 96.2 (81 facts fit; 6,000
tokens would hold all 108 and costs 1 point on the fit half). The 16k cap is unchanged (mean 16,040 to 16,050).

## QA batches for the confirm half (not run)

`/home/user/lme-e2/qa_i3/batches/` (`manifest.json`, `<cond>_NN.jsonl`, 25 rows each, 11 files per condition,
the same questions, template and files as I2: 211 scored plus 41 abstention and unscored). Sessions come from the
`best` ranking exactly as in I2; only the facts differ.

| condition | context | facts per prompt | sessions or rounds | mean tokens | evidence by text or facts (all turns / all sessions) |
| --- | --- | ---: | ---: | ---: | ---: |
| **`i3_best`** | per-fact dated items in date order (F2) from the facts generator (F4), facts at most 4,000 tokens, 2 sessions plus rounds to 16k | 80.8 | 11.3 | 16,049 | 96.2 / 97.2 |
| `i3_day` | the same facts, one dated item per fact day | 107.5 | 13.5 | 16,052 | 96.7 / 97.6 |
| `i3_f2` | the I2 facts (no `fg`), per-fact items: isolates F2 | 51.9 | 13.7 | 16,047 | 96.2 / 97.2 |

The dry run (`qa_batches_dry_run.json`, I2's validator extended as above, plus the answer and judge round trip
through the spike's tools) passed: 756 prompts, 0 failures. No reader or judge model was called. Compare with
I2's `i2_best` (85.3 % overall, temporal 79.1, knowledge-update 87.2) once the owner runs the check.

## Gates

S3 on both backends, default and `--tune tw=1.5,av=2`: the four reports are identical to the I2 (and I1)
`s3_*` files (`s3_*.md`). S1 on both backends: 89 pass, 0 fail, `contradiction_leakage` 0.000, `history_recall`
1.000 (`s1_*.md`). `run --suite all` on both backends gives the same results as before (S10: one failure at
`s10_boundaries_p1a:33`, a `list` total, present on the I2 binary too and outside the P1a exit; E2-report.md).
`cargo test --workspace` (173 tests), clippy with `-D warnings`, fmt, the fixture validator and the codegen
check pass.

## Reproduce (no paid call)

```
agent-memory-bench event-dates --cache extract_cache_v2 --out changed.jsonl
agent-memory-bench extract-sessions --data <spike data> --cache extract_cache_v2 --provider replay \
    --half fit --all --prompt conversation-i2 [--no-date-events]
agent-memory-bench longmemeval --data <spike data> --backend memory --out runA --episodes \
    --extract-cache extract_cache_v2 --prompt conversation-i2 --extra-emb <i2 run1>/embedding_misses \
    --tune best:tw=1.5,av=2 --tune bestfg:tw=1.5,av=2,fg=300 --k 100 --max-tokens 8000 \
    [--no-date-events --no-supersede-extracted]          # the I2 behaviour: run B
lme_i3_eval.py / lme_i3_contradictions.py / lme_i3_batches.py as in their headers
```
