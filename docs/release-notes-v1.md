# Agent Memory v1 — Release Notes (Draft)

> **Draft:** Covers everything merged on `main` since `v2.2.0-alpha.5` (through `d779138`). More changes are expected before the v1 tag; sections marked *Pending* are placeholders for work still in progress and are **not** in `main` yet.

This release is the first non-alpha version of `agent-memory`. Everything runs locally on CPU with Apache-2.0-compatible code, models, and built-in data.

---

## Pending before v1 (not yet merged)

*Leave room here as each item lands on `main`; none of the items below are included yet.*

- **[Pending] Indirect fact changes:** closing an older fact when a change is told indirectly in other words (model retraining in progress; numbers to follow).
- **[Pending] Improved second-stage answer check:** declining fewer known preferences and giving fewer wrong answers, to be scored on the sixth blind recall set.

---

## What is new since `v2.2.0-alpha.5`

### Recall text now states whether memory answers

Previously, callers reading plain text over the CLI or MCP received a list of memories without knowing whether Recall had verified an answer, found a conflict, or skipped verification.

- **Verdict line under the memory fence:** Text replies now end with a single line naming what Recall found: `ANSWERED BY m-...`, `THESE DISAGREE: ...`, `MORE THAN ONE ANSWER: ...`, `RELATED ONLY, none says the answer: ...`, `UNCLEAR: ...`, `MATCHED BY WORDS, not judged...`, `NOT CHECKED: ...`, `NO MEMORY MATCHES THESE WORDS`, `NO MEMORY ANSWERS THIS`, or `NO ROOM for ...`. Warnings (`stale`, `suspect`, `untrusted`) are repeated on the cited refs. Typed/JSON replies keep their existing `answer_status` fields. Because the verdict line counts toward `max_tokens`, very tight token budgets may show slightly fewer related memories.
- **No more length-based guesses when the verifier is unavailable:** A query without a question mark is no longer treated as a keyword query when the verifier is busy, unloaded, or out of time. It now returns the closest memories marked `NOT CHECKED` (`answer_unchecked`) and wakes an idle verifier. In a test with 8 concurrent clients and 1,584 unmarked questions, unchecked `answerable` replies dropped from `211` to `0`, and false `no memory matches` on present memories dropped from `26` to `0`.
- **Keyword queries no longer hide better matches behind a conflict:** When a keyword query touches a known conflict, Recall now reports `conflict` only if no other matching memory shares more query words than the conflicting pair, and still includes the other matching memories as related.
- **Line-separator hygiene:** Unicode line separators (`U+2028`, `U+2029`) can no longer start a new line in rendered memory text.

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

### Fewer false conflicts between different people and repeated events

Previously, background learning linked facts of the same kind about two different people (for example, two people's desk numbers) as a conflict and could treat repeated events as conflicting.

- **Cleaner multi-person and event links:** Facts of the same kind about two different people are no longer taken for a conflict, and repeated events stay apart. Updating requires a new server build; no new model files are needed.
- **Measured impact:**
  - False links in new multi-person banks dropped from `11` to **`3`** (none on a real server).
  - Simulated year (`verifier-v5-multilingual`): **`75%`** right (up from `67%`), changed facts keeping an old value dropped from `73` to **`49 of 114`**, pairs counted as a conflict dropped from `357` to **`294`**, and `1 of 338` true facts was closed (was `0`).
  - Repeated events stay apart.
- **Trade-offs (what got worse):** A task that moves to another person is closed in **`21 of 112`** cases (down from `25` with the multilingual checker; English: **`39`** from `51`). Temporary changes (changes that hold only for a while) remain open.

### Relationship and identity provenance

- **Session preserved:** Relationship updates (`UpdateRelationship`) and identity proposals (`ProposeIdentity`) created via `reconcile` or conversation distillation now keep the originating conversation's `session` metadata.

### Apache-2.0-compatible built-in embedding centre

- **Replaced share-alike derived vector:** The built-in `granite-r2.center.f32` embedding code centre (previously derived from CC BY-SA Simple English Wikipedia) has been replaced with a 384-dimensional mean vector computed from 20,000 English Wikinews sentences (CC BY 2.5, credited in `NOTICE`; no text is shipped).
- **Zero re-encoding on upgrade:** Active vector spaces now match by model and dimension, so existing banks keep their stored `code_center` across upgrades and downgrades with zero re-encoding. New banks use the new centre. Importing a bank with a different centre into an existing bank queues re-embedding into the bank's active space.

### New evaluation tools and updated documentation

- **`agent-memory-bench years`:** A self-contained 3-year single-agent benchmark (no paid APIs) measuring accuracy, fact changes, deletion, latency, RAM, and CPU as a bank ages.
- **Sixth blind recall set (`v22-blind-6`):** Sealed evaluation set adding preference, multi-person, and repeated-conflict checks (not yet scored).
- **Refreshed docs:** `README.md` and `docs/deployment-guide.md` updated to match current behavior, tested end-to-end on a clean setup.

---

## What gets better (measured numbers and limits)

All CPU and latency numbers below were measured on 4-core x86-64 Xeon (AVX-512, 2.1 GHz) virtual machines with nothing else running. Expect roughly ±10% run-to-run variance on shared hosts; ARM builds use candle kernels for the local curator.

### Quiet agents cost ~500× less CPU

- Background workers now remember when each agent's next job is due and re-check a store only after a write.
- **Measured:** `300` idle agents drop from `1.4–1.5` CPU cores to **`0.003`** of a core between upkeep rounds (`180` agents: `0.30` → **`0.002`** cores).
- **Limit:** Half-hourly upkeep on agents that were active that day adds ~`0.06 s` CPU per agent (~`0.01` of a core on average for `300` active agents, ~`0.03` for `1,000`). Keeping `1,000` agents under `0.01` of a core holds only for agents unused that day.

### Busy servers check answers instead of skipping verification

- Default `recall.deadline_ms` increased from `80 ms` to **`250 ms`** for CLI and callers that do not send their own deadline (MCP sends `10,000`, the Rust SDK sends `2,000`). Calls now wait up to a third of their remaining budget (`100 ms` max, up from `25 ms`) for a busy verifier.
- Per-pair verifier threading, one-byte-per-row in-memory text lengths for SQLite BM25 (`~2–3 MB` for 1M memories + 1M messages), and single-unit compilation of `agent-memory-embed` cut a standalone verifier pass from `64` to **`43 ms`** CPU (`17` → **`13 ms`** wall) and a 1M-memory checked recall from `162` to **`143 ms`** CPU.
- **Measured (1M memories + 1M messages, 4 cores, `250 ms` default deadline):**
  - `1` client, checked: unchecked answers `5 of 100` → **`0 of 100`** (`68 / 93 ms` p50/p95, from `76 / 90 ms`).
  - `4` non-stop clients, checked: unchecked answers `89 of 95` → **`0 of 95`** (`153 / 224 ms`, from `91 / 152 ms` — higher latency because answers are now checked).
  - `250` memories, `8` and `16` concurrent conversations: unchecked answers `14 of 96` and `12 of 96` → **`0 of 96`** each; peak server RAM `496 MB` → **`468 MB`**.
- **Limit:** `8` non-stop clients on `1M` memories saturate 4 cores (~`28` checked recalls/s at `0.14 s` CPU each), leaving `40 of 95` answers unchecked at `250 ms` (`0 of 95` at a `10,000 ms` deadline, `285 / 475 ms`). Operators who prefer the old latency-first cap can set `recall.deadline_ms = 80`.

### Learning from conversations uses less than half the CPU and a third less RAM

- **Cheaper curator loading:** Only the first 12 of 24 layers load for reading (the rest and the output table load only if writing is needed), word rows are read on demand from disk, weights pack directly from the file, `tokenizer.json` is parsed once instead of three times, and the file hash and fixed-prompt prefix state survive idle unloads.
- **Read once, skip tool calls:** A small quote-screening read-out lets most sentences be read once instead of twice; `[tool_use ...]` blocks are no longer read during distillation (they stay in stored conversations and remain searchable, and no longer crowd out later text in the 4,096-character window).
- **Measured (first month of the multi-year test, 4 cores):**
  - Curator load time: `3.1 s` → **`0.9 s`** CPU.
  - Peak server RAM while learning: `1,048 MiB` → **`709 MiB`**.
  - One agent working day (2 conversations, 6 saved memories, 2 recalls): `9.4 s` → `5.3 s` (cheaper loading) → **`4.4 s`** CPU (read once + skip tool calls).
  - Long agent turn with tool calls (model loaded): `6.6 s` → **`4.0 s`** CPU, learning **`18` memories** instead of `13`.
  - `136` labelled conversations: `138 of 148` facts learned (`140` before) and **`0 of 56`** quoted sentences saved as facts (`1` before), in **`43 s`** instead of `75 s`.
  - Unseen long pasted mails and reports: **`104 of 172`** quoted sentences recognized (`48 of 172` before); documentation sentences falsely rejected as quotes dropped from `17 of 290` to **`2 of 290`**.
- **Limits:** Long reports without tool calls still take ~`14.2 s` (`14.7 s` before). Roughly two-fifths of a long pasted quote can still be taken for the speaker's own words, and roughly a quarter of own words next to a long quote can be mistaken for a quote.

---

## Updating

### Updating from `v2.2.0-alpha.4` or `v2.2.0-alpha.5`

No data migration, no re-embedding, and no new model archives are required — the SQLite schema and `models-v2.2-alpha` model files are unchanged.

1. **Back up first:** Run `agent-memoryd maintain backup --all` (or take a cold archive after stopping the daemon).
2. **Download and verify** the new `agent-memory` and `agent-memoryd` tarballs against `SHA256SUMS` into a versioned directory beside your current binaries.
3. **Stop `agent-memoryd`**, switch the binary path, and start the new daemon on the same `<data_root>`.
4. **Check your config if you rely on strict CLI recall latency:** `recall.deadline_ms` now defaults to `250` (was `80`). Set `deadline_ms = 80` under `[recall]` if you want the earlier behavior.
5. **Verify:** Check the startup log, run `agent-memoryd model list`, and test `agent-memory recall`.

**Going back (rollback):** Stop `agent-memoryd`, switch back to the previous binary, and start. Existing banks keep their stored embedding code centre and roll back with zero re-encoding. Note that a *brand-new* bank created on v1 uses the new Wikinews embedding centre; rolling that new bank back to `v2.2.0-alpha.5` or earlier will re-encode it into the older binary's centre.

### Updating from `v2.2.0-alpha.3` or earlier, or `v2.1.0-alpha.8`

Follow [Section 5 of the deployment guide](deployment-guide.md#5-updating-and-going-back-rollback):

- On `v2.1.0-alpha.8`, send a second `SIGTERM` after 6 seconds if the daemon is mid-distillation.
- Install `verifier-v5-multilingual` (and optionally `verifier-deep-v1`) from `models-v2.2-alpha`, remove any `recall.verifier_model_dir` pointing at an older verifier and any `recall.rerank*` settings, restart, and run `agent-memoryd model gc`.
- On servers upgraded from `v2.1.0-alpha.8` or earlier, run `agent-memoryd maintain requeue --all` to recover long turns that previously failed, and consider `agent-memoryd maintain relearn --dry-run` (followed by `maintain relearn`) to clean up curator-fabricated notes.

---

## Current limitations (what it still can't do)

- **Repeated, indirect, and temporary fact changes:** In the simulated year, `49 of 114` changed facts still keep an older value as current (down from `73`, and `214 of 264` after three years before the later-wins rule). Facts told indirectly in other words or changes that hold only for a while remain open, and a task moving to another person is closed less often (`21 of 112` multilingual, `39 of 112` English).
- **Unanswerable questions and declined preferences:** With `verifier-v5-multilingual` + `verifier-deep-v1`, `33` and `12` of `128` unanswerable questions still get an answer on the fourth and fifth blind sets, and `25` and `17` of `208` known ones are declined (including known preferences). In the multi-year test, `24 of 60` never-told questions still return memories.
- **Remaining false links and clutter over years:** False links between similar facts about different people are much lower (`3` in new multi-person banks, down from `11`), but duplicate current memories and conflict pairs still accumulate over three years in the benchmark.
- **Permanent delete (`forget --purge`):** Deletes whole sentences; reworded matching can miss paraphrases or remove a neighboring fact — always check `--dry-run` (or the first MCP call) and re-save any unrelated fact if needed. Does not search notes, reminders, identity, entity names, exports, backups, or harness logs. Sentences over 400 characters match exact words only; deleting a single conversation by `e-` ref is not supported yet; facts stated again more than an hour later are learned again.
- **Speaker attribution:** Requires the host to send speaker `author` metadata (Claude Code and Codex hooks do not name speakers). Memories learned before this release have no speaker. Two people with the same name merge unless an admin sends identities. A shared fact told by one named speaker and corrected by another is still flagged as a conflict rather than closed.
- **High-concurrency and long-report costs:** `8` non-stop clients on `1M` memories saturate 4 CPU cores (`40 of 95` answers unchecked at the `250 ms` default deadline). Long reports without tool calls still take ~`14 s` CPU to distill, and roughly two-fifths of a long pasted quote can still be learned as the speaker's own words.
- **Not built yet:** Postgres storage backend (SQLite only), a general HTTP/JSON API for all operations (AMP v1 protobuf, MCP, and opt-in Memory Explorer HTTP only), and self-forming agent identity from reflections.
