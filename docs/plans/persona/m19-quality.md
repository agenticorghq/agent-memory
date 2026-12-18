# M19 · What changed in Recall

[Results](m19-results.md) · [Architecture](m19-architecture.md) ·
[Evaluation plan](m19-plan.md) · [Paired results](m19-quality.json) ·
[Reproduction](m19-verification.md)

**M19 broke the five-milestone `~89%` closed-vocabulary ceiling on unseen
histories, lifting the four sealed M19 independent histories from `157/176`
(`89.2%`) to `165/176` (`93.75%`, `+8` gains, `0` losses) with `0/44`
unsupported returns, while reaching `2,280/2,288` (`99.65%`, `+138 / −0`)
across all 52 disclosed histories (10 of 13 cohorts at `176/176`).**
Because `165/176` falls `8` checks short of the `173/176` (`98%`) release
gate, release remains on hold. We retained the first sealed scoring run
unconditionally with zero post-hoc changes to the reader or expectations.

## Four sealed M19 independent histories

[Fixture and scoring inputs](m19-independent.sha256) were pinned at
`c54a1a0` before semantic verification implementation began (`0` query
overlaps across all prior cohorts; `8/8 OK` verified before and after
scoring). Three setup checks in
[audit-identity-preflight.rs](audit-identity-preflight.rs) passed in a
disposable M18 export. Both frozen readers (`a416015` and `a97b16e`)
completed the single independent scoring run with strict exit `1`.

| Measure (4 sealed M19 histories) | M18 | M19 |
| --- | ---: | ---: |
| Total passed out of 176 | 157 (89.2%) | **165 (93.75%, +8)** |
| Supported Recall on 72 answerable requests | 57 | **63 (+6)** |
| Unsupported returns on 44 absent requests | 0 | **0** |
| Missed answerable requests | 15 | 9 |
| Correctly identified disagreements | 2/4 | **4/4 (+2)** |
| Correctly identified ambiguous requests | 2/4 | 2/4 |
| Connected multi-hop records | 4/4 | **4/4** |
| Preferences | 12/12 | **12/12** |
| Temporal / chronology checks | 20/32 | **25/32 (+5)** |
| All checks with a missing rule | 0 | **0** |
| All checks with forbidden evidence | 0 | **0** |
| Abstention precision | 69.8% (44/63) | **80.0% (44/55)** |
| Mean tokens per independent Recall | 90.56 | 94.56 |
| Tokens on 57 shared correct answers | 7,098 | **7,028 (−70)** |

## Same 52 previously disclosed histories (13 groups)

All 13 groups were paired between frozen M18 (`a416015`) and frozen M19
(`a97b16e`) via `persona_pair` and `tools/m16/compare.py`, keeping the
registered M15 identity correction (SHA-256 `79caede4...`).

| Group | M18 | M19 | Delta |
| --- | ---: | ---: | ---: |
| Fit | 176 | **176** | 0 |
| Confirm | 172 | **176** | +4 |
| Held out in the original suite | 164 | **176** | +12 |
| Original audit | 173 | **176** | +3 |
| M8/M9 | 163 | **174** | +11 |
| M10 | 174 | **176** | +2 |
| M12 | 164 | **171** | +7 |
| M13 | 163 | **176** | +13 |
| M14 | 159 | **176** | +17 |
| M15 repaired | 139 | **175** | **+36** |
| M16 | 162 | **176** | +14 |
| M17 | 176 | **176** | 0 |
| M18 (now disclosed) | 157 | **176** | **+19** |
| **Passed out of 2,288** | **2,142** | **2,280** | **+138 / −0** |
| Supported Recall out of 936 | 812 | **929** | **+117** |
| Unsupported returns out of 572 | 0 | **0** | 0 |
| Missing rules / forbidden hits | 0 / 0 | **0 / 0** | 0 / 0 |
| Abstention precision | 80.1% | **98.6%** | +18.5 pp |
| Tokens on 812 shared correct answers | 107,811 | **106,082** | **−1,729** |

Across all 52 disclosed histories, **14 of 16 categories reached `100%`**
(`fact 52/52`, `conflict 52/52`, `multi_hop 52/52`, `preference 156/156`,
`future_evidence 104/104`, `source_eligibility 312/312`,
`privacy_erasure 208/208`, `temporal_revision 52/52`, `absence 156/156`,
`capacity 312/312`, `prospective_memory 208/208`,
`context_hydration 52/52`, `hook_relevance 52/52`,
`hook_sanitization 52/52`), with only `ambiguity 51/52` (`98.1%`) and
`temporal 409/416` (`98.3%`) below `100%`.

## What M19 built in Recall verification

1. **Compiled Princeton WordNet 3.0 lexicon (`decision/lexicon/semantic.rs`
   + `semantic.bin`, `1,461,785` B static rodata):** Zero-allocation,
   zero-startup-cost sorted binary index compiled directly into
   `agent-memory-core` providing O(log n) synset equivalence, hypernym
   matching, antonym opposition, and sibling-conflict detection across open
   English vocabulary without touching the light CLI closure.
2. **Bounded Granite `SpanAligner` (`decision/semantic.rs`):** Reuses the
   already-loaded Granite 384 encoder inside `decision::decide` with a
   strict per-call cap (`<= 6` span embeddings, `>= 0.72` calibrated
   cosine floor, hard entity/polarity/sibling-conflict vetoes) so
   open-vocabulary paraphrases can align without breaking `0` unsupported
   returns or the `< 75 ms` Recall p99 latency budget.
3. **Generalized clause and route verification:**
   - **Conflict & ambiguity (`decision/reports/`):** Open-vocabulary
     antonym detection via WordNet (`repaired`/`unrepairable`,
     `passed`/`failed`, `replaced`/`not replaced`, `working`/`broken`),
     temperature/currency/ratio scalar readings, generalized document
     headers, and order-conflict alignment (`"anyone"` indefinite subjects,
     frame-noise stripping).
   - **Chronology (`chronology/`, split cleanly into `requested.rs` to stay
     `<= 800` lines):** Compound coordinated dates (`"On {date}, A and B"`),
     coordinated VP objects (`"V1 and V2 <NP>"`), inanimate possessives,
     partitive phrases (`"the rest/last/first of ..."`), irregular past
     verbs, forward `"it"` propagation, and `pred_aligned` guard against
     scanning object nouns as verbs.
   - **Ground, preference, linked, and atomic offer corroboration
     (`decision/ground/`, `decision/preference/`, `decision/attestation.rs`,
     `decision/linked.rs`):** WordNet-backed storage/location/container
     predicates, morphological derivation in conditional preferences
     (`diagnos` ↔ `diagnostics`) while preserving frame-mismatch
     abstentions, and atomic `Decision::Corroborated(fact, quote)` packing
     for agent-trusted `Remember` offer facts paired with authored
     first-person episode quotes.

## Post-freeze root-cause diagnosis of all 11 sealed M19 misses

After freezing `a97b16e` and retaining the `165/176` run unconditionally,
we inspected all 11 misses across the four unseen M19 personas (`Bram
Vermeer`, `Ciara Gallagher`, `Sanni Korhonen`, `Zoltán Halász`). Every miss
was a conservative abstention (`9` answerable, `2` ambiguity; **`0` lexical
synonym misses** — open-vocabulary verbs/units/antonyms such as `"stows"`,
`"tucks"`, `"parks"`, `"hangs"`, `"euros"`, `"passed/failed"`, and
`"replaced/not replaced"` all generalized cleanly):

* **Chronology structural & anaphora gaps (`7/11` misses):**
  1. *Compound intro and imperative order forms (`2` misses):*
     `"Which came first on Bram Vermeer's meadow range setup, staking out
     ... or bolting up ...?"` (prepositional scope between `"Which came
     first"` and the comma) and `"Place Zoltán Halász's maple bridge
     fitting and tonal balance sign-off ... in date order."` (imperative
     `"Place ... in date order"` plus hyphenated `"sign-off"` vs `"signed
     off"`).
  2. *Cross-conjunct `"its"` anaphora inside compound VPs (`3` misses):*
     In `"brought the stray lurcher puppy into temporary foster care and
     completed its intake exam"` and `"cut and hem the autumn tablecloth
     ... threading the heddles for its draft"`, `"its"` refers to the
     object introduced in the first conjunct or preceding clause (`Ciara
     Gallagher` `milestone-order` & `milestone-interval`, `Sanni Korhonen`
     `milestone-order`).
  3. *Compound head-noun and scope-noun compression (`2` misses):*
     `"finished cloth"` vs `"finished autumn tablecloth"` (`Sanni Korhonen`
     `milestone-interval`) and `"meadow range"` vs `"meadow lanes"` (`Bram
     Vermeer` `milestone-yesterday`).
* **Fronted-preposition ambiguity queries (`2/11` misses):**
  Both missed `unresolved-context` cases (`Bram Vermeer`: `"At what
  distance did ..."`; `Ciara Gallagher`: `"At what time did ..."`) begin
  with a fronted preposition before `"what"` (`"At what ..."`), whereas
  the two `"Which ..."` ambiguity cases (`Sanni Korhonen`, `Zoltán Halász`)
  both passed `2/2`.
* **Multi-clause lead-in and container-subject direct recall (`2/11`
  misses):**
  `Bram Vermeer` (`"I need a backup Dacron bowstring; where did Bram
  Vermeer stow the spares?"`) uses a semicolon-prefixed contextual lead-in
  whose noun antecedent (`Dacron bowstring`) resolves the elliptical object
  `"the spares"`. `Zoltán Halász` (`"Which container beside the bench holds
  the brass soundpost setters Zoltán Halász uses?"`) asks for the storage
  container in subject position (`"Which container ... holds <Obj>"`) with
  a broader landmark (`"beside the bench"` vs `"beside the hide-glue
  warmer"`).

**Key empirical conclusion for M20:** M19's compiled WordNet 3.0 lexicon +
bounded Granite `SpanAligner` eliminated closed-vocabulary synonym failures
on unseen data (`conflict 4/4`, `preference 12/12`, `multi_hop 4/4`,
`+8/0` overall on sealed M19, `+138/0` on disclosed). The remaining `8`-check
gap to `≥ 173/176` is no longer vocabulary — it is **three small, general
syntactic structures**: (1) cross-conjunct `"its"` anaphora & scoped
order prompts in `chronology/`, (2) fronted-preposition `"At/In/On what
..."` handling in `reports/ambiguity.rs`, and (3) semicolon lead-in
ellipsis + container-subject clauses in `ground/`.

## Controls, matrices, and wording checks

* **`evidence_matrix`:** `1,887 / 1,920` on both `memory` and `sqlite`
  (`effective_state 480/480`, `interval 384/384`, `knowledge_revision
  192/192`, `order 288/288`, `window 192/192`, `attribute 351/384` — zero
  regressions).
* **`m13-wording.rs`:** `108 / 108` (`36/36` positive answerable shown,
  `36/36` overlap abstained hidden, `36/36` unrelated abstained hidden).
* **Ordinary controls (`M19`):** `memory-fit 176/176`, `memory-off 44/44`,
  `memory-now 43/44`, `memory-direct 42/42` executed (`2` unsupported
  without server), `sqlite-fit 176/176`, `sqlite-off 44/44`,
  `sqlite-now 43/44`, `persist 44/44`, `reopened4 176/176`, duplicate
  `--sizes` exit `2`.
* **Ordinary audit reproducibility:** Repeating `audit` both before and
  after sealed independent scoring matched `176/176` with byte-identical
  non-timing outputs (`audit == audit-repeat == audit-post-repeat: True`).
* **Public LongMemEval-S sample:** `LME_DATA` is not present on this host
  and remains an open check.
