# M19 · Open-Vocabulary Structural & Semantic Recall Verification

[M18 release assessment](m18-results.md) · [M18 quality analysis](m18-quality.md) · [M19 plan](m19-plan.md)

## Problem statement

Across M14–M18, Recall verification achieved `0/44` unsupported returns, `0`
missing rules, and `0` forbidden hits on every unseen independent evaluation,
while Track 1 (secure-deletion peak RSS `297.5 MiB ≤ 512 MiB`) and Track 2
(`0/3,600` late vectors, Recall p99 `41.06 / 59.10 ms < 75 ms`, Capture p99
`11.13 / 10.45 ms < 15 ms`, `10,574 acks/s` on `/dev/shm`) cleared their core
engineering blockers.

Yet Recall quality plateaued at `~89%` on five successive independent cohorts
(`M14: 156`, `M15: 139`, `M16: 156`, `M17: 158`, `M18: 157` out of `176`),
falling `16` checks short of the `≥ 173/176` (`≥ 98%`) release gate.
Diagnostic analysis of all **146 misses across the 52 disclosed histories**
(`2,142 / 2,288`) isolates two root causes:

1. **Structural syntax bottlenecks (~60% of misses):**
   * `chronology/` (`61/146` misses): rejects coordinated VPs and gerunds with
     shared dates (`"On {date}, X V1 and V2"`, `"finished V1-ing and V2-ing on
     {date}"`), treats `"As of {date},"` as an attribution frame, blocks
     two-sentence event dates via `detached_date`, hardcodes a 35-stem
     milestone whitelist, and restricts order/interval parsing to narrow prefix
     patterns.
   * `decision/reports/` (`18/146` misses, `0/4` on M18): hardcodes a 21-word
     document noun list, rejects multi-quantity ratios (`1:2` vs `1:4`) via
     `[x], [y]`, misses negation/failure contrasts (`failed to deploy`,
     `without an extra end`, `no captions`, `and no lapel mic`), and lets
     `ambiguous` shadow genuine conflicts.
   * `decision/place.rs` + `decision/ground/` (`20/146` misses + continuity):
     `place::select` short-circuits storage queries with `Decision::Abstain`
     before `ground::select` runs; `ground.rs` rejects extra modifiers in
     prepositional phrases, verb particles (`write down`, `puts out`),
     matched-modality future questions (`will ...` ↔ `will be held`), and
     passive/imperative continuity answers.
   * `decision/linked/` (`18/146` misses): only parses two-part coordinated
     questions (`Who ... and where ...?`), leaving single-clause embedded
     multi-hop queries (`"Where does the person X put in charge of Y store
     it?"`, `"Where will X mix slip?"`) unsupported.
   * `decision/preference.rs` + `decision/support.rs` (`15/146` misses):
     `preference.rs` requires literal `"prefer*"` stems (rejecting `would
     rather`, `likes`, `insists`, `wants`, `replaced X with Y`); `support.rs`
     misses differentiating-qualifier ambiguity when synonymous verbs or
     upstream routes intervene.
2. **Closed-world lexical tables (~40% of misses):**
   * Seven separate modules duplicate tiny 10–35 word lists for storage verbs,
     irregular past forms, document nouns, measurement units, antonyms, and
     action synonyms. Open-vocabulary English prose inevitably steps outside
     those lists (`stows`, `stash`, `extra`, `extendable`, `mending`,
     `headset`, `docket`, `printout`, `chalked`, `hand-stitching`, `hung`,
     `photographs`/`prints`, `working`/`broken`, `removed`/`left`, `gauge`/
     `template`).

## Architecture and module boundaries

M19 replaces ad-hoc per-route word tables with three composable, strictly
bounded layers inside `agent-memory-core` (zero new crate dependencies,
`#![forbid(unsafe_code)]`, zero regex, zero network, CLI untouched at `≤ 25`
crates, every `.rs` file `<= 800` lines):

```mermaid
flowchart TD
    Q[Query + Authorized Snapshot + Eligible Top-24] --> R[6 Structural Verification Routes]
    R -->|Exact syntax + stems| D[Decision: Supported / Conflict / Ambiguous / Abstain]
    R --> L[lexicon: Unified Princeton WordNet 3.0 Graph]
    R -->|Only after structural guards pass & lexical bridge needed| S[semantic: Bounded Granite-R2 Span Aligner]
    L -->|lemma, is_document, related, opposite, siblings_conflict| R
    S -->|cosine on <=4 short spans, deadline-gated, optional| R
    D --> P[Existing Projection, Citation, Budget & Exposure Checks]
```

### Pillar 1: Unified Princeton WordNet 3.0 Semantic Graph (`decision/lexicon/`)
* Keep existing `wordnet.bin` (`instance_of`, `≤ 250 KiB`) untouched for full
  backwards compatibility.
* Add `decision/lexicon/semantic.rs` + `decision/lexicon/semantic.bin`
  compiled deterministically by `tools/m19/wordnet/generate_semantic.rs` from
  the pinned `WordNet-3.0.tar.gz` (SHA-256
  `640db279c949a88f61f851dd54ebbb22d003f8b90b85267042ef85a3781d3a52`), shipping
  Princeton's original `LICENSE.txt` verbatim at EOF (`≤ 1.2 MiB` static
  `.rodata`, NOT linked into light CLI `agent-memory`).
* Exposes five pure, zero-allocation, `O(log N)` (`< 1 µs`) domain primitives
  that work identically under `--vectors on` and `--vectors off`:
  1. `lemma(word) -> &str`: complete WordNet irregular morphology (`verb.exc`,
     `noun.exc`, `adj.exc`) + regular English inflection normalization
     (`hung → hang`, `slid → slide`, `geese → goose`, etc.).
  2. `is_document(word) -> bool`: WordNet noun hypernym check for document /
     record / writing / list / message / account / output communication nouns.
  3. `related(a, b) -> bool`: WordNet synsets, `+` derivational morphology
     links (`install ↔ installation`, `distribute ↔ distribution`,
     `diagnose ↔ diagnosis`), 1-hop verb troponyms/hypernyms, and noun/adj
     close-synonym groups.
  4. `opposite(a, b) -> bool`: WordNet direct `!` and indirect `& → ! → &`
     antonyms (`intact ⊥ broken`, `open ⊥ closed`, `on ⊥ off`, `pass ⊥ fail`,
     `visible ⊥ invisible`, `present ⊥ absent`), morphological negation
     (`un-`, `in-`, `im-`, `non-`, `dis-`, `-less`), and spatial particle
     opposites (`removed from` ⊥ `left on`).
  5. `siblings_conflict(a, b) -> bool`: negative safety guard flagging
     distinct concrete co-hyponyms / mutually exclusive categories (e.g.,
     weekdays, colors, cardinal directions, distinct appliance/container nouns
     such as `proofer` vs `oven` when not synonymous).

### Pillar 2: Optional Bounded Semantic Span Alignment (`decision/semantic.rs`)
* Consumer-owned helper wrapping `Option<&dyn crate::ports::Embedder>` +
  request `deadline: Option<Instant>` + hard cap of `4` embedded span pairs
  (`<= 16` words per span), returning `None` immediately when `--vectors off`,
  embedder is not `Ready`, or remaining time `< 15 ms`.
* **Authority invariant:** `SpanAligner` can **never** establish an actor,
  invent an absent answer slot (serial number, price, percentage, date,
  person), override negation/modality/tense, or bridge conflicting siblings.
  It is invoked **only** after every structural premise check passes to align
  an unmatched multi-word paraphrase (e.g., `"template for checking the curve
  of a mortar joint"` ↔ `"curved joint profile gauge"`, `"numbered samples of
  paint colors"` ↔ `"numbered paint swatches"`).
* **Latency invariant:** `0` calls on ordinary queries and hard abstentions
  (`0.00 ms` impact on p50/p95).

### Pillar 3: Structural Clause & Premise Refactoring (6 Routes)
1. **`chronology/`:**
   * Fix `source.rs`: allow sentence-initial/shared-VP coordinated dates
     (`"On {date}, X V1 and V2"`, `"X V1 and V2 on {date}"`, `"finished V1-ing
     and V2-ing on {date}"`) while preserving `Unverified` on subordinate
     temporal clauses (`after`/`before`/`since`) and multi-date shifts; fix
     `"As of {date},"` so it is a date frame (not a report frame); support
     `"{date} was the day ..."`, passive `"when <actor> <V> on {date}"`, and
     two-sentence event dates where one sentence anchors the explicit date and
     the sibling sentence shares the same subject/entity.
   * Fix `chronology.rs`: replace the 35-stem `milestone` whitelist with
     general completed-event proof (excluding planning/stative/discussion
     verbs) + `lexicon` synonym/derivation matching + same-actor topic context
     inheritance across `Kind::Event` records.
   * Fix `request.rs` + `pair.rs`: structurally parse general order/interval
     phrasings (`Give/Put/Place ... in order`, `What [were the two] dates
     ...`, `Which happened first ...`, `How many days went by / passed /
     elapsed / offline ...`) and match endpoints bijectively (`E0 ≠ E1`, both
     verified dates, same actor/topic) via `lexicon` + optional `SpanAligner`.
2. **`decision/reports/`:**
   * Replace hardcoded `document()` with `lexicon::is_document` + general
     attribution syntax (`<NP> <report_verb> [that]`, `According to`, `In
     <NP>'s <doc>`).
   * Generalize `quantity.rs` to detect ANY differing `(number, unit/noun)` or
     multi-part ratio (`one part ... two parts` vs `one part ... four parts`,
     `26.5 degrees Celsius` vs `28.0 degrees Celsius`, `oven two` vs `oven
     three`, `£86` vs `£104`, `14 sealed parcels` vs `16 sealed parcels`)
     within identical event/time scope.
   * Generalize negation/failure/antonym disagreements (`no <NP>`, `without
     <NP>`, `did not <V>`, `failed to <V>`, `and no <NP>`, `lexicon::opposite`,
     exclusive choice values) and ensure true same-event conflicts take
     precedence over `Decision::Ambiguous`.
3. **`decision/place.rs` & `decision/ground/`:**
   * Keep `place::select` authoritative for `Residence` and provenance-vs-storage
     guards, while unifying `Storage` / spatial placement verification using
     structural `<Verb> <Object NP> <Spatial Prep> <Location NP>` and
     `<Location NP> is where ...` syntax (strictly separating provenance
     queries like `buy`/`order`/`born`/`study` from storage/retrieval queries
     like `where is/keep/store/stow/stash/put/leave/hang/find/look for/grab/
     collect/pick up/go/which shelf holds`).
   * In `ground.rs`: allow modifier-safe phrase matching in `Arguments::has`,
     strip verb particles (`write down`, `put out`, `put away`, `set aside`,
     `sort out`), match query modality (`will` ↔ `will`) in `ground.rs` and
     `learned.rs`, handle passive/imperative continuity answers, and allow
     `lexicon::related` + guarded `SpanAligner` for open-vocabulary object
     paraphrases when actor, polarity, slot, and sibling guards hold.
4. **`decision/linked/`:**
   * Add single-clause embedded multi-hop bridge resolution (`P → B` in `M0` +
     `B → answer` in `M1`, where `B` is an explicit shared graph entity in
     `mentions` and combined `M0 + M1` satisfy the query's slot and semantic
     anchors without leaking across unrelated entities).
   * Generalize two-clause coordinated multi-hop (`Who's`, `that person's`,
     `that <noun>'s`, `its`, `their`, general delegation/membership verbs via
     `lexicon`).
5. **`decision/preference.rs` & `decision/support.rs`:**
   * Generalize preference predicate recognition (`prefer`, `would rather`,
     `like`, `favor`, `insist`, `want`, `ask for`, `replace X with Y`) while
     preserving all `as_of`, `replaces`, negation, and `unless`/`except`
     exception invariants.
   * Ensure two independent active same-subject facts that both answer a
     question under distinct omitted qualifiers (`Saturday` vs `Sunday`,
     `Monday` vs `Thursday`, `dwarf` vs `climbing`, `table read` vs `live
     broadcast`) reliably yield `Decision::Ambiguous`.
6. **Testkit hygiene:**
   * Fix pre-existing `latency_store::vocabulary()` zero-divisor panic when
     invoked outside the source tree (`crates/agent-memory-testkit/src/latency_store.rs`).

## Coupling & dependency check (`architecture-rules`)

| Module (inside `agent-memory-core::read::recall`) | Direct deps (`Ce`) | Consumers (`Ca`) | Instability `I` | Notes |
| --- | ---: | ---: | ---: | --- |
| `decision::lexicon` | 0 (`std` only) | 6+ routes | `0.00` | Stable domain primitive; zero cycles |
| `decision::semantic` | 1 (`crate::ports::Embedder`) | 4 routes | `0.20` | Dependency-inverted port wrapper; optional |
| `chronology`, `reports`, `ground`, `place`, `linked`, `preference`, `support` | 2–5 | 1 (`decision`) | `0.67–0.83` | Depend strictly inward on `lexicon` + `semantic` |

No circular dependencies, no stability inversions, no new external crates, and
no leakage of `agent-memory-embed` or persistence internals into `decision`.

## Failure behavior, negative tests, and rollback

* **Fail closed:** Missing `Embedder`, expired deadline, conflicting siblings,
  negation/tentative mismatch, missing answer slot, or ambiguous entity scope
  always abstain (or return `Conflict`/`Ambiguous` only when positively
  proved by two independent witnesses).
* **Negative tests required for every route:**
  * Adversarial near-misses: absent attribute (`serial number`, `charge
    percentage`, `cost`, `approval`, `collection date`), incompatible sibling
    nouns (`proofer` vs `oven`, `red` vs `blue`), provenance vs storage
    (`Where did X buy Y?` vs `X keeps Y on the shelf`), wrong actor, negated/
    tentative/superseded/prospective claims, different-day facts (must NOT be
    `Conflict`, may be `Ambiguous` only when qualifier omitted), subordinate
    unanchored dates (`After A, B on May 5`).
* **Disproof criteria:** Any single unsupported return on the 52 disclosed
  histories (`> 0/572`) or sealed M19 (`> 0/44`), any regression on
  `evidence_matrix` (`< 1,887/1,920`), `m13-wording` (`< 108/108`), or
  `--vectors off` controls (`< 44/44`), or Recall p99 `> 75 ms` / archive
  RSS `> 512 MiB` rejects the change.
* **Rollback:** Each milestone phase is committed cleanly on
  `m19/semantic-recall-verification`; any individual route or `SpanAligner`
  can be reverted cleanly without affecting `lexicon` or M18 Track 1/2.
