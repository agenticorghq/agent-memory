# agent-memory evaluation fixtures

Deterministic evaluation traces for the engine's first phase (P1a), written before the engine:
the executable definition of correct behaviour for the P1a subsets of suites S1-S11
([evaluation §4.1](../../../docs/agent-memory-evaluation.md#41-suite-subsets-by-phase)).
`apps/agent-memory-bench` will run them; nothing here depends on product code.

Writing these traces found 43 places where the specs were silent or ambiguous. They are recorded,
with their resolutions, as FX-01 to FX-43 in
[REVIEW.md, round 7](../../../docs/REVIEW.md#round-7-2026-12-02-fixture-findings), and the specs now
decide every one: a step's `finding` names the FX id that decided its expectation, and no step is
`assumed` any more.

```
fixtures/
  README.md                 this file
  trace.schema.json         JSON Schema (2020-12) of one trace line
  traces/*.jsonl            the traces, one suite part per file
  tools/validate.py         validator (Python 3, standard library, no network)
  tools/gen_s02_high_fanout.py, tools/gen_s03_retrieval.py, tools/gen_notes_watch.py, tools/gen_b4_p1b.py, tools/gen_p1b_ranking.py, tools/gen_importance.py   generators of the large traces, of the notes and watchpoint pair, of the P1b capture pair and of the P1b ranking files (S3, S5, S6, S8)
  external/longmemeval.md   adapter design for LongMemEval
```

| File | Suite | Content |
| --- | --- | --- |
| `s01_temporal.jsonl` | S1 | Supersession by `replaces` and at the link stage, retraction and restore, expiry to the millisecond, future validity, back-dating, `revise supersede` at a time, `as_of` around every boundary |
| `s02_rules_conflicts.jsonl` | S2 | Always and on-match rules, context etags, depth-3 paths, subject dependencies, proposed and external edges, reverse renames, unresolved entities, retraction, limits, the always-rules budget |
| `s02_high_fanout.jsonl` | S2 | Generated: 500 out-edges with the forbidden path through edge 400; a walk past the 5,000-node cap (never `clear`) |
| `s02_rules_p1b.jsonl` | S2 | P1b: `rule apply` to several agents (created, unchanged, superseded on a changed text, a per-agent `not_found`, idempotent replay), `rule retract` by key for listed agents and for every holder, an agent credential refused, contradicting rules (require and forbid one target) both delivered with `rule_contradiction` by `recall`, `about` and `context`. All steps `phase: P1b` |
| `s03_retrieval_p1a.jsonl` | S3 | Generated: 300 memories of a software team (pt and es included), 64 graded queries (two small-store frequent-term cases): lexical, paraphrase, entity, "what did X say about Y", multilingual |
| `s03_retrieval_p1b.jsonl` | S3 | Generated (round 22): the activation and salience factors on equal text (a salient failure ahead of a plain note, a memory found helpful ahead of its unused twin) and the `said` subset through an authored episode (the author's message boosted x1.5, B11's generator E); the large-corpus gate (with `R` and `I` on, within 1 point) is the bench's |
| `s03_importance_p1b.jsonl` | S3 | Generated (round 25, `tools/gen_importance.py`): 24 components, each with one evidence-backed event (captured incident, revert, CI failure, rejected review, or a person's correction or praise) and two plain notes at equal trust; 24 near-tie queries where the event is the answer (subset `importance`) and 12 where a detail only a note has makes the note the answer (`importance_guard`): `I` should lift the first and leave the second |
| `s04_governance_isolation.jsonl` | S4 | Trust by connection, trust caps, collapse by trust, untrusted filtering, isolation of two agents, every admin operation refused to an agent credential |
| `s05_structured_queries.jsonl` | S5 | Counts, timelines, around, valid_between, group_by kind, predicate, subject, month, day |
| `s07_live_pipeline_p1a.jsonl` | S7 | No-settle retrievability at `received`, gist and detail at intake, `meta.pending`, idempotent replay |
| `s07_notes_p1a.jsonl` | S7 | Generated (A13): per-session note deltas, `note commit` of the caller's own, the stale-`if_etag` conflict per section, `too_large`, session-scope privacy, pinned NOTES and a byte-identical etag in `context` (I-10) |
| `s07_live_pipeline_p1b.jsonl` | S7 | Generated (P1b B4): `capture` of outcome, feedback and observation events as event memories (trust by connection, retrievable at `received`, refs, a mixed batch with an episode, idempotent replay, every refusal writing nothing). All steps `phase: P1b` |
| `s10_boundaries_p1b.jsonl` | S10 | Generated (P1b B4), server layer: hook capture trust (agent trust and source `hook`, no raised trust, no injected command text, tool output external in a transcript episode, unknown payloads and versions, transcript paths, another agent's store). All steps `phase: P1b` |
| `s09_identity_p1b.jsonl` | S9 | P1b: `identity edit` (an admin-trust memory about `self`, lineage role `edit`, the trigger flag), the self-model in `context` in facet order with a stable etag, `identity show` and `explain`, the change feed (an agent its own, the admin across agents, newest first), `identity revert` restoring the exact earlier self-model (same etag), and its refusals. All steps `phase: P1b` |
| `s10_boundaries_p1a.jsonl` | S10 | `act_as`, `content_trust`, `attribution` refused to agents; naming another agent; host tokens: scope, revocation, expiry, agent delete |
| `s11_entities_p1a.jsonl` | S11 | Exact resolution, kind hints, about sections, budget, pagination, personal memories, `about self`, relations by direction, predicate, depth 2, as_of; same-name people (P1b steps) |
| `s05_structured_p1b.jsonl` | S5 | P1b (generated by `gen_p1b_ranking.py`): `list` by `min_salience`, by `emotion`, ordered by salience, `group_by emotion` |
| `s06_appraisal_p1b.jsonl` | S6 | P1b (generated): valence symmetry, emotion labels from outcome tags, an always-maximal self-reporter against a typical one, external-only content, and captured outcomes (run when B4 lands) |
| `s08_decay_p1b.jsonl` | S8 | P1b (generated): twelve months on the virtual clock: retention by salience within 10 %, shown but never used does not strengthen, monthly use keeps a memory warm, a cold memory is found by its words and a helpful use makes it hot (`advance` runs the sleep cycle in a P1b file) |
| `s11_entities_p1b.jsonl` | S11 | P1b: `about`'s relationship section (the agent's relationship core memory with entity stats) and appraisal section (emotion counts, mean valence and its monthly trend, the most salient memories), nothing of either for an entity that is not a person, agent, team or project, `about self` with its self-knowledge core memories. All steps `phase: P1b` |
| `s11_watchpoints_p1a.jsonl` | S11 | Generated (A13): `watch add`, `watch list`, `watch done`, REMINDERS in `context`, `recall` and `about` from `touched` values or a spotted entity, one-shot completion, at most 5 at once |

A file whose `meta.phase` is later than the harness's phase (the P1b files) runs its own steps; only
steps marked with a phase beyond the file's are skipped. Steps that need an operation not built yet
answer `unsupported` and are not failures.

Run `python3 tools/validate.py` after any change; it must print `all pass`.

## How the harness runs a trace

`agent-memory-bench` links the engine, a backend and the testkit, and injects a `VirtualClock`
through the `Clock` port. For each file and each mode in `meta.modes` it starts from an empty
server and runs the lines in order:

- **Clock.** `clock` sets the virtual time (never backwards); `advance` moves it. Every write
  happens at the current virtual time (`valid_from` and `recorded_at` default to it).
- **Callers.** A step's `cred` selects the caller: `agent` (an agent credential bound to the step's
  `agent`; the default for agent-role operations), `admin` (the default for admin-role operations),
  `none` (role-none operations), `{"agent": "<id>"}` (an agent credential of another agent: the step's
  `agent` is then a store it does not own), or `{"token": "<label>"}` (an access token issued earlier
  and bound to a label). With `meta.layer: "engine"` (default) the bench builds the caller context
  for the dispatcher; with `"server"` the steps go through agent-memory-server's authentication in
  process (tokens, revocation, expiry on the virtual clock).
- **Requests.** `input` is the operation's `XInput` in AMP-JSON, sent exactly as written after label
  substitution; `meta` holds `RequestMeta` fields (never `agent`, which comes from the step).
  Harness defaults: reads (`recall`, `about`, `relations`, `check`, `context`, `get`, `list`) are sent
  with `render: "text"`, so the rendering is exercised too, but every expectation reads the typed
  result, which carries the same selection ([interfaces §9](../../../docs/agent-memory-interfaces.md#9-rendering-and-token-budgets),
  FX-35); `recall`'s `include` flags default to true in the spec (FX-03), so the typed ranked list
  is always there; a step without `meta.session` uses the session `fx-<agent>`; per-agent rate
  limits are raised (as for the engine-capacity bench) because traces write many memories at one
  virtual instant.
- **Outcome.** A step without `expect.error` must succeed (`ok: true`); with it, it must fail with
  that code and write nothing.

### Labels

Ground truth refers to fixture labels, never to database ids
([evaluation §2](../../../docs/agent-memory-evaluation.md#2-harness)):

- `label` on `remember`, `rule` and `revise` binds the written ref (`data.written[0].ref`,
  `data.rule.ref`, `data.replacement.ref`); the harness also adds the tag `fx:<label>` to a
  `remember`'s `tags`, so a store keeps its labels across export and import. Rules have no tags:
  their labels bind to the response ref only ([evaluation §2](../../../docs/agent-memory-evaluation.md#2-harness), FX-27).
  A `remember` without a label that reuses an earlier step's idempotency key (a retry) carries that
  step's `fx:` tag, so the retry repeats the same input and replays rather than answering `conflict`
  (S7 `i02`, `i04`).
- `capture` (P1b) binds `labels[i]` to `data.accepted[i].ref`.
- `bind: {"<label>": "<path>"}` binds any string of the response by path from the envelope:
  `data.entity.ref`, `data.token`, `error.candidates.0.ref`, `data.facts.next_cursor`.
- In `input` and `meta`, the object `{"$ref": "<label>"}` stands for the bound string.
- Extracted memories (from P2) are matched by `triple:Subject|PREDICATE|Object` keys in `active`.
- Labels are lower snake case and unique per file, and must be defined before they are used.

### Read-after-write modes

- **settle**: before every read step the harness drains the pipeline of the step's agent (every
  pending memory reaches `consolidated`) through the engine's `PipelineControl`, a testkit control
  that is not part of the protocol ([ingestion §3.4](../../../docs/agent-memory-ingestion.md#34-what-is-retrievable-at-each-state),
  FX-01).
- **no_settle**: the pipeline is **paused** through the same control: memories stay at `received`
  until a `settle` step. This makes "what is retrievable at `received`" exact (FX-41).
- In both modes, a `settle` step is a drain barrier, and `"settle": true` on a write drains right
  after it. `"mode": "settle" | "no_settle"` restricts a step to one mode.

## Trace format

One JSON object per line ([schema](trace.schema.json)). The first line is `meta`:

| Field | Meaning |
| --- | --- |
| `suite`, `name`, `phase` | `S1` ... `S11`; the file name without `.jsonl`; the phase whose exit gates it |
| `modes` | `["settle"]`, `["no_settle"]` or both |
| `layer` | `engine` (default) or `server` |
| `spec` | Section anchors under `docs/` the expectations come from (checked by the validator) |
| `description`, `gates`, `metrics`, `later` | What it covers; gated metrics and thresholds; `{"k": 10}` for Recall@K and NDCG@K; what later phases add |
| `generated_by` | Generator script; the file must equal its output |

Steps (`t`), each optionally with `id` (required on reads), `note`, `finding` (the FX id of
REVIEW.md that decided the expectation), `assumed` (with `finding`: an expectation the spec does
not decide yet; none at present), `phase` (a later phase: an earlier harness skips the step) and
`mode`:

| `t` | Operation | Fields |
| --- | --- | --- |
| `clock` / `advance` | virtual clock | `at` (RFC 3339 UTC with milliseconds) / `by` (`1ms`, `30s`, `5m`, `36h`, `90d`) |
| `agent` | `agent create` (admin) | `create` (the agent id), `display_name`, `settings?` |
| `settle` | drain barrier | `agent?` (default: every agent) |
| `remember` | `remember` | `agent`, `input`, `label?`, `settle?` |
| `rule` | `rule add` (admin) | `agent`, `label`, `rule` (a `RuleSpec`) |
| `capture` | `capture` (P1b) | `agent`, `input`, `labels?`, `settle?` |
| `recall`, `about`, `relations`, `check`, `context`, `get`, `list` | the read of that name | `agent`, `id`, `input`, `expect`; `recall` also `subset` and `lang` |
| `forget`, `revise` | `forget`, `revise` | `agent`, `input`, `label?` (revise) |
| `op` | any other operation by its cli words (`rule retract`, `rule list`, `token issue`, `whoami`, `entity link`, ...) | `op`, `agent?`, `input`, `bind?` |
| `expect_tier` | tiers via `get` | `agent`, `labels: {label: hot \| warm \| cold}` (checked: the harness compares the answer's `tier`) |
| `expect_appraisal` | appraisal via `get` (P1b) | `agent`, `labels: {label: {S, v, s: [value, tolerance], S_ge, S_le, emotion, emotion2}}`; `emotion: "neutral"` is no label |

Every step that calls an operation also accepts `cred`, `meta`, `bind` and `expect`.

### `expect`

Shorthand keys work on labels; `data` and `meta` match the response itself.

| Key | Steps | Meaning |
| --- | --- | --- |
| `error`, `field`, `candidates` | all | Fail with this code; `error.field`; with `ambiguous`, the candidates' count or names |
| `warnings`, `warnings_absent` | all | Must be / must not be in `meta.warnings` |
| `data`, `meta` | all | Subset match of `data` / `meta` (below) |
| `same_response_as` | writes | `data` and `error` equal those of an earlier step (idempotent replay) |
| `active` | recall | R*: `{label: g}` with g the authority grade (lesson 1, preference 2, fact, event or observation 3); never rules (evaluation §3, FX-05; the validator refuses a rule here) |
| `superseded` | recall | S*: superseded, retracted or expired memories; none may be returned (contradiction leakage) |
| `absent` | recall | Must not be returned for another reason (another store, not valid at `as_of`, lost the collapse) |
| `min_recall` | recall | Recall@K of `active` (K = `meta.metrics.k`) must be at least this |
| `rules`, `rules_absent` | recall, context, about | Rules whose refs are / are not delivered: the typed `data.rules` of `recall` and `about`, `data.pinned.rules` of `context` (the RULES block renders the same list, FX-02) |
| `conflicts` | recall, check | Each `{rule, severity?, path?, via_untrusted?, via_proposed?}` must be in `data.conflicts` |
| `verdict`, `truncated` | check | `data.verdict`, `data.truncated` |
| `rules` | check | Exactly the set of rules in `data.conflicts` (conflict precision and recall) |
| `unresolved` | check | Exactly `data.unresolved`, as a set |
| `etag_same_as`, `etag_differs_from` | context | Pinned etag equal to / different from an earlier step's |
| `entity`, `resolved_by` | about | Subset of the resolved `Node`; `data.resolved_by` |
| `sections` | about | `{section: {includes, excludes, direction: {label: out \| in}}}` on that section's items |
| `nodes`, `nodes_absent` | relations | `{name: depth}` in `data.nodes`; names not in it |
| `edges`, `edges_absent` | relations | Claim labels whose edges are / are not in `data.edges` |
| `items`, `items_absent`, `order` | list | Labels in / not in `data.memories`; `order`: exactly these, in order |
| `total`, `groups` | list | `data.total`; exactly `data.groups` as `{key: count}` |
| `memories` | get | `{label: subset of Memory}` for the memory of that ref |

Subset matching: objects match key by key, arrays element by element, scalars by equality, `null`
matches null. Matchers: `{"$ref": label}` (the bound string), `{"$len": n}`, `{"$le": n}`,
`{"$ge": n}`, `{"$ne": v}`, `{"$in": [..]}`, `{"$contains": v}` (some element matches `v`); on a string field `{"$has": "text"}` (contains the text) and `{"$lacks": "text"}` (absent, or without it).
Times in expectations use the AMP-JSON output form (UTC, milliseconds).

### Metrics the bench computes from these

- Recall@K and authority-weighted NDCG@K from `active` and the order of `data.memories`, per file and
  per `subset` (evaluation §3). S3 runs every query three ways: lexical only, vector only, hybrid.
- Contradiction leakage from `superseded`; history recall from `min_recall` on `as_of` queries;
  rule recall from `rules`; conflict precision and recall from check `rules` and `conflicts`;
  unresolved honesty from `unresolved` and `verdict: unknown`; check completeness from the
  high-fan-out file.
- A step marked `assumed` still runs and counts; the report lists assumed failures separately, so a
  spec decision can flip them without hiding regressions. Round 7 decided every assumed
  expectation, so none is marked now.

## Not expressible as traces at P1a (bench and server tests)

- **S7**: acknowledgement latency per platform and time to each stage (ingestion §3.3); foreground
  acks while background batches run; back-pressure (`busy` past 4,096 queued operations,
  `pipeline_backlog`), per-agent and per-session rate limits; job coalescing while leased; crash
  during each stage and resume (50 kill-9 cycles, A1a-6); offline spool replayed exactly once by the
  client; `deadline_exceeded` and `cancelled` outcomes.
- **S10**: replayed device proofs on another TLS connection, stale proof timestamps, proofs with a
  shifted field boundary, DER or other non-64-byte signatures, an enroll-poll signature offered as an
  auth proof, and a proof over a Unix-socket challenge offered on TLS (AC-7); device-code enrollment
  approval, denial, expiry and lockout (AC-6); the owner-key self-approval, and a request that waits
  for an admin without a readable admin key (AC-5); admin by credential only: an admin token only
  from a current owner or service admin key's proof, never sent in `HelloOk.grant`, and no OS signal
  granting anything (AC-10); admin key files and revocation (AC-17); token renewal with the same
  idempotency key (AC-8). These need TLS, keystores or key files. (Round 18 removed the polkit check
  and the `admin_presence` opt-in these cases once covered; FIDO2 admin keys are a later option.)
- **S4 and S10, P1b and later**: hook capture trust, injection in transcripts, extraction, fan-out.

## Adding a fixture

1. Pick the suite and phase; read its row in evaluation §4 and §4.1 and the spec sections it
   tests. Put those anchors in `meta.spec`.
2. Write the lines by hand, or a generator in `tools/` exposing `build() -> {file name: [lines]}`
   (then set `meta.generated_by`). Generate anything repetitive (fan-out graphs, large corpora).
3. Expect exactly what the spec says. Where it is silent, choose the most reasonable behaviour, mark
   the step `"assumed": true, "finding": "FX-nn"` with the next free FX number, and report the gap
   to the spec owner, who records and resolves it in REVIEW.md (round 7 holds FX-01 to FX-43);
   once the spec decides it, drop `assumed` and keep `finding`.
4. Keep every memory text unique (duplicates merge at the link stage) and avoid putting expected
   items exactly on a time boundary unless the boundary is the test.
5. Run `python3 tools/validate.py` until it prints `all pass`.
