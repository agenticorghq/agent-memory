# M18 · What changed in Recall

[Results](m18-results.md) · [Architecture](m18-architecture.md) ·
[Evaluation plan](m18-plan.md) · [Paired results](m18-quality.json) ·
[Reproduction](m18-verification.md)

**M18 gained `+31` passes (`0` losses) across the 48 previously disclosed
histories (`176/176` on disclosed M17) while maintaining `0` unsupported
returns across every disclosed and unseen checkpoint, but gained only
`+1` (`156 → 157/176`) on the four sealed M18 independent histories.**
That result falls `16` checks short of the `173/176` (`98%`) release
gate. We retained the first scoring run unconditionally with no post-hoc
changes to the reader or expectations.

## Four sealed M18 independent histories

[Fixture and scoring inputs](m18-independent.sha256) were pinned at
`04caba3` before Track 3 implementation began (`0` query overlaps across
all 1,872 prior checkpoints). Three setup checks in
[audit-identity-preflight.rs](audit-identity-preflight.rs) passed in a
disposable M17 export. Both frozen readers (`59fc8f2` and `a416015`)
completed the single independent scoring run with strict exit `1`.

| Measure (4 sealed M18 histories) | M17 | M18 |
| --- | ---: | ---: |
| Total passed out of 176 | 156 (88.6%) | **157 (89.2%, +1)** |
| Supported Recall on 72 answerable requests | 57 | **58 (+1)** |
| Unsupported returns on 44 absent requests | 0 | **0** |
| Missed answerable requests | 15 | 14 |
| Correctly identified disagreements | 0/4 | 0/4 |
| Correctly identified ambiguous requests | 3/4 | 3/4 |
| Connected multi-hop records | 4/4 | 4/4 |
| All checks with a missing rule | 0 | **0** |
| All checks with forbidden evidence | 0 | **0** |
| Abstention precision | 68.8% (44/64) | **69.8% (44/63)** |
| Mean tokens per independent Recall | 93.14 | 93.51 |

## Same 48 previously disclosed histories (12 groups)

All 12 groups were paired between frozen M17 (`59fc8f2`) and frozen M18
(`a416015`) via `persona_pair` and `tools/m16/compare.py`, keeping the
registered M15 identity correction (SHA-256 `79caede4...`).

| Group | M17 | M18 | Delta |
| --- | ---: | ---: | ---: |
| Fit | 176 | 176 | 0 |
| Confirm | 172 | 172 | 0 |
| Held out in the original suite | 164 | 164 | 0 |
| Original audit | 173 | 173 | 0 |
| M8/M9 | 163 | 163 | 0 |
| M10 | 173 | 174 | +1 |
| M12 | 161 | 164 | +3 |
| M13 | 163 | 163 | 0 |
| M14 | 156 | 159 | +3 |
| M15 repaired | 139 | 139 | 0 |
| M16 | 156 | 162 | +6 |
| M17 (now disclosed) | 158 | **176** | **+18** |
| **Passed out of 2,112** | **1,954** | **1,985** | **+31 / −0** |
| Supported Recall out of 864 | 731 | **754** | **+23** |
| Unsupported returns out of 528 | 0 | **0** | 0 |
| Missing rules / forbidden hits | 0 / 0 | **0 / 0** | 0 / 0 |
| Tokens on 731 shared correct answers | 98,382 | 98,375 | −7 |

## What M18 improved in the reader

1. **Chronology (`chronology/`):** Fixed a bug in `source.rs` where
   `-ing` surnames and nouns (`Benning`, `spring`, `meeting`) were
   misclassified as gerund verbs, fixed Porter-stem handling of `"lay"`
   (`"lai" → "instal"`), fixed noun homonyms (`set`/`cut`/`read`/`put`)
   falsely invalidating dates as reduced relatives, fixed broken milestone
   stems (`deliv`, `instal`, `assembl`, etc.), added scoped colon-date
   headings (`"Closing note for X, May 10, 2024:"`), and generalized
   imperative ordering forms and shared-head coordinated modifiers.
2. **Conflict & ambiguity (`decision/reports/`):** Resolved `report_names`
   when a conflict query names `>= 2` graph entities, supported 2-sentence
   attributed reports with trailing signature/delivery metadata, added
   scalar readings (`score`, `rate`, etc.), comma-fronted yes/no
   disagreements, topic-bound `"no"`/`"without"` denials, frame-scoped
   qualifier separation without mixing claim vs attribution qualifiers,
   and `Claim::same_value` so agreeing timestamp qualifiers do not block
   yes/no predicate disagreements.
3. **Ground & linked routes (`decision/ground/`, `decision/linked.rs`):**
   Added `Where's`/`What's` contraction parsing, noun-phrase guards on
   storage-verb homonyms (`the backup set`), container-noun skipping
   (`roll of ...`), intransitive storage verbs (`lives/stays/sits`),
   temporal subordinate clauses, coordinated `"how"` method witnesses,
   and `focus()` stopping before embedded owner names.

## Root-cause diagnosis of the 19 sealed M18 misses (why rule expansion plateaus)

After freezing `a416015` and retaining the `157/176` run, we inspected
all 19 misses on the four unseen M18 personas (`Henrik Sjöberg`,
`Raúl Mendoza`, `Katrin Lindner`, `Chiara Ferretti`). Every miss was an
abstention (`14` answerable, `4` conflicts, `1` ambiguity):

* **Direct recall (3/4 missed):** Unlisted verb/noun synonyms —
  `"stows"` not in `location_verb`, `"assortment"` not in
  `container_classifier`, and `"puts out"` leaving `"out"` in `keys`.
* **Incompatible records (4/4 missed):** Unlisted units, document nouns,
  and state antonyms — `"26.5 / 28.0 degrees Celsius"` (temperature unit
  absent from `measured_unit`), `"docket"` / `"printout"` absent from
  `document`, `"repaired ... in working order"` vs `"unrepairable ...
  broken"`, `"removed from"` vs `"left on"`, and dilution ratios
  (`"one part stock to two/four parts water"`).
* **Chronology (10/12 missed):** Compound coordinated clauses with one
  explicit date (`"On {date}, A and B"` marking both verbs `Unverified`
  via `coordinated_date`), coordinated gerunds (`"spinning and bottling"`),
  irregular past `"hung"` not mapping to `"hang"` (`"instal"`),
  `"went by"` interval wording, and quantity/modifier paraphrase
  (`"six rolls of street-market negatives"`, `"photographs"` vs `"prints"`).
* **Ambiguity (1/4 missed) & Preference (1/12 missed):** Periods inside
  `"11:30 a.m."` / `"3:00 p.m."` and cross-clause paraphrase
  (`"while a volunteer diagnoses"` vs `"during diagnostics"`).

**Key empirical conclusion for M19:** Across five successive unseen
independent groups (`M14: 156`, `M15: 139`, `M16: 156`, `M17: 158`,
`M18: 157`), expanding closed-world lexical lists reliably lifts known
histories (`1,954 → 1,985/2,112`) while hitting an `~89%` generalization
ceiling on fresh phrasing because natural English vocabulary is
open-ended. Clearing `≥ 173/176` (`≥ 98%`) on unseen histories without
sacrificing `0/44` unsupported returns requires moving in M19 from
enumerated word tables to structural clause parsing paired with bounded
local semantic/NLI verification over the candidate shortlist.

## Controls, matrices, and wording checks

* **`evidence_matrix`:** `1,887 / 1,920` on both `memory` and `sqlite`
  (`effective_state 480/480`, `interval 384/384`, `knowledge_revision
  192/192`, `order 288/288`, `window 192/192`, `attribute 351/384` —
  zero regressions).
* **`m13-wording.rs`:** `108 / 108` (`36/36` positive answerable shown,
  `36/36` overlap abstained hidden, `36/36` unrelated abstained hidden).
* **Ordinary controls (`M18`):** `memory-fit 176/176`, `memory-off 44/44`,
  `memory-now 43/44`, `memory-direct 42/42` executed (`2` unsupported
  without server), `sqlite-fit 176/176`, `sqlite-off 44/44`,
  `sqlite-now 43/44`, `persist 44/44`, `reopened4 176/176`, duplicate
  `--sizes` exit `2`.
* **Ordinary audit reproducibility:** Repeating `audit` after independent
  scoring matched `173/176` with byte-identical non-timing outputs
  (`audit == audit-repeat: True`).
* **Public LongMemEval-S sample:** `LME_DATA` is not present on this
  host and remains an open check.
