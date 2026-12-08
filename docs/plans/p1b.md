# P1b implementation plan: appraisal, decay, capture, forgetting people, identity admin

Status: **features complete** (round 21, 2026-12-08): every package but B9's bench runs is merged
into `main`, and the closeout is merged (round 22, `14fb077`); **B9's runs are in flight** on a quiet
VM; A1b-5's **block-level test is blocked** until the reference runner (D2). Planned in round 17;
round 18: the Secret Service keystore is dropped, so B8 and A1b-6 are withdrawn and D7 is resolved.
Built by Sonnet builders in separate git worktrees, three tracks (§5); reviewed and merged by the
coordinator. **No paid LLM runs**.

| Package | State (round 21) |
| --- | --- |
| B1 fixtures for the P1b subsets | Merged with each track's packages; the trace schema gained `expect_appraisal` and the `etag_same_as` / `etag_differs_from` matchers only (identity through `op` steps, FP-1 as a test; round 22) |
| B2 mention spotting and appraisal | Merged (`f5ad319`; the first-success row at `57f3207`; weak seeds, round 19's F8, with it) |
| B3 activation, decay, tiers, read side effects | Merged (`f5ad319`) |
| B4 capture, harness hooks, `setup --harness` | Merged (`67fd3bd`); captured authors in the closeout (`231e83f`) |
| B5 rules by key, entity links | Merged (`ca9ab32`) |
| B6 identity admin, the self-model, `about` relationship and appraisal | Merged (`ff44db9`) |
| B7 forgetting a person | Merged (`fd4ae1e`) |
| B8 | Withdrawn (round 18) |
| B9 fleet, capacity, block-level power loss | Harness merged (`fa328f6`); runs in flight; block-level blocked (D2) |
| B10 recalibration with `R` and `I` | Merged (`fb4d432`, `efb3dd1`): the defaults stay ([evaluation §6.2](../agent-memory-evaluation.md#62-longmemeval-s-through-the-engine-e2)) |
| B11 episodes and RELATIONSHIP lines in recall | Merged (`d653264`, `df3ba56`) |
| Round 19's F2: the configuration file | Merged (`bbc702f`) |
| Closeout | Merged (round 22, `14fb077`): export of the P1b tables, `status.side_effects_dropped`, captured authors, `reflect` record mode, the S3 P1b trace, the LazyFS lock |

What the builders found and the specs now say is in
[REVIEW round 21](../REVIEW.md#round-21-2026-12-08-specs-in-line-with-p1b-as-built); the closeout is
[round 22](../REVIEW.md#round-22-2026-12-08-p1b-closeout).

## 1. Goal and exit

P1b completes the MVP (E0 + E1 + E2 + P0 + P1a + P1b): memories get salience and emotions from
objective outcomes and people's feedback, fade and come back by use, are captured around the agent
by hosts and harness hooks, and a person can be forgotten everywhere without losing what was
learned; the admin edits and reverts the agent's identity with full lineage. Scope and acceptance as
in [plan §4](../agent-memory-implementation-plan.md#4-phases), amended through round 17 (encode's
mention spotting and novelty, V19, `setup --harness` and I-15 added; round 18: no Secret Service).

| Id | Exit criterion | Work packages |
| --- | --- | --- |
| A1b-1 | S6 gates: salience ordering τ ≥ 0.8, inflation delta ≤ 0.05, valence symmetry gap ≤ 0.02, external-only `S ≤ 0.4`, hook factor between self-report and system | B2, B4 |
| A1b-2 | S8 P1b subset: retention curves within ±10 %; shown-not-used does not strengthen; S3 with `R` and `I` ≥ without − 1 point | B3, B10 |
| A1b-3 | S7 P1b subset (capture, read side effects under load); S10 P1b subset (hook capture trust); I-15 | B3, B4 |
| A1b-4 | I-11, I-12's outbox half (events in order for every write and status transition; the stream and resume are P3b's A3-2), I-17; FP-1 to FP-10; S9 P1b subset (admin edits, lineage, change feed, revert) | B5, B6, B7 |
| A1b-5 | Fleet bench of 2,000 agents within budgets, warm and cold opens separately; ≥ 2,000 acks/s for one agent with rate limits raised, ≥ 10,000/s across 100 agents with one writer each; the block-level power-loss test (`dm-log-writes`) | B9 |
| ~~A1b-6~~ | Withdrawn (round 18): the Secret Service keystore is dropped; on Linux the `0600` key file is the device keystore (AM-ADR-77) | - |
| Also | S2 P1b (rules by key, contradicting rules), S5 P1b (by salience and emotion), S11 P1b (two people with one name, relationship and appraisal sections, forgetting a person); recall's episode generator and RELATIONSHIP lines | B5, B2, B6, B7, B11 |

## 2. As-built baseline

| Area | Exists | P1b adds |
| --- | --- | --- |
| Appraisal | The `signals` and `self_report_stats` tables (schema v1); `WriteTxn::put_signals`; `remember` writes a `self_report` signal from `outcome`, `felt` and `intensity` (`write/intake.rs`); the appraise stage only advances (`pipeline/appraise.rs`) | The ten channels, salience, valence, surprise, emotion labels, calibration, tagging, re-appraisal |
| Mentions | The link stage resolves `about`, triples and extracted entities and writes spans (`pipeline/link.rs`, `text/spans.rs`); recall spots entities in queries | Spotting in the gist and detail at encode with the entity dictionary, and the novelty signal |
| Extraction (I2, pulled from P2) | Episodes, the worker protocol, the validator for episodes (V1-V8, V10-V16; V9 is the link stage's; V17 and V18 wait for projections and reflection), apply with `memory_evidence`, entities and claims from conversations | V19 (privacy epoch), which person forgetting needs now |
| Activation and tiers | `consolidate` sets `hot` (`pipeline/consolidate.rs`); the activation columns (`act_events`, `act_old_n`, `decay`, `tier_check_at`) and `mem_tier_check` exist in schema v1; the code flags mirror tier (round 14 trigger) | Use events, base-level activation, the decay sweep, tiers, detail archiving, factor `R`, read side effects |
| Capture | Episode events (`write/capture.rs`); outcome, feedback and observation events and `--hook` answer `unsupported` | Those events with their signals; the harness adapters; `setup --harness` |
| Rules | `rule add`, `rule retract`, `rule list`; `rule retract --key` across agents answers `unsupported` (`write/rules.rs`); `rule_index` exists in registry v1 | `rule apply`, `rule retract --key`, contradicting-rule warnings |
| Entities | Nodes, aliases, identities (`node_identities`), `node_by_identity`; `identity_index` in registry v1 | `entity link`; identity index maintenance |
| Forgetting | `forget` by refs, purge, agent-wide; `forget --person` answers `unsupported` (`write/forget.rs`); `forget_log` and `store_meta` exist | Pseudonymisation |
| Identity | `core_memories`, `identity_log`, `identity_lineage`, `entity_stats` exist in schema v1; nothing writes them | Admin edits and reverts, the change feed, the self-model in `context`, relationship and appraisal sections of `about` |
| Recall | Generators `L`, `V`, `G`; factors `T`, `C`, `S`, `B`; I1's `RecallTuning`; I3's facts generator (in progress); calibrated fusion defaults (round 16); `about` already has its episodes section | Factors `R` and `I`; the recalibration; the episode generator `E` and RELATIONSHIP lines (`read/recall/mod.rs` defers them to P1b) |
| Keystores (P1a) | The `0600` file (the Linux keystore) and the `@u` keyring cache (a cache, not a keystore) | Nothing (round 18: no Secret Service; TPM is P2) |

## 3. Work packages, in dependency order

Sizes in builder-days, tests included.

### B1. Fixtures for the P1b subsets (3 days, split across the tracks)

- **Scope**: one file per suite with `phase: "P1b"` in its header, as the P1a files do:
  `s06_appraisal_p1b`, `s08_decay_p1b` (twelve months on the virtual clock: memories of each
  salience band used once, monthly, shown but never used; cold memories found by strong cues; detail
  archiving), `s09_identity_p1b` (admin edits and reverts, lineage, change feed, the self-model in
  `context`), `s02_rules_p1b` (rules by key, contradicting rules), `s03_retrieval_p1b` (with `R` and
  `I`, generated by `gen_s03_retrieval.py`), `s05_structured_p1b` (by salience and emotion),
  `s07_live_pipeline_p1b` (capture, side effects under load), `s10_boundaries_p1b` (hook capture
  trust) and `s11_entities_p1b` (forgetting a person, relationship and appraisal sections; the 12
  steps marked `phase: P1b` in `s11_entities_p1a` stay there and start running). Trace schema
  additions in `trace.schema.json` and the validator: `expect_appraisal` (`S`, `v`, `s` with
  tolerances, labels exact), `expect_identity` (the self-model etag, lineage roles, change-feed
  rows) and `expect_residue` (FP-1's scan for erased forms); `step_op`, `advance` and
  `step_expect_tier` cover the rest. Each track writes its suites before its code (§5). As built
  (round 22): only `expect_appraisal` and the etag matchers became schema keys; identity is checked by
  `op` steps and FP-1 by `b7.rs`, since evaluation §4 defines no `expect_identity` or
  `expect_residue`.
- **Spec**: [evaluation §4](../agent-memory-evaluation.md#4-deterministic-quality-suites), [§4.1](../agent-memory-evaluation.md#41-suite-subsets-by-phase), [§2](../agent-memory-evaluation.md#2-harness).
- **Code**: `crates/agent-memory-testkit/fixtures/` (traces, generators, `trace.schema.json`,
  `tools/validate.py`, the README's step table); the bench's trace runner for the new expectations.
- **Tests**: the validator green on every file; the P1a harness still skips every P1b step.
- **Risks**: fixtures written to the code instead of the spec (write them first, from the spec).
- **Free verification**: `validate.py` against the IDL and the specs; no engine needed.

### B2. Mention spotting and appraisal (4 days)

- **Scope**: encode spots mentions in the gist and the first 4 KiB of the detail with the entity
  dictionary and computes novelty (1 − max cosine to current memories, lexical overlap without
  vectors); the appraise stage gathers signals for the ten channels (feedback, outcome, stakes,
  surprise, tag, goal, repetition, social, novelty, self-report) with the source factors `τ`
  (admin, system, person 1.0; hook, agent 0.7; external 0.3), combines them by noisy-OR, applies the
  caps (≤ 0.55 when only self-report, novelty, repetition and goal are non-zero; ≤ 0.4 for
  external-only evidence), computes valence and surprise, derives the emotion
  labels; self-report calibration per agent and dimension (Welford statistics, the 20-report blend,
  a model label only when an admin client asserts it); behavioural tagging (`S ≥ 0.6` tags the same
  trajectory's memories within 30 minutes before and 10 after); re-appraisal on late outcomes (the
  signal log stays append-only; job kind 5 `reappraise`); `appraised` events with the appraisal;
  `list` with `min_salience`, `emotion`, `group_by emotion` and `order: salience` (each answers
  `unsupported` today, `read/list.rs`); factor `I` in recall; a background `reappraise` backfill
  for stores written before P1b (decision D6).
- **Spec**: [model §4](../agent-memory-model.md#4-appraisal-and-salience) (§4.2-§4.6), [ingestion §6](../agent-memory-ingestion.md#6-stage-processors), [recall §3.2](../agent-memory-recall.md#32-fusion-and-multipliers), [interfaces §8.11](../agent-memory-interfaces.md#811-get-and-list).
- **Code**: `agent-memory-core/src/pipeline/appraise.rs` (new `appraisal/` module: channels,
  combine, calibration, labels), `pipeline/encode.rs` (spotting, novelty), `read/list.rs`,
  `read/recall/rank.rs` (`I`); both stores (`signals.rs`).
- **Ports** (round 17, storage §5): `ReadTxn::signals_of`, `ReadTxn::self_report_stats`,
  `WriteTxn::put_self_report_stats`; `ReadTxn::alias_delta(&self, since: Option<Revision>) -> Result<AliasDelta, StoreError>`
  for the entity dictionary (storage §5). **IDL**: none. As built (round 21): no dictionary and no
  `alias_delta` (spotting runs indexed lookups, AM-ADR-89); `meta_value` and `set_meta_value` hold
  the backfill's cursor.
- **Tests**: unit tests of every channel and the worked examples of model §4.4; S6 (with B4 for
  outcomes and feedback); S5 P1b; conformance for signals.
- **Risks**: salience inflation through computed channels (the caps and the `τ` of the memory's own
  trust are test cases).
- **Free verification**: in process on both backends; novelty with the local embedder.

### B3. Activation, decay and tiers; read side effects (4 days)

- **Scope**: use events (creation 1.0, re-encounter 1.0, used 1.0, opened 0.5, shown 0, replay 0)
  kept as the last 8 exactly with Petrov's fold for older ones; base-level activation with
  salience-modulated decay; `tier_check_at` solved at each change; the decay sweep (job kind 9,
  `JobKind::Decay`) in
  sleep-cycle slots, moving `hot`, `warm`, `cold` with the pinned exceptions (rules, core memories,
  current time-bounded memories, open watchpoints), `tier_changed` events; detail archiving by
  salience (`archive_at`); factor `R` in recall; cold memories out of the hot vector index (flags)
  and back with `--deep` or `include_cold`; read side effects (exposures, use events, `recalled`
  events) as fire-and-forget lane writes, coalesced, dropped and counted under back-pressure;
  `feedback` (a use event for helpful refs) and `reflect` in record mode as use events.
- **Spec**: [model §6](../agent-memory-model.md#6-forgetting-as-accessibility), [ingestion §3.8](../agent-memory-ingestion.md#38-side-effects-of-reads), [§12](../agent-memory-ingestion.md#12-maintenance-and-sleep-cycles), [interfaces §8.5](../agent-memory-interfaces.md#85-reflect), [§8.14](../agent-memory-interfaces.md#814-trajectory-resolve-and-feedback), [recall §3.2](../agent-memory-recall.md#32-fusion-and-multipliers).
- **Code**: `agent-memory-core/src/pipeline/consolidate.rs` and new `pipeline/decay.rs`, new
  `model/activation.rs`, `read/recall/rank.rs` (`R`), `runtime/lanes.rs` (side-effect priority),
  `write/feedback.rs`, `write/reflect.rs`; both stores.
- **Ports**: `ReadTxn::tier_due` (round 17), `WriteTxn::log_exposures(&mut self, scope: &ExposureScope, rows: &[(MemRid, u32)], now: Millis)`
  (storage §5); `MemoryChange` gains the activation fields. **IDL**: none.
- **Tests**: S8 P1b (retention curves within ±10 %; shown-not-used never strengthens); S7 P1b's side
  effects under load; I-15 (side effects never add to read latency, never in `ops_log` or replays).
- **Risks**: activation computed on every read (computed in the core on the candidates only).
- **Free verification**: S8's twelve months run on the virtual clock in seconds.

### B4. Capture beyond episodes; harness hooks; `setup --harness` (3 days)

- **Scope**: `capture` of `outcome`, `feedback` and `observation` events as event memories with
  their signals (host capture at the trust the admin client asserts); the hook path: the light CLI
  forwards `agent-memory capture --hook <harness>` payloads, the server's versioned adapters
  (`claude-code/1`: `PostToolUse` on `Bash` for configured test and build commands → outcome from
  the exit status; `Stop` or `SessionEnd` → the turn as an episode from `transcript_path`, read
  directly on the same machine as the same user, else `need_file`; `codex/1`: `notify` →
  `agent-turn-complete` episode), hook trust (`agent`, source kind `hook`, `τ` 0.7, never `system`
  evidence for identity), unknown payloads refused; `agent-memoryd setup --harness
  claude-code|codex` installing the hooks after showing the change and checking the harness version.
- **Spec**: [interfaces §8.12](../agent-memory-interfaces.md#812-capture), [model §4.2](../agent-memory-model.md#42-channels-and-sources), [server and CLI §8](../agent-memory-server-and-cli.md#8-zero-setup-story-standalone), [ingestion §4](../agent-memory-ingestion.md#4-capture-and-episodes).
- **Code**: `agent-memory-core/src/write/capture.rs`; `agent-memory-server` (new `hooks/` with the
  adapters, `setup.rs`); `agent-memory-cli` (`capture --hook`).
- **Ports / IDL**: none (`HookPayload`, `need_file` exist).
- **Tests**: S7 P1b capture; S10 P1b hook capture trust; payload golden files per adapter version;
  a refused unknown payload.
- **Risks**: harness payload formats change (versioned adapters; the setup checks the version).
- **Free verification**: golden payloads written from the harnesses' documented hook formats; one
  end-to-end check on a developer machine during dogfooding, in normal use.

### B5. Rules by key and entity links (2.5 days)

- **Scope**: `rule apply` (≤ 1,000 agents, each through its lane, upsert by key: supersede on
  change), `rule retract --key` (with `agents` or `all_holding`), `rule_index` kept in the registry;
  two contradicting rules both delivered with `rule_contradiction`; `entity link` (create or update a
  person or agent node with an external identity in one store) and `identity_index` kept in the
  registry, so captured authors resolve (intake's identity lookup in `write/intake.rs` answers
  `not_found` for an identity no node holds, FX-28; it then finds the linked node).
- **Spec**: [interfaces §8.9](../agent-memory-interfaces.md#89-rules), [§8.16](../agent-memory-interfaces.md#816-admin-management-api), [storage §12.3](../agent-memory-storage.md#123-cross-agent-operations), [ingestion §11](../agent-memory-ingestion.md#11-entity-resolution).
- **Code**: `agent-memory-core/src/write/rules.rs`, new `write/entities.rs`; the registry in both stores.
- **Ports**: `Registry::stores_with_rule`, `Registry::stores_knowing` and their `RegistryChange`
  variants; `WriteTxn::put_identities`, `WriteTxn::put_aliases` (storage §5). **IDL**: none.
- **Tests**: I-11; S2 P1b; S11's "two people with one name" steps (the 12 later-phase steps of the
  P1a trace become runnable).
- **Free verification**: in process; I-11 on 100 local stores.

### B6. Identity admin and the self-model; `about` relationship and appraisal (4 days)

- **Scope**: core memories created, re-worded or removed by `identity edit` (the admin's statement
  stored as an `admin`-trust memory about `self`, in the lineage with role `edit`), `identity revert`
  restoring the exact earlier self-model (same etag), `identity show|explain|changes` (the change
  feed, newest first, with lineage summaries and actors; an agent sees its own), `identity_log` and
  `identity_lineage` rows, `core_*` events; the SELF section of `context` (fenced, ≤ 1,200 tokens,
  rules first, a core memory contradicting a rule suppressed with a warning); relationship core
  memories, `entity_stats` and the `about` relationship and appraisal sections. Emergent formation
  stays in P3b.
- **Spec**: [model §8](../agent-memory-model.md#8-identity-and-core-memories), [§8.5](../agent-memory-model.md#85-admin-view-edits-reverts-and-the-change-feed), [interfaces §8.15](../agent-memory-interfaces.md#815-identity-and-review), [recall §5](../agent-memory-recall.md#5-about-an-entity), [§9](../agent-memory-recall.md#9-context-and-identity-delivery).
- **Code**: new `agent-memory-core/src/identity/` (edit, revert, self-model render, lineage),
  `read/context.rs`, `read/about.rs`; both stores.
- **Ports**: `ReadTxn::core_memories`, `ReadTxn::relationship`, `ReadTxn::identity_lineage`,
  `ReadTxn::entity_stats`, `WriteTxn::put_core`, `WriteTxn::log_identity`,
  `WriteTxn::put_entity_stats` (storage §5). **IDL**: none.
- **Tests**: S9 P1b; S11 P1b relationship and appraisal sections; I-10 (`context` byte-identical
  with SELF); I-12's outbox half for the `core_*` events.
- **Free verification**: in process on both backends.

### B7. Forgetting a person (5 days)

- **Scope**: `forget --person` in one store or fanned out by identity through `identity_index`;
  the resumable `forget_person` job (kind 14, `JobKind::ForgetPerson`) with its ten steps: resolve, collect surface forms in
  memory only, allocate the placeholder (`Person A (forgotten)`, `forgotten_seq`), bump
  `privacy_epoch`, re-point in batches of 500, rewrite texts through spans from the end, the residual
  pass, re-embed and re-index, erase the node and its `identity_index` rows, the late-writes pass,
  physical erasure (`secure_delete`, FTS optimize, `VACUUM`, WAL truncate, older backups deleted),
  caches cleared, `forget_log` completed, `person_forgotten`; V19 in the extraction submit path;
  `dry_run` counts.
- **Spec**: [ingestion §14.1](../agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation), [§10](../agent-memory-ingestion.md#10-validator-the-write-choke-point-for-model-output) (V19), [interfaces §8.6](../agent-memory-interfaces.md#86-forget).
- **Code**: new `agent-memory-core/src/forget_person/`, `write/forget.rs`, `ingest/validate.rs`
  (V19); both stores (`rewrite.rs`, `erase.rs`); the registry.
- **Ports**: `ReadTxn::texts_containing`, `WriteTxn::rewrite_texts`, `WriteTxn::repoint_node`,
  `WriteTxn::erase_node`, `WriteTxn::log_forget`, `Store::secure_cleanup` (storage §5), and a
  `RegistryChange` that removes a store's `identity_index` rows. **IDL**: none.
- **Tests**: FP-1 to FP-10 (FP-1 scans the store file, WAL, index pages, the registry and logs for
  every erased form; FP-10 kills the job at each step and compares with an uninterrupted run); I-17;
  S11 P1b's forgetting steps.
- **Risks**: a surface form missed by spans (the residual pass and FP-1's byte scan catch it).
- **Free verification**: local; FP-1 is a byte scan of the files the test produced.

### B8. Withdrawn (round 18)

The Secret Service keystore is dropped by the owner (AM-ADR-77, decision D7): on Linux the `0600` key
file is the device keystore, the `@u` keyring stays a token cache, and TPM stays in P2. No D-Bus
client is built. The id stays unused so that B9 to B11 keep their meaning.

### B9. Fleet bench, engine capacity and the block-level power-loss test (2.5 days)

- **Scope**: the fleet bench (2,000 stores of 10k memories, 256 open, Zipf 0.8 / 1.0 / 1.2, warm and
  cold opens measured separately); engine capacity (one agent ≥ 2,000 acks/s with rate limits raised;
  100 agents ≥ 10,000/s with one writer each); the `dm-log-writes` block-level metadata test.
- **Spec**: [evaluation §5](../agent-memory-evaluation.md#5-performance-benchmarks), [storage §7.2](../agent-memory-storage.md#72-store-manager-open-handles-pools-idle-close), [§7.3](../agent-memory-storage.md#73-writer-lanes-batching-and-group-commit).
- **Code**: `apps/agent-memory-bench` (`bench fleet`, `bench capacity`), `agent-memory-testkit`
  (the block-level harness).
- **Free verification**: needs the reference runner (P1a's D2); the fleet needs about 30 GB of disk.

### B10. Fusion recalibration with `R` and `I` (1 day)

- **Scope**: rerun [evaluation §4.2](../agent-memory-evaluation.md#42-calibrating-fusion-weights)'s
  grid with the factors on: LongMemEval-S retrieval through the engine (cached embeddings and I2's
  recorded extraction: no API calls), the S3 trace and S8's queries; the defaults change only if the
  confirming half improves and every S3 gate holds; record the result in evaluation §6.2.
- **Tests**: A1b-2's "S3 with `R` and `I` ≥ without − 1 point".
- **Risks**: LongMemEval has no use events, so `R` is flat there and only S8 exercises it (record
  that the evidence for `R` is fixture-only).
- **Free verification**: the whole package is free by design (D8 covers the paid QA check).

### B11. Episodes and relationship lines in recall (1.5 days)

- **Scope**: the episode generator `E` (messages FTS with the query's terms, messages authored by a
  seed person or agent boosted ×1.5, 10 hits, its own budget share, not fused) and the RELATIONSHIP
  lines (at most 2, for spotted people and agents, from B6's relationship core memories) in recall's
  pipeline and rendering. The recall module defers both to P1b
  (`read/recall/mod.rs`), but no phase's scope named them until round 17.
- **Spec**: [recall §3](../agent-memory-recall.md#3-recall-pipeline), [§3.1](../agent-memory-recall.md#31-candidate-generators), [§10](../agent-memory-recall.md#10-rendering-and-budget).
- **Code**: new `agent-memory-core/src/read/recall/episodes.rs`, `read/recall/pack.rs`; both stores.
- **Ports**: `ReadTxn::lexical_episodes(&self, q: &LexQuery, authors: &[NodeRid], limit: u32)`
  (in storage §5 since round 13, not built); `ReadTxn::relationship` from B6. **IDL**: none.
- **Tests**: S3 P1b's `said` subset (a person's words found through their episode); S11 P1b's
  relationship lines; the recall budget split unchanged when `E` finds nothing.
- **Free verification**: in process; LongMemEval's turn metrics with `E` on, as a side reading.

## 4. Order and dependencies

```
B1 (per track, first)
B2 ── B3 ── B10
B2 ── B4
B5 ── B7
B2, B5 ── B6 ── B11 (its relationship half; the episode half needs nothing)
everything ── B9 (last)
```

## 5. Parallelism: worktrees and shared files

The rules of [p1a.md §5](p1a.md#5-parallelism-worktrees-and-shared-files) hold (append-only route
lines, a port block and a store module per package, migration numbers at merge). In addition:

| Shared file | Rule |
| --- | --- |
| `agent-memory-core/src/write/capture.rs` and the signal path | B4 writes `SignalWrite` rows with the channel, value, valence, source kind and trust the spec fixes; B2 owns how they combine. `SignalWrite` already exists in `storage.rs` (the `remember` self-report uses it); a field either needs is agreed before both start |
| `read/recall/rank.rs`, `read/recall/pack.rs` | B2 adds `I`, B3 adds `R`, B11 adds `E` and RELATIONSHIP: same builder (track 1) |
| `read/about.rs`, `read/context.rs` | B6 only (track 2) |

Suggested split for three Sonnet builders (two: merge tracks 2 and 3):

| Builder | Track | Packages, in order | Fixtures it writes |
| --- | --- | --- | --- |
| 1 | Ranking | B2 → B3 → B10 → B11 | S6, S8, S5 P1b, S3 P1b |
| 2 | Graph and identity | B5 → B6 → B7 | S9, S2 P1b, S11 P1b |
| 3 | Edges and fleet | B4 → B9 | S7 P1b, S10 P1b |

Sizes per track, fixtures included: about 11.5 days (track 1), 12.5 (track 2) and 6.5 (track 3), 30.5
in all (32.5 before round 18 withdrew B8), within the plan's three weeks with three builders; track
3's slack goes to B1's shared fixture work, to review and to taking B11 from track 1 if track 1
runs late (B11's episode half needs nothing; its relationship half waits for B6). Track 1's B2 and B3 and track 2's B5 touch only the engine and the
stores and can start during P1a if a fourth builder is available, after P1a's A2 (the scheduler)
has merged.

## 6. Store migrations

None expected: schema v1 already has `signals`, `self_report_stats`, the activation columns,
`exposures`, `core_memories`, `identity_log`, `identity_lineage`, `entity_stats`, `forget_log` and
the `store_meta` keys; registry v1 has `identity_index` and `rule_index`. Anything new follows the
cheap style of [storage §13](../agent-memory-storage.md#13-migrations-and-versioning).

## 7. Open owner decisions

| # | Decision | Recommendation |
| --- | --- | --- |
| D6 | **Appraisal for memories written before P1b** (dogfood stores from P0 and P1a have no salience) | Backfill automatically: a low-priority `reappraise` pass per store after the upgrade (local, free); until it finishes, those memories rank with `I` = 1. **Accepted, built in B2** (round 21): each sleep cycle, before the decay sweep; cursor `store_meta.appraisal_backfill` |
| D7 | ~~The Secret Service if one keyring fails its soak test~~ | **Resolved (round 18, owner): no Secret Service keystore.** The `0600` key file is the Linux device keystore; the `@u` keyring cache stays; TPM unchanged (P2). B8 and A1b-6 are withdrawn |
| D8 | **A QA confirmation of P1b's ranking changes** (GPT-4o reader and judge on the confirm half, about $25 as in [I2](i2-extraction.md)) | Not now (paid runs are off): calibrate on retrieval metrics only, prepare the QA batches so the run costs one command when the owner turns paid runs back on |
| (P1a D2) | ~~The reference runner~~ | **Decided (owner, 2026-12-08): no reference runner for now.** P1b exits on the shared VM's numbers, labelled provisional; the block-level `dm-log-writes` test is deferred until a machine with device-mapper exists (the harness is built, `bench blocklevel check` names what is missing). Dogfooding starts once P1b is done |
