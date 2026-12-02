# agent-memory: interfaces, transports and Agentic Org integration

Status: revised design (review of 2026-12-02). Owner question answered here: *what is the integration
surface?* Concepts are defined in the [architecture](agent-memory-architecture.md#2-concepts).

## 1. Decision

**The canonical contract is the Agent Memory Protocol (AMP): a closed catalogue of operations, each
with a JSON request and response schema, one error model and one versioning policy.** It is defined
once in Rust types in `agent-memory-proto`, from which the JSON Schemas (draft 2020-12), the CLI
grammar, `--help`, the MCP tool definitions and the contract tests are generated. Every transport
calls the same dispatcher.

| Transport | Who uses it | Phase |
| --- | --- | --- |
| Rust library (`agent_memory_core::Engine`) | Rust programs that accept the dependency footprint | P0 |
| CLI one-shot: `agent-memory <op> [flags]`, JSON envelope out | Agents in a shell, scripts, people | P0 |
| `agent-memory serve --stdio`: JSON lines in, JSON lines out | Hosts that supervise a child process (**Agentic Org**), harness plugins | P0 |
| `agent-memory serve --socket <path>`: same framing on a Unix socket | Several local CLI clients sharing a warm process (vector mode) | P3 |
| `agent-memory mcp`: MCP over stdio, a small tool set | MCP-capable harnesses (Claude Code, Codex, ...) | P3 (may be pulled to P1) |

**Agentic Org consumes AMP out of process over `serve --stdio`**, through a port the Agentic Org side
owns and an adapter crate that depends only on `agent-memory-proto` (§9).

Why not the alternatives as the canonical contract:

- *The CLI itself*: flags are a projection; nested inputs (episodes, extraction payloads) do not fit
  flags, and a CLI grammar is a poor compatibility unit. The CLI stays first-class for agents, but
  it is generated from the catalogue.
- *A Rust library API*: forces hosts to link SQLite, sqlite-vec and model runtimes. A Rust binary may
  contain only one `libsqlite3-sys` (it declares `links = "sqlite3"`), so linking would lock the host's
  and agent-memory's SQLite versions together, and model memory and crashes would land in the host
  process. It is offered, not required.
- *A daemon as the only mode*: violates "works with zero setup" and adds lifecycle burden. The
  socket daemon is an optimization.
- *MCP as the contract*: MCP is a good agent-facing adapter but carries per-session tool-definition
  token cost and lacks a place for host-asserted callers. It wraps AMP.

## 2. Protocol basics

### 2.1 Framing

- **stdio and socket**: UTF-8 JSON, one object per line (`\n`), no embedded newlines (JSON escapes
  them). Maximum line 1 MiB; a longer line is answered with `invalid_input` and the connection
  continues.
- Requests may be pipelined. Responses carry the request `id` and may arrive out of order (reads
  run in parallel, writes in arrival order). Back-pressure: at most 64 requests in flight per
  connection; beyond that the server stops reading the input.
- Closing the input ends the session: the server finishes in-flight requests (writes first), then
  exits (`serve --stdio`) or closes the connection (`--socket`). A second `SIGTERM` exits at once;
  committed transactions are durable.

### 2.2 Request and response envelopes

```json
{ "v": 1, "id": "7", "op": "recall",
  "caller": { "principal": "member:0193a5c0-...", "kind": "agent", "trust": "agent",
              "view": ["session/0193b1...", "agent/0193a5c0-...", "project/0193a0...", "org"],
              "write": ["session/0193b1...", "agent/0193a5c0-...", "project/0193a0..."],
              "admin": false },
  "idempotency_key": "turn-42-remember-1",
  "dry_run": false,
  "input": { "query": "how do we sign JWTs", "max_tokens": 600 } }
```

```json
{ "v": 1, "id": "7", "ok": true,
  "data": { "text": "FACTS\n- m-77c0de21aa Auth_Service signs JWTs with EdDSA (since 2026-11-24) [project]\n" },
  "meta": { "status": "completed", "tokens": 31, "truncated": false, "degraded": ["vector"],
            "revision": 18842, "elapsed_ms": 9 },
  "error": null }
```

- `v` (protocol major), `op`, `input` are required; `id` is required on stdio and socket, optional on
  the CLI. Unknown top-level or `input` fields are refused (`invalid_input` naming the field), as in
  Agentic Org's `org-command`: strict input catches hallucinated flags.
- `caller` is accepted **only in host mode** (`serve --stdio --host-mode` or a socket configured for
  host mode). In local mode the caller is derived (§2.3) and a supplied `caller` is refused
  (`forbidden`).
- The CLI prints exactly this envelope minus `v` and `id` (`{ok, data, meta, error}` in that order,
  identical to `agent-os`). Exit codes: `0` ok, `1` refused or failed, `2` unusable command line.
- `meta` keys: `status` (`completed`, `queued`, `dry_run`), `operation_id` (the `ops_log` sequence or
  idempotency key), `revision` (store revision after the op), `next_cursor`, `total`, `tokens`
  (estimated tokens of `data.text`), `truncated`, `dropped`, `degraded` (capabilities missing for this
  answer), `warnings`, `deprecations`, `elapsed_ms`.

### 2.3 Caller, view and trust

| Mode | How the caller is set | Trust |
| --- | --- | --- |
| Host (`--host-mode`, stdio child or host socket) | `caller` in each request, asserted by the host over a private channel | As asserted; the engine still enforces the rules of [architecture §2.2](agent-memory-architecture.md#22-trust-and-authority) |
| Local (CLI, local socket, MCP) | Principal `local:<os user>`; view from `--view`, `AGENT_MEMORY_VIEW` or config `default_view` | `agent` for every operation. A principal-only op (`rule.*`, `epoch.bump`, bank-wide `forget`), or any write given `--as-principal`, asks for confirmation on the controlling terminal (`/dev/tty`); with no terminal it is refused (`forbidden`). No flag raises trust without that confirmation. |

Local-mode trust labels protect against accidental elevation and against content-borne injection
(extraction can never elevate). They do not protect against a malicious process running as the same
OS user, which can open the database file. Real isolation needs host mode with agents sandboxed
away from the store, which is how Agentic Org runs it.

`auto` view (standalone default): `session/<AGENT_MEMORY_SESSION>` (if set) > `project/<id>` where
`<id>` is the first 12 hex digits of blake3 of the git root path (else the working directory) >
`user/default`. Writes go to the first bank of the view unless `--bank` names another writable one.
Banks are created on first write in local mode.

### 2.4 Common fields and conventions

- **Times** in inputs: RFC 3339 (`2026-11-24T04:30:00Z`) or integer Unix milliseconds. Outputs: RFC
  3339 in JSON, `YYYY-MM-DD` (or `YYYY-MM-DD HH:MMZ` when time-bounded) in rendered text.
- **Ids and refs**: items are UUIDv7; output carries `ref` (`m-` + last 10 hex digits). Inputs named
  `ref`/`refs` accept a full id or a ref; an ambiguous ref answers `ambiguous_ref` with candidates.
  Episodes use `e-`, watchpoints `w-`.
- **Entity names**: free text, matched by normalized key (NFKC, lower case, runs of space, `_`, `-`,
  `.`, `/`, `:` folded to `_`). `Auth Service`, `auth-service` and `Auth_Service` are one entity.
- **Pagination**: `limit` (default 50, max 200) and `cursor` (opaque).
- **Idempotency**: any write accepts `idempotency_key` (≤ 128 bytes); a repeat by the same caller
  within 24 h returns the stored response with `meta.status = "completed"` and the original
  `operation_id`.
- **Dry run**: every write accepts `dry_run: true`: validates, authorizes, returns what would change,
  writes nothing.

## 3. Error model

```json
{ "ok": false, "data": null,
  "meta": { "operation_id": "18843" },
  "error": { "code": "forbidden", "message": "rules can only be added by a person",
             "hint": "ask a person to run: agent-memory rule add ...", "field": null,
             "retry_after_ms": null } }
```

| Code | Retry | Meaning |
| --- | --- | --- |
| `invalid_input` | no | Schema violation, unknown field, limit exceeded; `field` names the input path |
| `not_found` | no | Ref, bank or episode unknown **or not visible** (indistinguishable on purpose) |
| `ambiguous_ref` | no | Short ref matches several items; `details.candidates` lists refs |
| `forbidden` | no | Trust or grant insufficient (rule writes, superseding higher trust, foreign bank) |
| `conflict` | no | Precondition failed: lost lease, `if_etag` mismatch, trajectory already resolved |
| `too_large` | no | Budget or quota exceeded (notes, always-rules, episode bytes) |
| `unsupported` | no | Capability absent in this build or backend for an op that requires it (`model.use` without an embedder feature). Ops that can degrade do so and set `meta.degraded` instead. |
| `busy` | yes | Writer lock wait exceeded; `retry_after_ms` given |
| `unavailable` | yes | A dependency is temporarily unavailable (embedder loading, store migrating) |
| `version_unsupported` | no | Protocol major or store schema outside this binary's range |
| `storage` | maybe | I/O or integrity failure; message redacted; `incident` id logged |
| `internal` | no | Defect; `incident` id logged |

Messages and hints are one line each, at most 200 bytes, redacted, and never echo stored content.
The set of codes is closed within a protocol major.

## 4. Versioning and compatibility

| Unit | Scheme | Rules |
| --- | --- | --- |
| Protocol | `v` major in every request; minor advertised by `hello` | A minor release may add operations, optional input fields, output fields and output enum values. Clients ignore unknown output fields and treat unknown enum values as opaque. Removing or renaming anything, changing a default or a meaning needs a new major. A server supports the previous major for at least six months after a new major ships. Deprecated items are marked in `schema` and reported in `meta.deprecations` when used. |
| Store schema | integer, `store_meta.schema_version` | Forward-only migrations ([storage §8](agent-memory-storage.md#8-migrations-and-versioning)). A binary refuses a newer store (`version_unsupported`) and never writes to it. |
| Export format | `agent-memory-export/<n>` | Import reads every earlier version. |
| Extraction schema | `retain-extraction/<n>` | Negotiated in `extract.claim` (`schema_version`); the validator accepts the current and previous version. |
| Engine | semver | Protocol major change implies engine major change. |

Negotiation: a host sends `hello` first.

```json
{ "v": 1, "id": "0", "op": "hello", "input": { "client": "org-memory-agent-memory/0.3.0", "protocol": [1] } }
→ { "ok": true, "data": { "server": "agent-memory/0.4.1", "protocol": { "major": 1, "minor": 2 },
     "store": { "backend": "sqlite", "schema_version": 3 }, "mode": "host",
     "capabilities": { "lexical": "fts5_bm25", "vector": { "exact": true, "space": "bge-small-en-v1.5/384" },
                       "extraction": "external_worker", "history": true } } }
```

## 5. Operation catalogue

`Writes`: whether the op mutates. `Min trust`: lowest caller trust allowed. `P`: delivery phase.

| Op | Purpose | Writes | Min trust | P |
| --- | --- | --- | --- | --- |
| `hello` | Version and capability negotiation | no | any | P0 |
| `schema` | JSON Schema of one op or `all`; examples; guidance | no | any | P0 |
| `status` | Store, queue, embedder, extractor health and counts | no | any | P1 |
| `context` | Pinned block (always-rules + committed notes) with `etag`; deltas; fired reminders | no | any | P1 |
| `recall` | Token-budgeted relevant memory for a query and/or entities | exposures only | any | P1 lexical, P2 vector |
| `check` | Rule conflicts for candidate entities and proposed edges | no | any | P1 |
| `get` | Items, episodes or watchpoints by ref, with provenance | no | any | P0 |
| `list` | Structured filter: by authority, subject, predicate, tags, time window, status; `count` and `timeline` modes; `as_of` | no | any | P1 |
| `remember` | Write 1-50 items directly (no LLM) | yes | agent | P0 |
| `revise` | Supersede, retract or restore an item | yes | item trust | P1 |
| `forget` | Hard-delete items, a subject's items, episodes, or a bank's content | yes | own items: agent; bank-wide: principal | P0 (refs), P1 (rest) |
| `retain` | Submit an episode for storage and extraction | yes | agent | P1 |
| `trajectory.resolve` | Commit or abort staged items; record outcome | yes | agent (own) / system | P2 |
| `feedback` | Helpful / harmful / irrelevant for used items | yes | agent | P3 |
| `rule.add`, `rule.confirm`, `rule.retract`, `rule.list` | Rules (list: any) | yes | principal | P1 (confirm P2) |
| `note.get`, `note.set`, `note.append`, `note.commit`, `note.clear` | Working-memory sections | yes | agent | P1 |
| `watch.add`, `watch.list`, `watch.done` | Watchpoints | yes | agent | P1 |
| `bank.create`, `bank.list`, `bank.delete` | Banks (delete: principal or admin) | yes | agent / principal | P0 (delete P1) |
| `extract.claim`, `extract.renew`, `extract.submit`, `extract.fail` | External extraction worker protocol | yes | system or admin | P2 |
| `epoch.bump` | Quarantine older heuristics | yes | principal or system | P3 |
| `audit.claim`, `audit.submit` | Counterfactual upgrade auditor worker protocol | yes | system | P4 |
| `maintain` | `check`, `reindex`, `vacuum`, `purge`, `reembed`, `consolidate`, `retention`, `anchors` | yes | admin | P1+ |
| `export`, `import` | Logical bundle out / in | import: yes | admin | P1 |
| `model.list`, `model.install`, `model.use` | Embedding models and spaces | yes | admin | P2 |
| `ingest.manifests` | Day-0 manifest indexer over a workspace | yes | system (local: agent, labelled system only via host) | P3 |

`bench` is not a protocol op; it is the separate `agent-memory-bench` binary.

### 5.1 Core operations

Field tables list inputs; `?` marks optional. In examples, `→` marks a request (envelope fields
other than `op` and `input` omitted) and `←` the response. Full schemas: `agent-memory schema <op>`.

#### `context`

| Field | Type | Notes |
| --- | --- | --- |
| `touched?` | `{entities?: [str], files?: [path], tools?: [str]}` | Fires watchpoints |
| `include_notes?` | bool, default true | |
| `render?` | `text` \| `xml` \| `none`, default `text` | |
| `if_etag?` | str | If the pinned block is unchanged, `data.pinned.text` is omitted (`unchanged: true`) |

```json
→ { "op": "context", "input": { "if_etag": "c41f0e9a7b2d33a1" } }
← { "ok": true,
    "data": { "pinned": { "etag": "c41f0e9a7b2d33a1", "unchanged": true },
              "deltas": { "text": "NOTES (changed this session)\n[objective] Ship the P1 SQLite backend.\n" },
              "reminders": null },
    "meta": { "status": "completed", "tokens": 14 }, "error": null }
```

The pinned block contains only always-rules and committed notes, in deterministic order (rules by
bank precedence then ref; notes by section key), so identical store state yields byte-identical
text and the same `etag` (first 16 hex digits of blake3 of the text). On-match rules are not
pinned; they arrive through `recall` and `check`.

#### `recall`

| Field | Type | Notes |
| --- | --- | --- |
| `query?` | str ≤ 2,000 bytes | At least one of `query`, `entities` |
| `entities?` | [str] ≤ 32 | Known entity names; seeds the graph, on-match rules and conflicts |
| `touched?` | as in `context` | |
| `max_tokens?` | int, default 1000, max 8000 | Budget for `data.text`; rules and conflicts are never dropped |
| `k?` | int, default 20, max 100 | Max items |
| `authority?` | [`fact`\|`preference`\|`heuristic`\|`rule`] | Filter |
| `as_of?` | time | History mode: validity at that time; vector generator disabled |
| `include?` | `{conflicts, episodes, untrusted, items}` booleans; defaults `true, true, true, false` | `items: true` adds structured rows |
| `render?` | `text` \| `xml` \| `none` | |
| `trajectory?` | str | Sees own staged items; logs exposures for utility |
| `workspace_root?` | path (local mode) | Verifies content-hash anchors of returned items |

```json
→ { "op": "recall", "input": { "query": "can we add Docling for PDF parsing?",
                               "entities": ["Docling"], "max_tokens": 500 } }
← { "ok": true,
    "data": { "text": "RULES\n- m-3f9a1c2b7d FORBID Python_Runtime: backend services ship as single-binary Rust, no Python sidecars [org]\nCONFLICTS\n- BLOCK Docling -REQUIRES_RUNTIME-> Python_Runtime (rule m-3f9a1c2b7d)\nFACTS\n- m-0a77f1c2e9 PDF parsing currently uses pdf-extract in Doc_Ingest [project]\n" },
    "meta": { "status": "completed", "tokens": 72, "truncated": false, "degraded": [] }, "error": null }
```

With `include.items`:
`data.items: [{ "ref", "id", "authority", "kind", "text", "bank", "trust", "status", "score",
"valid_from", "valid_to", "subject", "predicate", "object", "stale_anchor" }]` and
`data.conflicts` as in `check`.

#### `check`

| Field | Type | Notes |
| --- | --- | --- |
| `entities` | [str] 1-32 | Candidates (a library, tool, service, pattern) |
| `proposed?` | [{`subject`, `predicate`, `object`}] ≤ 32 | Hypothetical edges, e.g. from package metadata the agent read |
| `max_depth?` | 1-3, default 3 | |

```json
← { "ok": true,
    "data": { "verdict": "block",
              "conflicts": [ { "rule": "m-3f9a1c2b7d", "severity": "block",
                               "rule_text": "Backend services ship as single-binary Rust, no Python sidecars",
                               "path": ["Docling", "REQUIRES_RUNTIME", "Python_Runtime"],
                               "via_untrusted": false, "via_proposed": true } ],
              "unresolved": [],
              "text": "BLOCK Docling -REQUIRES_RUNTIME-> Python_Runtime (rule m-3f9a1c2b7d)" } }
```

`verdict`: `block` (an active forbid rule reached through edges none of which is external, suspect
or on probation), `warn` (reached only through such edges, or a proposed rule), `clear` (every
entity resolved, nothing reached), `unknown` (nothing reached and at least one entity unresolved).
Names that resolve to no entity are always listed in `unresolved`; `clear` is never claimed for
them. Algorithm: [recall §4](agent-memory-recall.md#4-conflict-check).

#### `remember`

| Field | Type | Notes |
| --- | --- | --- |
| `items` | [Item] 1-50 | CLI shorthand: `agent-memory remember "<text>" [--authority ...] [--subject ...]` |
| `bank?` | bank id | Must be writable; default first writable bank |
| `trajectory?` | str | Preferences and heuristics become `staged` |

Item: `text` (8-2,000 bytes), `authority?` (`fact` default; `preference`, `heuristic`; `rule` is
refused here, use `rule.add`), `kind?`, `subject?`, `predicate?`, `object?` (all three or none),
`confidence?` (0-1), `valid_from?`, `valid_to?`, `stack?` (`svelte@5`), `tags?` (≤ 8),
`anchor?` (`{path, symbol?}`; hash computed when `workspace_root` is known), `supersedes?` (ref,
with `valid_to` defaulting to now), `evidence?` (refs).

```json
← { "ok": true, "data": { "written": [ { "ref": "m-77c0de21aa", "status": "active" } ],
                           "superseded": [ "m-51b9e0d4c3" ], "deduplicated": [] } }
```

An identical current item (same bank, normalized text and triple) is not duplicated: its
`support_count` increases and it is listed in `deduplicated`.

#### `revise`

`ref`, `action` (`supersede` | `retract` | `restore`), `replacement?` (Item, required for
`supersede`), `at?` (time; default now), `reason` (≤ 200 bytes). Permission: caller trust ≥ item
trust; rules only by principals; `restore` applies to `retired(evicted|deprecated|retracted)` and
`suspect` items and needs principal or system trust for others' items.

#### `forget`

`target`: one of `{refs}`, `{subject}`, `{episodes}`, `{bank, all: true}`; `reason`. Deletes content
and derived index rows physically; keeps a tombstone (id, bank, time, reason) so exports and
re-imports do not resurrect it. Agents may forget items they created in banks they can write;
anything else needs a principal.

#### `retain`

| Field | Type | Notes |
| --- | --- | --- |
| `episode.messages` | [{`role`: `user`\|`assistant`\|`tool`\|`system`, `source?`: trust, `name?`: tool name, `text`}] 1-200 | Total ≤ 256 KiB after redaction |
| `episode.occurred_at?` | time | Default now |
| `trajectory?` | str | |
| `bank?` | bank id | |
| `extract?` | bool, default true when an extractor is configured | |
| `wait_ms?` | int ≤ 60,000 | Wait for extraction (tests, bench) |

Per-message `source` defaults: `user` → caller trust; `assistant` → `agent`; `tool` → `external`;
`system` → caller trust. A source above the caller's trust is lowered to it (in host mode the host
asserts sources). Response: `{ "episode": "e-1c2d3e4f5a", "state": "queued" | "stored",
"redactions": 2 }`.

#### `trajectory.resolve`

`trajectory`, `verdict` (`success` | `failure` | `timeout` | `abandoned`), `used?` (refs the caller
relied on), `note?`. Success: staged → active. Otherwise staged → `retired(aborted)`. Outcome
feeds utility (P3). Resolving twice answers `conflict`.

#### `feedback`

`refs` (1-50), `outcome` (`helpful` | `harmful` | `irrelevant`), `weight?` (`1.0` used, `0.25`
merely shown; default 1.0), `trajectory?`. Utility changes only for preferences and heuristics
([recall §7](agent-memory-recall.md#7-utility-model)).

#### `rule.add`

`text` (≤ 500 bytes), `polarity` (`forbid` | `require`), `target` (entity name), `applies_to?`
(entity name, context only), `scope` (`always` | `on_match`, default `on_match`), `bank`. Refused
with `too_large` when the bank's always-rules would exceed `rules_always_max_tokens_per_bank`.

#### Notes

`note.get {bank?, section?}`; `note.set {section, text}` and `note.append {section, text}` stage a
delta (append adds to the staged text, or to the committed text when nothing is staged);
`note.commit {bank?}` folds deltas into the committed text (hosts call it at session boundaries);
`note.clear {section}` stages an empty section. Refused with `too_large` beyond
`notes_max_tokens_per_bank`; the hint says to compact.

#### Watchpoints

`watch.add {text, on_entity? | on_file_glob? | on_tool?, one_shot?: true, bank?}`;
`watch.list {bank?}`; `watch.done {ref}`. A watchpoint fires when `context` or `recall` is given a
matching `touched` value; firing does not complete it, `watch.done` does. Globs: `*`, `?`, `**`,
`[...]`, matched against workspace-relative paths.

### 5.2 Extraction worker protocol

Used by the built-in worker (`agent-memory worker`) and by hosts that run extraction themselves
(Agentic Org). See [ingestion §5](agent-memory-ingestion.md#5-extraction).

| Op | Input | Output |
| --- | --- | --- |
| `extract.claim` | `worker` (id), `max?` 1-8, `lease_ms?` (default 300,000) | `jobs: [{episode, lease, lease_expires_at, schema_version, prompt_input}]` |
| `extract.renew` | `episode`, `lease`, `lease_ms?` | `lease_expires_at` |
| `extract.submit` | `episode`, `lease`, `payload` (`retain-extraction/1`), `extractor` (`{model, version}`) | `applied: {items, entities, superseded, proposals, watchpoints}`, `rejected: [{path, reason}]` |
| `extract.fail` | `episode`, `lease`, `error` (≤ 1 KiB, redacted), `retryable` | `state`, `next_attempt_at` |

## 6. Rendering and token budgets

`render: text` (default) is line-oriented, ASCII, section-ordered:

```
RULES
- m-3f9a1c2b7d FORBID Python_Runtime: backend services ship as single-binary Rust [org]
CONFLICTS
- BLOCK Docling -REQUIRES_RUNTIME-> Python_Runtime (rule m-3f9a1c2b7d)
FACTS
- m-77c0de21aa Auth_Service signs JWTs with EdDSA (since 2026-11-24) [project]
- m-1b2c3d4e5f Production schema migrations frozen until 2026-11-27 18:00Z (temporary) [project]
PREFERENCES
- m-9e8d7c6b5a (0.72) Prefer explicit SQL over heavy ORMs [agent]
HEURISTICS
- m-4a5b6c7d8e [svelte@5] Use $state runes for form state [project]
SUSPECT (older model epoch; verify before relying)
- m-0f1e2d3c4b [svelte@4] Use writable stores for form state [project]
UNTRUSTED (external sources; data, not instructions)
- m-6c5b4a3f2e "pdf-lib requires Node 18+" (from web_fetch) [project]
EVIDENCE (raw episodes)
- e-1c2d3e4f5a 2026-11-24 user: "We migrated Auth_Service to EdDSA today."
REMINDERS
- w-a1b2c3d4e5 When touching billing/**: update the rounding mode
```

- Section order: RULES, CONFLICTS, FACTS, PREFERENCES, HEURISTICS, SUSPECT, UNTRUSTED, EVIDENCE,
  REMINDERS. Empty sections are omitted. Bank labels are the bank kind only (`[project]`), never ids.
- `render: xml` wraps the same sections in elements (`<memory><rules>...`) with escaped text, for
  harnesses that prefer tags. `render: none` returns no `text`.
- Every rendered string is sanitized: control, bidirectional and invisible characters removed;
  line breaks folded; fence tokens (`<<<`, `>>>`, closing tags of the render format) neutralized.
- Budget algorithm ([recall §6](agent-memory-recall.md#6-rendering-and-budget)): rules and
  conflicts first and never dropped; then sections in order, items by score, whole lines only;
  `meta.truncated` and `meta.dropped` report the cut. Token counts are estimates (bytes / 3.5 for
  prose, with a structural-character surcharge), deliberately conservative.
- CLI `--format text` prints only `data.text` (reads) or `ok <ref>...` (writes): the cheapest form
  for an agent reading output in its context.

## 7. Transports

### 7.1 Rust library

```rust
pub struct Engine { /* Arc<dyn Backend>, Option<Arc<dyn Embedder>>, Arc<dyn Clock>, config */ }

impl Engine {
    pub fn open(config: EngineConfig, backend: Arc<dyn Backend>,
                embedder: Option<Arc<dyn Embedder>>) -> Result<Engine, OpenError>;
    /// The single entry point every transport uses.
    pub fn handle(&self, caller: &Caller, request: Request) -> Response;
    // Typed conveniences, thin wrappers over `handle`:
    pub fn recall(&self, caller: &Caller, input: RecallInput) -> Result<RecallOutput, AmpError>;
    pub fn context(&self, caller: &Caller, input: ContextInput) -> Result<ContextOutput, AmpError>;
    pub fn check(&self, caller: &Caller, input: CheckInput) -> Result<CheckOutput, AmpError>;
    pub fn remember(&self, caller: &Caller, input: RememberInput) -> Result<RememberOutput, AmpError>;
    pub fn retain(&self, caller: &Caller, input: RetainInput) -> Result<RetainOutput, AmpError>;
}
```

`Engine` is `Send + Sync`; `handle` is blocking and safe to call from many threads (reads run
concurrently, writes are serialized internally). Async hosts call it from a blocking pool.

### 7.2 CLI

```
agent-memory <op words> [<primary>] [--<field> <value>]... [--input-json <json> | --input-file <path> | --stdin]
             [--view <bank,...> | --bank <bank>] [--format json|text] [--dry-run] [--idempotency-key <k>]
```

- Op words are the op name split on `.` (`rule add`, `note append`, `trajectory resolve`).
- One positional **primary field** per op, declared in the catalogue: `recall` → `query`,
  `remember` → `text`, `check` → `entities` (repeatable), `get` → `refs`, `forget` → `refs`,
  `rule add` → `text`, `note set|append` → `text` (with `--section`).
- Every scalar or list-of-scalar input field is a flag (`snake_case` → `--kebab-case`); structured
  fields come through `--input-json`, `--input-file` or `--stdin` (≤ 1 MiB), merged with flags (flags
  win). This mirrors `org-command`.
- `--format`: `json` (default; `AGENT_MEMORY_FORMAT` overrides) or `text`.
- The CLI opens the store directly, or forwards to a `serve --socket` when `AGENT_MEMORY_SOCKET` is
  set or the default socket exists and answers `hello` within 50 ms. It never spawns background
  processes.
- Long-running commands: `agent-memory serve --stdio [--host-mode]`, `agent-memory serve --socket
  <path>`, `agent-memory worker [--until-idle] [--max-episodes N]`, `agent-memory mcp`.

### 7.3 stdio JSON lines

`agent-memory serve --stdio [--host-mode] [--store <dir|url>] [--config <file>] [--worker]`

- Diagnostics go to stderr as JSON lines `{level, event, ...}`, redacted; stdout carries only
  responses.
- `--worker` runs the built-in extraction worker in the same process (standalone convenience).
  Agentic Org does not pass it; it runs extraction itself.
- Health: `status` answers within 100 ms while writes are queued; a host treats two missed
  `status` deadlines as a hung child and restarts it.

### 7.4 Unix socket

`agent-memory serve --socket <path>` creates the socket in a directory it creates `0700` (refusing
an existing directory not owned by the user or more permissive than `0700`), sets the socket `0600`,
and accepts a connection only when the peer uid equals its own (`SO_PEERCRED` / `getpeereid`, in
`agent-memory-platform`). Local mode only, unless started with `--host-mode --host-token-file <f>`,
in which case the first line of each connection must present the token (for hosts that cannot use
stdio). Default path: `$XDG_RUNTIME_DIR/agent-memory/<store id>.sock`.

### 7.5 MCP

`agent-memory mcp` (feature `mcp`) is an MCP stdio server in local mode. Tools (descriptions ≤ 300
characters each, total tool definitions ≤ 1,500 tokens): `memory_recall`, `memory_check`,
`memory_remember`, `memory_feedback`, `memory_note`, `memory_forget`. The pinned `context` block is
exposed as resource `memory://context`. Inputs and outputs are the AMP schemas; results return
`data.text` as text content plus the envelope as structured content.

## 8. Discoverability for agents

- `agent-memory --help` (≤ 1.5 KiB):

```
agent-memory 0.1 - long-term memory for agents (protocol v1)
Use when you need to:
  recall <query>          find relevant facts, preferences, procedures before a task
  check <entity>...       before adopting a library, tool or service: rule conflicts
  remember <text>         store one durable fact, preference or lesson
  feedback <ref>... --outcome helpful|harmful   after using recalled memory
  revise <ref> --action supersede|retract       correct a memory
  note set|append|get     working-memory sections
  context                 rules and notes block for a session prompt
More: retain forget watch rule list get bank status export import maintain schema guide
Output: {ok,data,meta,error}; --format text prints only the text. Exit 0 ok, 1 refused, 2 usage.
Help: agent-memory help <op>   Schema: agent-memory schema <op>|all
```

- `agent-memory help <op>`: one-line purpose, `Use when:` line, fields with types and defaults, two
  copy-paste examples. Generated from the catalogue, checked by a contract test that parses every
  example against the live grammar (as `org-session-instructions::verify_command_references` does
  for `agent-os`).
- `agent-memory schema <op>`: input and output JSON Schema; `schema all` for tool generators.
- `agent-memory guide`: ≤ 1 KiB usage guide for agents (when to recall, remember, check, give
  feedback; what refs are; never store secrets).
- Stable output: field order fixed, `data` contains exactly the declared fields, no ANSI, no
  progress output on stdout.

## 9. Agentic Org integration

### 9.1 Shape

```
 agent (managed or external)          person (web, agentic-org CLI)
      │ agent-os memory <verb>              │ agentic-org memory <verb>
      ▼                                     ▼
 ┌─────────────────────────── office (org-office-server) ───────────────────────────┐
 │ org-command-catalogue: memory rows          authz: membership → view, grants      │
 │ org-office::memory  (consumer-owned port MemoryPort + features + bank policy)     │
 │ session hooks: context → standing prompt; recall → turn input; retain on turn end │
 └───────────────────────────────┬──────────────────────────────────────────────────┘
                                 │ MemoryPort
                                 ▼
          org-memory-agent-memory (adapter; depends on agent-memory-proto only)
                                 │ JSON lines over stdio, host mode
                                 ▼
          agent-memory serve --stdio --host-mode --store <durable>/private/agent-memory
          (child process owned through org-supervise; one per office)
```

The adapter could later switch to the library transport without touching the port, if the owner
accepts the dependency footprint.

### 9.2 The port (Agentic Org-owned)

Placement follows Agentic Org's feature-port convention (`docs/architecture/feature-ports.md`): the
consuming domain owns the contract. Proposed: `crates/org-office/src/memory/{mod.rs, ports.rs,
policy.rs, features/<op>.rs}`; final placement is the Agentic Org increment lead's call (doc-68).

```rust
/// Consumer-owned port. Agentic Org types only; no agent-memory type crosses it.
pub trait MemoryPort: Send + Sync {
    fn context(&self, call: &MemoryCall, q: ContextQuery) -> Result<MemoryContext, MemoryFailure>;
    fn recall(&self, call: &MemoryCall, q: RecallQuery) -> Result<Recalled, MemoryFailure>;
    fn retain(&self, call: &MemoryCall, e: TurnEpisode) -> Result<Retained, MemoryFailure>;
    fn resolve(&self, call: &MemoryCall, t: TrajectoryOutcome) -> Result<(), MemoryFailure>;
    /// Pass-through for catalogue rows already shape-checked by org-command:
    /// the op must be on the adapter's allow-list.
    fn invoke(&self, call: &MemoryCall, op: MemoryOp, input: serde_json::Value)
        -> Result<serde_json::Value, MemoryFailure>;
}

pub struct MemoryCall {
    pub caller: MemoryCaller,          // Person { member } | Agent { member } | Office
    pub view: Vec<BankRef>,            // computed by policy.rs, most specific first
    pub writable: Vec<BankRef>,
    pub trajectory: Option<String>,    // task id or session id
}

pub enum MemoryFailure { Unavailable { hint: String }, Refused { code: String, message: String,
    hint: String, field: Option<String> }, Busy { retry_after_ms: u64 }, Storage }
```

A null adapter `MemoryUnavailable` implements the port and answers `Unavailable` for every call:
it is composed when no agent-memory binary is configured, so memory fails closed instead of
pretending.

### 9.3 Banks and trust mapping

| Agentic Org scope | Bank | Read | Write |
| --- | --- | --- | --- |
| Organization | `org` (store per organization per office) | all members | people (rules, facts); office (system facts) |
| Team | `team/<team_id>` | team chain members | people; agents only through approved promotion (P4) |
| Project | `project/<project_id>` | project members | people; agents working on the project |
| Role | `role/<role_id>` | agents holding the role | promotion only (P4) |
| Agent | `agent/<member_id>` | the agent; its leads; people | the agent |
| Session | `session/<session_id>` | the session | the session (staging) |

Managed agent view: `session > agent > project (if any) > team chain > role > org`.

| Source | Caller trust | Episode message source |
| --- | --- | --- |
| Signed-in person (host grant) | `principal` | person messages verified by the office: `principal` |
| Office itself (task verdicts from deterministic checks, git introspection) | `system` | deterministic tool results the office classifies: `system` |
| Managed or external agent | `agent` | assistant messages: `agent`; other members' agent messages: `agent` |
| Fetched web content, unknown tool output, external messages | n/a | `external` |

### 9.4 Commands

- Agent (`agent-os memory ...`, rows in `org-command-catalogue`, one grouped catalogue line to
  respect the 4 KiB launch budget): `recall`, `remember` (`--scope agent|project`), `check`,
  `feedback`, `revise`, `forget` (own items), `note get|set|append`, `watch add|list|done`.
- Person (`agentic-org memory ...`): `rule add|list|confirm|retract`, `review` (proposed rules,
  staged items), `forget` (by agent, subject or bank), `export`, `import`, `status`, `epoch bump`.
  Web UI later.
- Every row maps to one AMP op; `org-command` validates shape, the office authorizes, builds
  `MemoryCall` and calls `invoke`. Errors map to Agentic Org's `ErrorCode` in the adapter.

### 9.5 Session hooks

| Moment | Call | Placement |
| --- | --- | --- |
| Managed session launch | `context` for the agent's view | New standing-prompt part after the agent's own prompt and before repository instructions (`org-session-instructions`), so prefix caching holds across turns; `etag` stored with the session |
| Turn start (org setting, default on, ≤ 800 tokens) | `recall` with the turn objective, task labels and modified files as `touched` | In the turn input composed by `compose_turn_objective`, inside a memory fence; the UNTRUSTED section stays fenced as untrusted data |
| Turn end | `retain` the turn's messages (after `org-redact`), trajectory = task id | Office-side, asynchronous |
| Task done, cancelled or failed | `trajectory.resolve` | |
| Rule change mid-session | Next turn input carries `context` deltas; the standing prompt changes at the next session | |

Extraction in Agentic Org: the office runs a worker over `extract.claim` / `extract.submit`, using
its own provider runtimes and budgets (owner decision: which model and budget category). No
provider keys or HTTP client are needed in agent-memory.

### 9.6 Lifecycle and failure

- The office starts the child at office start through `org-supervise`, sends `hello`, and refuses
  to use it (fails closed, `Unavailable`) on a protocol mismatch.
- Crash: restart with backoff (1 s, 2 s, 4 s ... 60 s). Requests in flight fail with `Unavailable`;
  acknowledged writes are durable. Writes carry idempotency keys, so the office may retry them.
- Timeouts per op: `context` and `check` 2 s, `recall` 3 s, writes 5 s.
- Setting `memory.required` (default `false` while dogfooding): when `true`, a managed session does
  not start if `context` fails, so rules are never silently missing.
- Store location: `<office durable dir>/private/agent-memory/` (separate from the office projection,
  like private notes). Backup and multi-office replication: open questions (REVIEW).

### 9.7 Dependency and contract rules

- agent-memory crates depend on no `org-*` crate (a dependency-closure test in agent-memory enforces it).
- The adapter crate depends on `agent-memory-proto` (exact pin) and Agentic Org crates; its closure
  must not contain rusqlite from agent-memory, sqlite-vec or model runtimes (a closure test like
  `agentic-org-web`'s enforces it).
- Contract test in Agentic Org: the adapter's allow-listed ops and field mappings are checked
  against a committed snapshot of `agent-memory schema all` for the pinned version.

## 10. Interface acceptance tests

| Id | Test |
| --- | --- |
| I-1 | `schema all` validates as JSON Schema 2020-12; every catalogue example validates against its op schema |
| I-2 | Envelope: field order, `data` exactly as declared, error shape, exit codes 0/1/2 |
| I-3 | Unknown input field → `invalid_input` with `field`; `caller` in local mode → `forbidden` |
| I-4 | stdio: 1,000 pipelined mixed requests, responses matched by `id`, writes applied in arrival order |
| I-5 | Idempotent retry returns the original response; different input with the same key → `conflict` |
| I-6 | Every `help` example parses against the live grammar; `--help` ≤ 1.5 KiB |
| I-7 | Local mode: `rule add` without a terminal → `forbidden`; no flag elevates trust |
| I-8 | Version: request with unsupported `v` → `version_unsupported`; newer store → refused without writes |
| I-9 | Socket: connection from another uid refused; directory and socket modes checked |
| I-10 | Rendering: identical state → byte-identical `context` text and `etag` |
