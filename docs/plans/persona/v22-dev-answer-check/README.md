# Development Set for Answer-Check Evaluation (`T-C2532` / `T-A1410`)

This is a **development set** (not a blind set) built for measuring the answer-check improvements in `T-A1410`. It follows the exact JSON schema of `docs/plans/persona/v22-blind-7/groups.json` (`group: "preferences"`, `messages: []`). Calling `tools/blind-set/groups.py`'s `lay_out(bank)` function from Python lays out all 12 banks cleanly (note that the `groups.py` CLI enforces blind-set-7's hardcoded 18-memory / 18-search `preferences` quota, whereas this dev set intentionally uses 20 memories / 20 searches per group).

## Contents

- **12 brand-new domains** (48 newly invented people, zero domain or full-name reuse from blind sets 1–7, Memora, or BEAM, and authored without inspecting `T-A1410`'s own groups):
  1. Split-cane bamboo fly-rod workshop
  2. Letterpress wood-type & cylinder-press printshop
  3. Traditional hand-marbled paper bindery
  4. Heritage dry-stone walling & lime-mortar masonry crew
  5. Glacier ice-core drilling camp
  6. Artisan stained-glass leadlight studio
  7. Bespoke hand-welted shoemaking workshop
  8. Stop-motion puppet & miniature studio
  9. High-altitude orthodox tea estate
  10. Cinema foley sound-effects stage
  11. Deep-cave karst speleology survey team
  12. Custom concert-harp luthier workshop
- **240 memories** (20 per group): mostly wishes, likes, dislikes, and shop habits of several people (`preference`: 144), plus plain facts, observations, and events (`fact`: 48, `observation`: 30, `event`: 18).
- **240 searches** (20 per group):
  - **120 answerable** (10 per group): 8 `known` (6 `question`, 2 `keywords`) + 2 `changed` (`question`, with `outdated` pointing to the superseded earlier preference). Every answerable search is settled by a unique memory index.
  - **120 unanswerable** (10 per group):
    - **48 `near` (same person, unrelated wish):** asks about a person's preference/choice on an unmentioned topic while `near` points to an unrelated preference of that same person.
    - **60 `near` (same subject, question left open):** 48 `question` + 12 `keywords` searches where `near` points to a note on the same subject that leaves the question open (undecided choice, pending measurement/check, unanswered question, or adjacent detail).
    - **12 `nothing` (`question`, `near: null`):** realistic domain questions with nothing in the bank on that subject.
