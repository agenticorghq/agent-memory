# Agent Memory `v2.2.0-alpha.6` — Release Notes

`v2.2.0-alpha.6` is the next pre-release of `agent-memory`, covering everything landed since `v2.2.0-alpha.5` (everything on `main` plus partial updates to multi-part memories). Everything runs locally on CPU with Apache-2.0-compatible code, models, and built-in data.

---

## Updating from `v2.2.0-alpha.5`

No data migration, no re-embedding, and no new model archives are required — the SQLite schema and `models-v2.2-alpha` model files are unchanged.

1. **Back up first:** Run `agent-memoryd maintain backup --all` (or take a cold archive after stopping the daemon).
2. **Download and verify** the `v2.2.0-alpha.6` `agent-memory` and `agent-memoryd` tarballs against `SHA256SUMS` into a versioned directory beside your current binaries.
3. **Stop `agent-memoryd`**, switch the binary path, and start the new daemon on the same `<data_root>`.
4. **Check your config if you rely on strict CLI recall latency:** `recall.deadline_ms` now defaults to `250` (was `80`). Set `deadline_ms = 80` under `[recall]` if you prefer the earlier latency cap.
5. **Verify:** Check the startup log, run `agent-memoryd model list`, and test `agent-memory recall`.

**Going back (rollback):** Stop `agent-memoryd`, switch back to `v2.2.0-alpha.5`, and start. Existing banks upgraded from `v2.2.0-alpha.5` keep their stored embedding code centre and roll back with full vector search and zero re-encoding. A *brand-new* bank created on `v2.2.0-alpha.6` uses the new Wikinews embedding centre, which `v2.2.0-alpha.5` and earlier do not match (they fall back to lexical-only search with `vector_unavailable` for those memories rather than re-encoding them); to move a newly created bank back to `v2.2.0-alpha.5` with vector search, restore a pre-upgrade backup or export and re-import without `--vectors`.

*Upgrading from `v2.2.0-alpha.3` or earlier, or `v2.1.0-alpha.8`?* Follow [Section 5 of the deployment guide](deployment-guide.md#5-updating-and-going-back-rollback) (install `verifier-v5-multilingual` and optionally `verifier-deep-v1` from `models-v2.2-alpha`, remove legacy `recall.verifier_model_dir` / `recall.rerank*` settings, and on `v2.1.0-alpha.8` or earlier run `agent-memoryd maintain requeue --all` and `agent-memoryd maintain relearn --dry-run`).

---

## What is new since `v2.2.0-alpha.5`

### Recall text now states whether memory answers

Previously, callers reading plain text over the CLI or MCP received a list of memories without knowing whether Recall had verified an answer, found a conflict, or skipped verification.

- **Verdict line under the memory fence:** Text replies now end with a single line naming what Recall found: `ANSWERED BY m-...`, `THESE DISAGREE: ...`, `MORE THAN ONE ANSWER: ...`, `RELATED ONLY, none says the answer: ...`, `UNCLEAR: ...`, `MATCHED BY WORDS, not judged...`, `NOT CHECKED: ...`, `NO MEMORY MATCHES THESE WORDS`, `NO MEMORY ANSWERS THIS`, or `NO ROOM for ...`. Warnings (`stale`, `suspect`, `untrusted`) are repeated on the cited refs. Typed/JSON replies keep their existing `answer_status` fields. Because the verdict line counts toward `max_tokens`, very tight token budgets may show slightly fewer related memories.
- **No more length-based guesses when the verifier is unavailable:** A query without a question mark is no longer treated as a keyword query when the verifier is busy, unloaded, or out of time. It now returns the closest memories marked `NOT CHECKED` (`answer_unchecked`) and wakes an idle verifier. In a test with 8 concurrent clients and 1,584 unmarked questions, unchecked `answerable` replies dropped from `211` to `0`, and false `no memory matches` on present memories dropped from `26` to `0`.
- **Keyword queries no longer hide better matches behind a conflict:** When a keyword query touches a known conflict, Recall now reports `conflict` only if no other matching memory shares more query words than the conflicting pair, and still includes the other matching memories as related.
- **Line-separator hygiene:** Unicode line separators (`U+2028`, `U+2029`) can no longer start a new line in rendered memory text.

### Default recall keeps conversation excerpts next to the answer, and marks sentences that are over

Previously, when the answer check found the memories that answered, related memories stayed next to them, but every excerpt of a conversation that did not answer alone was thrown away, and Recall returned at most `3` excerpts in `20%` of the token budget.

- **Related excerpts follow verified answers:** Conversation excerpts now follow verified answers under `EVIDENCE` (never when nothing answers, so nothing that was declined before is answered now). Up to the `10` best excerpts fit into `30%` of the tokens left by the answer (up from `3` and `20%`), also in unchecked recalls. Excerpts are packed ahead of related memories. The last line names only what answers — an excerpt with its message number, and for a repeated question, the reply (or what the user said next). Because the answer check reads no additional pairs, Recall takes the same time.
- **Excerpts mark sentences that are over:** When a sentence in a conversation excerpt is quoted by a memory that has already ended (by the time the question is about, and not still stated by another current memory), Recall now marks it in place and names what replaced it: `"Hi! [over since 2026-03-02, see m-...: I live in Graz.] I like tea."` The mark is applied after the answer check, so answers and recall latency are unchanged.
- **Measured gains:**
  - **BEAM** (12 chats, 215 answerable questions, answer check on): share of what the answer needs rose from `45%` to **`51%`** on default recall (`20` memories, `1,000` tokens; all needed exchanges `35%` → **`40%`**, only-old-value on `22` update questions `27%` → `23%`, `903` → `951` tokens, `107` → `94 ms`), `47%` → **`58%`** at `2,000` tokens (`36%` → `47%`), `51%` → **`64%`** at `50` memories / `4,000` tokens (`39%` → `53%`), `75%` → **`79%`** at `100` memories / `4,000` tokens (unchecked), and `84%` → **`89%`** at `200` memories / `32,000` tokens (unchecked). Without the answer check, default recall rose `48%` → **`51%`** (`55%` → `60%` at `2,000` tokens, `59%` → `68%` at `50` memories / `4,000` tokens).
  - **Memora (weekly):** On all `10` people (learned on 29 December), default recall rose from `46%` to **`51%`** (FAMA `44` → **`48`**), `47%` → **`58%`** at `2,000` tokens (FAMA `45` → `55`), and `49%` → **`60%`** at `50` memories / `4,000` tokens (FAMA `47` → `56`). With `[over since ...]` marking, **`61%`** of outdated facts stay away or are marked on default recall (`58%` before marking, matching the `61%` baseline before keeping excerpts next to the answer); at `2,000` and `4,000` tokens, `55%` and `51%` stay away or are marked (`49%` and `46%` before marking; `59%` and `56%` before keeping excerpts), with FAMA `0` to `1` lower because a marked sentence counts as absent. On `2` people learned with the newer `"keep"` read-out (which already learns to-dos and likes), default recall rose from `66%` to **`68%`** (FAMA `61` → **`62`**; `50` memories / `4,000` tokens `75%` → `78%`, FAMA `67` → `70`).
  - **Unchanged blind and persona checks:** Declined rates on BEAM (`15%` known, `38%` unknown), blind sets 4–5, the 1-year test, and all `14` older persona sets are unchanged.
- **Prices and trade-offs:**
  - **Unclosed outdated facts can still appear unmarked:** Most outdated sentences that still appear unmarked in excerpts come from memories that background learning did not close.
  - **Less room for related memories and self-chatter in excerpts:** Because excerpts pack ahead of related memories, they take some of the room from related memories, and what the agent just said or asked itself can fill excerpts.
  - **Declined multi-session and summary questions stay declined:** `32 of 215` known BEAM questions are still declined (half of multi-session questions, nearly half of summaries). Reading the best two memories as one text was tested and **not taken** because it increased wrong answers on blind sets 4–5 from `45` to `71 of 256` (a stricter three-memory form also failed blind set 4: `43` vs `33 of 128`). For summaries and broad lists, callers should still pass `k > 50`.

### Partial updates to multi-part memories

Previously, when one memory recorded several facts (for example, versions of several services or entries in a multi-sentence note) and a later memory updated only one of them, background comparison could only close the entire older memory or flag a conflict, dropping the still-true parts or putting the outdated memory first.

- **End only the part that changed:** When a later memory changes one part of a multi-part memory, the older memory now stays open and Recall puts the newer value first, while the other parts remain available.
- **Deterministic single-part rule (no extra model calls):** News ends a part only when the words unique to one part point to that part alone. If news points to no part or to several parts, the memory is judged as a whole, as before. Numbers and the nouns they count are treated as values rather than names; follow-up sentences starting with pronouns (`she`, `her`, `it`, `this`, and similar) stay attached to their part; statements from different speakers are judged whole; purely additive news ends nothing.
- **Known limits:** A subject named in two sentences with a value neither has singles out no part; comma-joined lists inside a single sentence (`"A runs v1, B runs v2, and C runs v3"`) stay whole.

### Questions about the past (`as_of`) and finding an agent's own fixes again

Previously, asking what held at an earlier date (`"Where was the office in March?"` with `as_of`) failed often because vector search was off, recent use ranked current facts first, and the answer check saw no month on the memory. Asking what an agent did last time to fix an error (`"the checkout page returns a 502 again, what did I do last time?"`) failed because repairs were often dropped as small talk or quotes and the stored reply did not mention the problem it solved.

- **Historical `as_of` recall:** Vector search now runs for `as_of` queries (including cold memories, since closed memories grow cold; only `known_at_revision` snapshots remain word-search only), recent-use ranking is disabled for `as_of`, and the answer check reads both the question and each memory with the month in front (for example, `"In March 2031: ..."`).
- **Finding an agent's own fixes again:** Memories spoken by the assistant now get a second vector built with the request they answered and the sentence before it (up to `200` characters each, read from the stored conversation with the caller's rights). The answer check reads that context with the memory, and text output shows `(asked: "...")` behind the answer (omitted in `oneline` or tight budgets; no new typed field since AMP v1 is frozen). Erasing a sentence or forgetting a person deletes and rebuilds those reply vectors in the same step.
- **Refitted curator read-outs (`"keep"`, `"may be quoted"`, `"quoted"`):** Fitted with `155` new sentences (about half small talk that looks like repairs) and `30` stretches so agent repairs are learned instead of discarded as small talk or quoted manuals. Requires no new external model archive and no data migration.
- **Measured gains:**
  - **Questions with an earlier date (`as_of`):** Small test **`8 of 8`** (up from `2 of 8`); 3-year benchmark after `3` years **`44 of 60`** (from `39 of 60`; **`204 of 256`** across all six ages from `188`; `36 of 60` from `33` on pre-existing stores); 1-year run on `main` **`55 of 60`** (from `51 of 60`; total right `218` vs `213 of 279`, unanswerable unchanged at `25 of 60`).
  - **Agent's own fixes found again:** **`38 of 48`** across three small tests (up from `10 of 48`: `10 of 12` from `4`, `16 of 20` from `3`, and `12 of 16` from `3` on a half-blind set written after `"keep"` was fitted; `42 of 48` kept as memories vs `31`; `14 of 20` found in a bank with `1,200` other facts).
  - **3-year life & older tests:** Right answers after `3` years rose from `210` to **`215 of 370`** (`973` → **`991 of 1,402`** across all six ages; deleted secrets still `0 of 8`); `14` older persona sets rose from `1,820` to **`1,824 of 1,936`** (none worse); blind sets 4–5 kept `45 of 256` unanswerable answered while known facts declined fell from `42` to **`38 of 416`**; repeated-question tests unchanged; agent's own sentences lost as quotes fell from `44 of 314` to **`32 of 336`** (non-independent, as the `"quoted"` cutoff was tuned to match quote detection on the same set; `0 of 56` tracked quoted sentences saved as facts).
- **Prices and trade-offs:**
  - **Slightly more wrong answers from surrounding context:** On the two small fix suites (`36` unanswerable questions), wrong answers rose from `1` to **`3 of 36`**. Across all six ages of the 3-year test, unanswerable questions returning something rose from `143` to **`146 of 360`** (`144` → `146` on the same store), when a reply right after an unrelated request got matched to the wrong project.
  - **A few ordinary facts lost and slightly wider quote/small-talk tolerance:** On the `148` older `conversation_learning` facts, learned facts dipped from `136` to **`133 of 148`** (while unnecessary memories also fell from `30` to `27`, outdated closed rose `43` → `44 of 64`, and true facts kept stayed `165 of 174`). One line of a pasted status report (`"cache: degraded"`) and one extra small-talk sentence (`"I spilled my tea"`) are now kept.
  - **Modest learning CPU increase:** Recall latency is unchanged (`31–34 ms` p50, `42–45 ms` p95 on the multi-year stores), while learning CPU rises from `1.1` to **`1.3 s`** on a short talk, `2.6` to **`3.2 s`** on a long agent turn (mostly because more fixes are learned), and `5.1` to **`5.6 s`** for a working day after `3` years.
  - **Pre-existing banks & dateless past questions:** Assistant memories learned before upgrading get their second context vector only when re-embedded (the answer check reads the stored request alongside them immediately). Asking about a prior state *without* a date (`"Where was it before Porto?"`) still finds only `1 of 8` because closed memories are not searched without `as_of` — callers should pass `as_of` (the MCP tool description now notes this). Outdated values that were never closed also remain visible at earlier dates.

### A question that was asked before is no longer its own answer

Previously, when conversations were captured, last week's stored question was the closest text to the same question asked again, so the verifier nearly always treated the old question as its own answer — even when the assistant had replied `"I don't know"`.

- **Recognizes repeated questions and reads the reply instead:** A stored message that only asks what the query asks (at most two new content words and at most 200 bytes longer; classified by the verifier using its existing training) is no longer treated as an answer on its own. Instead, Recall reads it together with the assistant's reply (skipping replies that say it is not known, detected by the verifier without phrase lists across English, Spanish, Portuguese, German, and French) and the start of what the user wrote next (if that adds support). If neither answers, the message is skipped. Requires no new model and no data migration, and works on already-stored conversations.
- **Measured gains (`verifier-v5-multilingual` + `verifier-deep-v1`):**
  - On `123` unanswerable questions asked again word-for-word: wrong answers dropped from `121` to **`28`** (no reply), `120` to **`34`** (after an `"I don't know"` reply), and `120` to **`62`** (after `"I don't know"` followed by the user talking about something else).
  - On `92` unanswerable search-word queries asked again: `92` → **`51`** (no reply), `92` → **`72`** (after `"I don't know"`), and `92` → `92` (user talks on).
  - On an 8-language evaluation set written for this change (non-blind): wrong answers on no-reply or `"I don't know"` exchanges dropped from `105` to **`35 of 108`**, user-talks-on exchanges from `72` to **`29 of 74`**, and repeated search words from `5` to **`0 of 5`**.
  - On older tests where nobody asks the same question twice (`1,936` older persona checks, blind sets 4–5, and the 3-year benchmark), results are unchanged.
- **Prices and trade-offs:**
  - **Known facts asked again are declined more often:** When a known fact's question was asked again word-for-word with no reply, `0 of 124` were declined before (because the repeated question made everything count as answered); now **`21 of 124`** are declined (still fewer than `32 of 124` for never-asked questions), and **`26 of 78`** for search words (from `0 of 78`). When only the reply had the answer, `0 of 124` questions and `0 of 78` search words are declined.
  - **Question-shaped facts and short notes can be hidden:** On the 8-language set, statements phrased with a question tag or yes/no form (`"The heating is on, yes?"`) are now declined **`5 of 18`** times (from `0 of 18`), self-answered questions (`"Where is the spare key? Under the planter!"`) **`2 of 7`** (from `0 of 7`), and bare keyword notes that only repeat the search words (`"heated pool"` for `"Is the pool heated?"`) **`4 of 4`** (from `0 of 4`). Replies expressing doubt or `"no"` rose slightly (`4` vs `2 of 132`), as did short replies followed by a topic switch (`3` vs `0 of 256`).
  - **Extra latency and verifier passes:** Recall takes **`5–10 ms`** longer when a repeated question had a reply (`15–20 ms` p50 vs `10–16 ms`), **`3 ms`** longer for search words (`5–6 ms`), and `19 ms` (vs `13 ms`) if asked ten times unanswered. Because a repeated question can require up to **4 sequential verifier passes** before the second reading, `NOT CHECKED` is more likely on a busy server.
  - **What is still missed:** About a third of `"I don't know"` replies are still missed (`35 of 108`, especially ones that repeat the question, explain at length, or use other languages), deferring replies (`"Let me look that up"`) still answer `9 of 11`, continuing talks hide only about half of unanswered questions and `0 of 10` search words, requests (`"tell me when..."`) and questions with more than two new words are untouched, and `verify_on_read = false` is unaffected.

### Permanent delete now covers stored conversations and works over MCP

Previously, `forget --purge` removed the memory record but left the underlying conversation intact, so Recall could still quote it and background learning (or `maintain relearn`) could recreate it.

- **Conversation redaction:** `agent-memory forget m-... --purge` now replaces sentences in stored conversations that say the same thing with `[…]`, leaving the rest of the message intact, and deletes or trims memories learned from those sentences. For one hour after a purge (in memory), the deleted fact is also stripped from newly captured turns so the request to forget it does not immediately re-add it.
- **Exact and reworded matching with previews:** Exact-word matches work without models; reworded sentences are matched by the embedder and verifier together. Every sentence removed in other words is quoted in the reply, and related memories that stay on purpose (saved by hand, newer values, conflicts, or another known person's own statement) are named so you can include them if needed. Use `--dry-run` to inspect everything before deleting.
- **Measured accuracy and trade-offs:** In the multi-year test, `0 of 8` deleted secrets still appear in conversation excerpts after a year (down from `8 of 8`). For reworded sentences with `verifier-v5-multilingual`: `119 of 138` matching sentences were found on the 63-memory fit set (`6 of 179` neighboring facts removed by mistake), and `22 of 25` on 12 unseen memories (`3 of 36` neighboring facts removed by mistake). With `verifier-v5` (English): `122 of 138` (`6 of 179`) and `19 of 25` (`0 of 36`).
- **Two-step permanent delete over MCP (stdio and HTTP):** `memory_forget` now accepts `purge: true`. The first call is always a dry run that returns every memory and sentence that would be removed plus a `confirm` code. Only a second call with that code deletes, and it refuses if new matching sentences appeared in between.
- **MCP `refs` list fix:** `memory_forget` now accepts `refs` as a list, matching its schema; previously those calls were refused, which broke retractions over MCP as well.

### First-person facts remember who said them

Previously, a quoted sentence such as `"I prefer tea"` was stored without its speaker, so searching by name failed and one person's statement about themselves could close another person's.

- **Speaker attribution end-to-end:** When a host sends an `author` name with a captured message, quoted memories keep that speaker as `author`, and `recall`, `about`, `get`, and `list` show `(said by <name>)`. The embedder, answer check, and background comparison all receive the speaker name.
- **Measured impact:** On held-out multi-speaker questions, the right memory comes first for `39 of 42` with the answer check on (up from `11 of 42`) and `41 of 42` with it off (up from `28 of 42`). True facts wrongly closed by another person's first-person statement dropped from `2 of 7` (held-out) and `2 of 7` (dev) to `0 + 0`. On the small unanswerable subset, `5 of 13` held-out questions got an answer (`3 of 13` before; `1 of 14` on dev vs `3 of 14` before).
- **Person erasure and context:** Forgetting a person now also strips their name from stored messages even if no memory was learned from them. `context` now includes what a teammate known only by name said about a task while continuing to exclude other host-identified users.

### Later plain facts can close older conflicting ones

Previously, two plain statements with different values (`"The server is in Oslo"`, later `"The server is in Turin"`) stayed open as a conflict because neither phrasing explicitly signaled a change.

- **Combined verifier + curator rule:** When the verifier is at least 90% sure two non-event facts disagree and both come from the same speaker (or no known speaker), the local curator is asked whether the older fact is over. If the curator finds it likelier than not (`> 50%`), the older fact's `valid_to` is closed (it stays available for `as_of` historical queries). What another known person said, less-trusted sources, and events are not closed by this rule.
- **Measured impact (non-blind labelled sets with curator):** `44 of 64` same-sentence value changes now close (up from `0 of 64`), other outdated memories closed rose from `93` to `95 of 134`, and true memories still current stayed `849 of 858`. Trade-offs: disputes between two named sources kept as conflicts went from `71` to `68 of 80` (3 more close one side, still kept in history) and wrongly linked/closed pairs went from `49` to `52`. Over one year in the multi-year test, changed facts keeping an old value dropped from `82` to `73 of 114` and clean answers rose from `179` (`64%`) to `186 of 279` (`67%`).
- **Scoped curator cost on `remember`:** Agent-saved facts are now sent to the curator only when the verifier is sure they disagree with another fact (unless `[curator] check_saved_facts = true` is set), taking about `0.3 s` CPU per check (plus ~`0.9 s` if the curator has to load).

### Facts that change a second time close old values, and repeated events stay

Previously, when a fact changed more than once (`"moved to Oslo"`, then `"moved to Turin"`) or changed indirectly in other words, the curator's adapter often left the older value open — and on Memora it also closed repeated events like daily coffees or walks (`"I spent $5 on coffee this morning"` ended by the next morning's coffee).

- **Retrained built-in curator adapter:** Trained on additional examples of second changes, temporary (`"until Friday"`) statements, repeated events (meals, purchases, runs, visits, outages, deploys), and plain-to-plain value changes. No engine change and no new external model archive are required.
- **Measured gains (comparing the new adapter against the prior adapter on `main`):**
  - Held-out invented texts (curator alone, >=90% confidence, non-blind): second changes closed **`147 of 185`** (from `93`), indirect changes in other words **`52 of 86`** (from `42`), corrected events **`23 of 27`** (from `10`), false closures of repeated events **`0 of 496`** (down from `58`), and false closures next to second changes **`1 of 574`** (down from `8`). With verifier + curator on `96` event pairs, **`3`** close (down from `11`; all `3` are closed by the verifier alone).
  - Memora (first 2 people, `content_writer` and `creative_designer`): meals and coffees wrongly ended by the next one dropped from `11` to **`1 of 38`**, and daily steps from `1` to **`0 of 14`** (on 2 additional people, `academic_researcher` and `business_executive`, **`0 of 42`** such events are wrongly ended). Outdated facts closed rose from `15` to **`23 of 48`**, default recall rose from `66%` to **`70%`** (sum questions such as `"how much did I spend on coffee?"` rose from `54%` to **`73%`**), outdated facts staying away or paired with the update rose from `75%` to **`79%`**, and total held rose from `87%` to **`89%`**.
  - Labelled notes (`consolidation_quality`): plain-to-plain changes closed rose from `46` to **`57 of 64`**, and disputes kept as conflicts rose from `69` to **`70 of 80`**.
  - Simulated year (`years`): right answers rose from `207` to **`211 of 279` (`76%`)**, right answers with an outdated value beside them fell from `52` to **`47`**, changed facts keeping an old value fell from `51` to **`47 of 114`** (indirect changes from `31` to **`25 of 84`**), and historical `as_of` answers rose from `48` to **`51 of 60`**.
  - To-dos completed in passing: **`10 of 18`** close (from `8`), with `0 of 936` unrelated pairs and `0 of 216` likes closed.
- **Prices and trade-offs:**
  - **Agent-saved plain same-sentence changes close less often:** In the simulated year, plain same-sentence updates saved directly by the agent closed **`4 of 14`** (down from `7 of 14` with the old adapter; total same-sentence last changes keeping an old value rose from `18` to `20 of 27`).
  - **Small regressions on older sets and true-fact retention:** On the 6 older `conversation_learning` sets, other true facts still current dipped from `168` to **`165 of 174`** (`43` vs `42 of 64` outdated closed). In the simulated year, true facts wrongly closed rose from `1` to **`2 of 338`** (including a second role for the same person), settled/active disputes answered rightly dropped from `10` to **`8 of 12`**, and answers returning only an outdated or disputed value moved from `3` to `4`.

### News closes what it replaces more often, finished to-dos close, and unrelated endings drop

Previously, about half of finished to-dos stayed open in Memora and our own lists (`"The new tyres are on the van"` did not end `"Remind me to order new tyres for the van"`), while long general remarks that shared a mood with an older memory could close an unrelated fact (`"I just love the feeling of the warm sun..."` ended `"I need to plan some quiet research time for myself soon"`).

- **Further retrained built-in curator adapter:** Trained further on invented to-dos, short and long remarks that end nothing, changing tastes across three languages, and other people's news (`"He gave up the accordion"` does not end `"I play the accordion"`). No engine code changes and no new external model archive are required.
- **Measured gains (non-blind, measured with the partial updates above; before vs now is the prior adapter vs the new adapter on the same engine):**
  - **Memora (`4` people, `600` conversations):** Outdated facts closed rose from `35` to **`43 of 97`**, finished to-dos closed rose from `23` to **`31 of 46`**, and about **`20` unrelated endings** (mostly between general remarks) are gone. Outdated facts staying away from a large recall rose from `30% / 33%` to **`33% / 38%`** (default recall: `62% / 54%` → **`65% / 54%`**). Repeated meals, purchases, and daily steps wrongly ended stayed `2` of about `100`.
  - **Whole conversations (`conversation_learning`):** Outdated facts closed on the six older sets rose from `44` to **`48 of 64`** (`164` vs `165 of 174` other facts still current).
  - **Simulated year (`years`):** **`218 of 279`** answers are right (from `217`), changed facts keeping an old value dropped from `48` to **`45 of 114`**, and true facts wrongly closed stayed `2 of 338`.
- **Prices and trade-offs:**
  - **A few new wrong endings and lost right endings:** On Memora, `5` new unrelated endings appeared (such as general daily-task remarks), `5–6` right endings were lost, and lists ending as a whole when one item went moved from `5` to `6`. Disputes in labelled notes kept as disputes moved from `70` to `69 of 80` (`7` vs `6` losing a side), and multi-person outdated facts closed moved from `6` to `5 of 6`.
  - **What is still weak:** `54 of 97` outdated facts on Memora still stay open; to-dos finished indirectly without saying so still stay open (`12 of 58` endings missed on our unseen list); news about a user's relatives in Spanish and Portuguese can still close the wrong memory (`5` cases on the unseen list, `0` in English); a step toward a task can count as done (`"I booked the renewal..."`); and occasional unrelated remarks still close a memory.

### Fewer false conflicts between different people and repeated events

Previously, background learning linked facts of the same kind about two different people (for example, two people's desk numbers) as a conflict and could treat repeated events as conflicting.

- **Cleaner multi-person and event links:** Facts of the same kind about two different people are no longer taken for a conflict, and repeated events stay apart. Updating requires a new server build; no new model files are needed.
- **Measured impact:**
  - False links in new multi-person banks dropped from `11` to **`3`**.
  - Simulated year (`verifier-v5-multilingual`): **`75%`** right (up from `67%`), changed facts keeping an old value dropped from `73` to **`49 of 114`**, pairs counted as a conflict dropped from `357` to **`294`**, and `1 of 338` true facts was closed (was `0`).
  - Repeated events stay apart: same-word event false conflicts dropped from `93` to **`3 of 126`** with the multilingual verifier (`74` → **`5`** English).
- **Trade-offs (what got worse):** A task that moves to another person is closed in **`21 of 112`** cases (down from `25` with the multilingual checker; English: **`39`** from `51`). With the multilingual verifier, repeated events are newly wrongly closed in **`3 of 126`** cases (from `0`, losing true facts), and false conflicts between two sources naming different things rose from `43` to **`64 of 66`** (English: `39` → **`56`**). Temporary changes (changes that hold only for a while, such as `"This week the shuttle leaves at 9:15"`) still wrongly close the permanent fact that holds otherwise.

### To-dos and likes mentioned in passing are now learned

Previously, the curator's `"keep"` read-out rarely saved to-dos or likes mentioned in passing (`"That reminds me, I need to renew my passport"`, `"I love the cello"`).

- **Refitted `"keep"` read-out:** Trained on `685` new sentences across five languages (English, Spanish, Portuguese, German, and French). Only the built-in `"keep"` read-out changed; no code or external model archive changes are needed.
- **Measured impact:**
  - Held-out sentences written after the last fit: to-dos and plans **`12 of 12`** (up from `3 of 12`), likes and dislikes **`12 of 12`** (from `9 of 12`), finished to-dos/facts/findings `11 of 13` (from `10 of 13`), while general knowledge and assistant chatter wrongly kept dropped from `8 of 17` to **`1 of 17`**.
  - New 16-conversation suite: **`16 of 16`** facts learned (from `12 of 16`), unnecessary memories dropped from `10` to **`2`**, and finished to-dos closed rose from `5 of 7` to **`7 of 7`**. On the 136 older conversations: `136 of 148` facts learned (`138` before), `30` unnecessary (`33` before), and `0 of 56` tracked quoted sentences saved as facts.
  - Memora (first 2 of 10 people, 303 conversations, 30 questions): new to-dos kept **`23 of 23`** (from `0 of 23`), new likes **`29 of 29`** (from `6 of 29`), memory holds **`85%`** of what it should (from `47%`), default recall returns **`70%`** (from `41%`), FAMA rose from `39` to **`65`**, and median recall stayed `29 ms`.
- **Trade-offs:** Because more facts are learned (`49 of 51` ended facts vs `19` before on those 2 Memora people), outdated facts returned without the news that ended them rose from `10%` to `24%` (`81%` → `55%` left out). Keeping more sentences adds ~`1.2 s` CPU per extra memory on Memora (`916 s` vs `773 s`); in the 30-day multi-year test total CPU is `164 s` (vs `162 s`), while the fixed 6-talk working-day metric rises from `4.5–4.6 s` to `4.9–5.6 s` because more remarks are kept.

### New memories index ahead of comparisons, with live `indexing:` status

Previously, a backlog of background comparison (`consolidate`) jobs could delay indexing newly saved memories, and callers had no text indication that a recent save was still being indexed.

- **Indexing prioritized over comparisons:** While any memory still has encoding, appraisal, or linking pending, the background pipeline claims at most one `consolidate` job per round. `consolidate` jobs now run at a flat base priority in arrival order so a continuous stream of higher-salience saves cannot starve older comparisons.
- **Measured (stand-in 100 ms comparison cost, SQLite release build, no embedder, one run each):** a note saved `0.5 s` after `100` or `300` queued notes was indexed in **`0.4–0.6 s`** or **`2.1 s`** (down from `9.9 s` and `31 s`), with total queue drain time unchanged.
- **Live `indexing:` status line:** Text replies for `remember`, `recall`, and `about` now end with a line starting `indexing:` while indexing is in progress (`recall` and `about` omit it if it would exceed `max_tokens`; non-text renders do zero extra store reads).

### Smarter secret redaction and save-time notices

- **Harmless config values kept:** Non-strict key/value settings with harmless values (booleans, small numbers, `null`/`nil`/`undefined`, safe flags such as `refreshToken:true` or `apiKey:false`) are no longer needlessly redacted. Strict secret keys (`password`, `passwd`, `pwd`, `passphrase`, `secret`, `pin`, `passcode`, `credentials`, compound OTP/MFA/verification/reset/auth/recovery token/code keys, etc.) and URL query secrets remain strictly redacted.
- **Redaction notices on save:** Save responses (`Remember`, `Revise`, `Reflect`, `Reconcile`, `Capture`, `Notes`, `Watch`, `RuleAdd`, `IdentityEdit`) now report when values were redacted, leaving the AMP v1 wire schema unchanged.

### Optional models no longer block startup, and every model archive ships its licence notices

- **Graceful start without optional models:** Starting `agent-memoryd` without an embedding model (for example with `--download manual` and no `--model-dir` or cached embedder), without a checker model, or with `curator.mode = "local"` when the optional curator model is not installed no longer stops the server. It starts cleanly, runs and recalls without the missing model, and reports what is missing and what that means in the startup log and `status`. A wrong path or a damaged model file remains an error with a clear message.
- **Licence and notice files in every model archive:** `tools/package-models.sh` now ships `LICENSE` and `NOTICE` in every packaged model archive (and fails if either is missing), and the root `NOTICE` credits every model and data source that asks for attribution (including CC BY, OANC, Granite, and Qwen).

### Relationship and identity provenance

- **Session preserved:** Relationship updates (`UpdateRelationship`) and identity proposals (`ProposeIdentity`) created via `reconcile` or conversation distillation now keep the originating conversation's `session` metadata.

### Apache-2.0-compatible built-in embedding centre

- **Replaced share-alike derived vector:** The built-in `granite-r2.center.f32` embedding code centre (previously derived from CC BY-SA Simple English Wikipedia) has been replaced with a 384-dimensional mean vector computed from 20,000 English Wikinews sentences (CC BY 2.5, credited in `NOTICE`; no text is shipped).
- **Zero re-encoding on upgrade:** Active vector spaces now match by model and dimension, so existing banks keep their stored `code_center` across upgrades and downgrades with zero re-encoding. New banks use the new centre. Importing a bank with a different centre into an existing bank queues re-embedding into the bank's active space.

### New evaluation tools, test harness fixes, and updated documentation

- **`agent-memory-bench years`:** A self-contained 3-year single-agent benchmark (no paid APIs) measuring accuracy, fact changes, deletion, latency, RAM, and CPU as a bank ages.
- **`agent-memory-bench memora` and `beam`:** Local-model runners measuring retrieval on the public long-memory tests Memora (Apache 2.0) and BEAM (CC BY-SA 4.0, downloaded separately and never stored in or trained on by this repository). No LLM answers or judges, so scores compare versions of `agent-memory` rather than published leaderboards.
- **End-to-end right-answer evaluation (`crates/agent-memory-testkit/external-results/right-answers/README.md`, `tools/public-tests/answers/right_answers.py`):** Measures how many answers are right when a reader model (Claude Sonnet 5.6, graded by Claude Haiku 5.5 and Claude Sonnet 5.6) reads what Recall returns on LongMemEval-S (`150 of 500` questions), BEAM 100K (`400` questions across `20` chats), and Memora weekly (`150` questions across `10` people), measured prior to the latest curator adapter and partial updates:
  - **LongMemEval-S (`150` questions):** Default recall (`20` memories, `1,000` tokens, plain memory texts) scores **`70.7 / 70.0%`**, large recall (`200` memories, `32,000` tokens, plain texts) scores **`82.0 / 80.0%`**, adding the day before each memory in a trial lifts large recall to **`92.7%`** (`40 of 40` time questions vs `24 / 22`), and arranging by conversation and date with assistant replies gives **`96.7%`**.
  - **BEAM 100K (`400` questions):** Default recall (`~800` tokens) scores **`58.4 / 56.4`** mean grade vs **`72.2 / 69.9`** for large recall (`~8,400` tokens). On `10` of the shorter chats (`~125,000` tokens average), large recall scores **`70.5 / 68.5`** vs **`72.7 / 72.1`** when the same reader gets the whole chat.
  - **Memora weekly (`150` questions, FAMA):** Default recall (`~800` tokens) scores **`46.4 / 45.6`**, `50` memories / `4,000` tokens (`~2,000` tokens used) scores **`55 / 56`**, and large recall (`~7,400` tokens) scores **`58.9 / 57.1`** (`60.7 / 61.3` with the date trial).
  - **Limits of the evaluation:** The page also lists published numbers from other systems for context, but because readers, graders, prompts, token budgets, and samples all differ, no ranking against other platforms can be drawn from it. In our runs, reader and graders come from the same model family; LongMemEval ran on `150` of `500` questions (`77` from the retrieval tuning half) with user messages saved directly and no background learning; BEAM covered only the shortest (`100K`) length (and the whole-chat check only `10` of the shorter chats); Memora covered only the weekly split; readers answered `7–25` questions per session; and Memora grader variance was up to `3.3` points. The results highlight three main gaps for default recall: small default token budget (`10–14` points below large recall), memory text not showing when a memory was told (`9–13` points on LongMemEval), and unclosed outdated facts on Memora.
- **Sixth and seventh blind recall sets (`v22-blind-6`, `v22-blind-7`):** Sealed evaluation sets adding preference, multi-person, and repeated-conflict checks. `v22-blind-6` was scored against `main` + `verifier-deep-v1` (`271 of 352` passed, `41 of 128` unanswerable answered, `21 of 208` known declined); a candidate `verifier-deep-v2` with wider reading rules was tested and **not merged** because it traded fewer declined known facts (`6 of 208`) for more wrong answers (`63 of 128`) and lower overall pass count (`257 of 352`). `v22-blind-7` was scored against `main` + `verifier-deep-v1` (`304 of 352` passed, `16 of 128` unanswerable answered, `7 of 208` known declined; on preferences `35 of 60` unanswerable answered and `7 of 120` known declined); a candidate `verifier-deep-v3` was level with `verifier-deep-v1` (`304 of 352`, `16 of 128` wrong, `9 of 208` declined) and **not merged**.
- **Server test harnesses respect `TMPDIR`:** Integration test harnesses in `agent-memory-server` now derive temporary base directories from `TMPDIR` (falling back to `std::env::temp_dir()` and `/tmp` when empty) and use compact hex per-test directory names so Unix domain socket paths stay within macOS (`103` bytes) and Linux (`107` bytes) `SUN_LEN` limits.
- **Refreshed docs:** `README.md` and `docs/deployment-guide.md` updated to match current behavior and verified end-to-end on a clean folder.

---

## What gets better (measured numbers and limits)

All CPU and latency numbers below were measured on 4-core x86-64 Xeon (AVX-512, 2.1 GHz) virtual machines with nothing else running. Expect roughly ±10% run-to-run variance on shared hosts; ARM builds use candle kernels for the local curator.

### Quiet agents cost ~500× less CPU

- Background workers now remember when each agent's next job is due and re-check a store only after a write.
- **Measured:** `300` idle agents drop from `1.4–1.5` CPU cores to **`0.003`** of a core between upkeep rounds (`180` agents: `0.30` → **`0.002`** cores).
- **Limit:** Half-hourly upkeep on agents that were active that day adds ~`0.06 s` CPU per agent (~`0.01` of a core on average for `300` active agents, ~`0.03` for `1,000`). Keeping `1,000` agents under `0.01` of a core holds only for agents unused that day.

### Busy servers check answers instead of skipping verification

- Default `recall.deadline_ms` increased from `80 ms` to **`250 ms`** for CLI and callers that do not send their own deadline (MCP sends `10,000`, the Rust SDK sends `2,000`). Calls now wait up to a third of their remaining budget (`100 ms` max, up from `25 ms`) for a busy verifier.
- Recalls waiting for a SQLite reader connection now run in arrival order (FIFO), each memory gets `6` connections instead of `4` (`5` for Recalls; process cap stays `128`; peak grows by `17 MiB`), and nearest codes are picked in one pass over distances.
- Per-pair verifier threading, one-byte-per-row in-memory text lengths for SQLite BM25 (`~2–3 MB` for 1M memories + 1M messages), and single-unit compilation of `agent-memory-embed` cut a standalone verifier pass from `64` to **`43 ms`** CPU (`17` → **`13 ms`** wall) and a 1M-memory checked recall from `162` to **`143 ms`** CPU.
- **Measured (1M memories + 1M messages, 4 cores, `250 ms` default deadline):**
  - `1` client, checked: unchecked answers `5 of 100` → **`0 of 100`** (`68 / 93 ms` p50/p95, from `76 / 90 ms`).
  - `4` non-stop clients, checked: unchecked answers `89 of 95` → **`0 of 95`** (`153 / 224 ms`, from `91 / 152 ms` — higher latency because answers are now checked).
  - `8` non-stop clients, checked: unchecked answers dropped from `40 of 95` to **`24 of 95`** and p95 latency dropped from `344 ms` to **`264 ms`** (`4 of 95` unchecked at `deadline_ms = 350`; `0 of 95` at `10,000 ms`).
- **Measured (250 memories, 8 and 16 concurrent conversations, 4 cores):**
  - Unchecked answers dropped from `14 of 96` and `12 of 96` to **`0 of 96`** each; peak server RAM dropped from `496 MB` to **`468 MB`**.
- **Limit:** `8` non-stop clients on `1M` memories saturate 4 cores (~`28` checked recalls/s at `0.14 s` CPU each, needing roughly one core per client), leaving `24 of 95` answers unchecked at `250 ms`. Speed, CPU, and RAM goals at 1M memories are documented in `docs/plans/v2.2-running-cost.md`. Operators who prefer the old latency-first cap can set `recall.deadline_ms = 80`.

### Learning from conversations uses less than half the CPU and a third less RAM

- **Cheaper curator loading:** Only the first 12 of 24 layers load for reading (the rest and the output table load only if writing is needed), word rows are read on demand from disk, weights pack directly from the file, `tokenizer.json` is parsed once instead of three times, and the file hash and fixed-prompt prefix state survive idle unloads.
- **Read once, skip tool calls:** A small quote-screening read-out lets most sentences be read once instead of twice; `[tool_use ...]` blocks are no longer read during distillation (they stay in stored conversations and remain searchable, and no longer crowd out later text in the 4,096-character window).
- **Measured (first month of the multi-year test, 4 cores):**
  - Curator load time: `3.1 s` → **`0.9 s`** CPU.
  - Peak server RAM while learning: `1,048 MiB` → **`709 MiB`** (further reduced to **`466 MiB`** with the compact verifier word list below).
  - One agent working day (2 conversations, 6 saved memories, 2 recalls): `9.4 s` → `5.3 s` (cheaper loading) → **`4.4 s`** CPU (read once + skip tool calls), then `4.9–5.6 s` after refitting `"keep"` for to-dos and likes (and **`5.6 s`** after `3` years following the past/fixes refit above, up from `5.1 s`).
- **Measured (standalone distillation suites, 4 cores):**
  - Long agent turn with tool calls (model loaded): `6.6 s` → **`4.0 s`** CPU, learning **`18` memories** instead of `13` (on the separate past/fixes agent-turn benchmark above, `2.6` → `3.2 s` as more fixes are learned).
  - `136` labelled conversations: `138 of 148` facts learned (`140` before) and **`0 of 56`** quoted sentences saved as facts (`1` before), in **`43 s`** instead of `75 s` (subsequently `136 of 148` after the to-dos/likes refit and **`133 of 148`** after the past/fixes refit above).
  - Unseen long pasted mails and reports: **`104 of 172`** quoted sentences recognized (`48 of 172` before); documentation sentences falsely rejected as quotes dropped from `17 of 290` to **`2 of 290`**.
- **Limits:** Long reports without tool calls still take ~`14.2 s` (`14.7 s` before). Roughly two-fifths of a long pasted quote can still be taken for the speaker's own words, and roughly a quarter of own words next to a long quote can be mistaken for a quote.

### Server with the answer check uses ~228 MiB less RAM

- **Compact multilingual verifier word list:** `verifier-v5-multilingual`'s 250,000-piece vocabulary was previously stored by the tokenizer library as a tree with a hash table per node (`~230 MiB` RAM for a `17 MB` file). Storing the same tree in three flat arrays takes about **`13 MiB`** with identical tokenization.
- **Measured:**
  - Server with both answer checks right after start: `372 MiB` → **`144 MiB`**.
  - `179` agents used sequentially (3 memories + 1 recall each): `670 MiB` → **`417 MiB`**.
  - First month of the multi-year test after all questions: `386 MiB` → **`157 MiB`**.
  - Peak server RAM while learning with the curator loaded: `719 MiB` → **`466 MiB`**.
  - Server startup and post-idle verifier reload CPU: `~1.1 s` → **`0.7 s`**, with unchanged recall latency (`22 / 26 ms` p50/p95) and identical answers (verified bit-for-bit across `33,786` text pairs and `3,000` synthetic vocabularies).
- **Limits:** Applies to the multilingual unigram word list; other vocabularies (the English verifier, the embedder at `~28 MiB`, and the curator while loaded) continue to use the standard tokenizer library. Each open agent still holds `~1.5 MiB` for its SQLite connections (up to `128` open connections process-wide, closed after `10` quiet minutes).

---

## Current limitations (what it still can't do)

- **Repeated, indirect, partial, and temporary fact changes:** In the simulated year, `45 of 114` changed facts still keep an older value as current (down from `47–48` before the latest curator adapter; prior breakdown `20 of 27` same-sentence last changes, `25 of 84` in other words). On Memora, `54 of 97` outdated facts and `15 of 46` finished to-dos still stay open, and `12 of 58` indirect to-do endings are missed on our unseen list. Single-sentence comma-joined lists (`"A runs v1, B runs v2, and C runs v3"`) still stay whole on partial updates, temporary changes (overrides that hold only for a while) still wrongly close the permanent fact that holds otherwise, agent-saved same-sentence updates close less often (`4 of 14`), a task moving to another person is closed less often (`21 of 112` multilingual, `39 of 112` English), news about a user's relatives in Spanish/Portuguese or a step toward a task can still close the wrong memory, and occasional unrelated remarks can still close a memory when the curator is >=90% confident.
- **Unanswerable questions, declined preferences, and repeated questions:** With `verifier-v5-multilingual` + `verifier-deep-v1`, `33`, `12`, `41`, and `16` of `128` unanswerable questions still get an answer on the fourth, fifth, sixth, and seventh blind sets, while **`38 of 416`** known facts are declined across blind sets 4 and 5 combined (down from `42`, i.e., `25` and `17` of `208` before the past/fixes update), `21 of 208` on blind set 6 (preferences: `11 of 120` known declined, `41 of 60` unanswerable answered; `5 of 30` disagreements shown), and `7 of 208` on blind set 7 (preferences: `7 of 120` known declined, `35 of 60` unanswerable answered; `13 of 30` disagreements shown). In the multi-year test on `main`, **`25 of 60`** never-told questions return memories in the 1-year run (**`146 of 360`** across all six ages of the 3-year run). For previously asked questions, about a third of `"I don't know"` replies (`35 of 108`), most deferring replies (`9 of 11`), roughly half of continuing talks (`62 of 123`), and all continuing search-word talks still return an answer, while some question-shaped facts (`5 of 18`) and bare keyword notes (`4 of 4`) can be declined.
- **Multi-session, summary, and dateless-past recall:** On BEAM (`12` chats, `215` answerable questions), default recall (`k=20`, `1,000` tokens, answer check on) returns `51%` of needed exchanges (up from `45%`) vs `79%` for `100` memories / `4,000` tokens (unchecked) and `79%` held in memory without excerpts, but `32 of 215` known questions (`15%`) are still declined — including half of multi-session questions and nearly half of summaries — and callers asking for summaries or broad lists should still pass `k > 50`. Conversation excerpts mark sentences whose quoting memory has been closed, but outdated sentences that background learning did not close still appear unmarked. Questions about a prior state *without* an explicit `as_of` date (`"Where was it before Porto?"`) still find only `1 of 8` because closed memories are not searched without `as_of`, and outdated values that were never closed also remain visible in `as_of` results.
- **Background learning gaps:** Bare orders to agents pasted without attribution are still kept as user facts (never rules); short notices of something that changed (`"My shoulder doesn't hurt any more"`) are missed slightly more often after the `"keep"` refit; to-dos stay current until someone says they are done.
- **Remaining false links and clutter over years:** False links between similar facts about different people are much lower (`3` in new multi-person banks, down from `11`), but duplicate current memories and conflict pairs still accumulate over three years in the benchmark.
- **Permanent delete (`forget --purge`):** Deletes whole sentences; reworded matching can miss paraphrases or remove a neighboring fact — always check `--dry-run` (or the first MCP call) and re-save any unrelated fact if needed. Does not search notes, reminders, identity, entity names, exports, backups, or harness logs. Sentences over 400 characters match exact words only; deleting a single conversation by `e-` ref is not supported yet; facts stated again more than an hour later are learned again.
- **Speaker attribution:** Requires the host to send speaker `author` metadata (Claude Code and Codex hooks do not name speakers). Memories learned before this release have no speaker. Two people with the same name merge unless an admin sends identities. A shared fact told by one named speaker and corrected by another is still flagged as a conflict rather than closed.
- **High-concurrency and long-report costs:** `8` non-stop clients on `1M` memories saturate 4 CPU cores (`24 of 95` answers unchecked at the `250 ms` default deadline, down from `40 of 95`). Long reports without tool calls still take ~`14 s` CPU to distill, and roughly two-fifths of a long pasted quote can still be learned as the speaker's own words.
- **Not built yet:** Postgres storage backend (SQLite only), a general HTTP/JSON API for all operations (AMP v1 protobuf, MCP, and opt-in Memory Explorer HTTP only), and self-forming agent identity from reflections.
