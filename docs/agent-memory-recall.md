# agent-memory: recall, rules, conflict checks and ranking

Status: revised design (review of 2026-12-02). Replaces the SQL recall query, the ontology CTE, the
bandit formulas and the "query-side benchmark closers" of the earlier parts 00 and 02. Operation
shapes are in [interfaces §5](agent-memory-interfaces.md#5-operation-catalogue); storage primitives
in [storage §3](agent-memory-storage.md#3-storage-port).

## 1. Read paths

| Op | Purpose | LLM | Embedding | Storage calls (typical) |
| --- | --- | --- | --- | --- |
| `context` | Pinned rules + notes, deltas, reminders | no | no | rules, notes, watchpoints |
| `recall` | Relevant memory for a task step | no | query only, if a space is active | entity keys, lexical, vector (per bank), graph (≤ 2 steps), episodes, rules, watchpoints |
| `check` | Rule conflicts for candidates | no | no | entity keys, rules, graph (≤ 3 steps) |
| `list` | Structured listing, counts, timelines, history | no | no | one query |
| `get` | Items and provenance by ref | no | no | one query |

No read path calls an LLM or the network. All read paths take a consistent snapshot.

## 2. Entity spotting

Turns query text into entity seeds without an LLM:

1. Collect candidate keys: every word n-gram of length 1-4 of the query (words split on whitespace
   and punctuation, identifiers kept whole and also split on `_`, `-`, `.` and camelCase), each
   normalized to a name key; plus the explicit `entities` and `touched.entities`. At most 256 keys.
2. One indexed lookup (`nodes_by_key`, plus aliases) within the view; follow `merged_into` to the
   surviving node.
3. Keep the longest match when n-grams overlap; at most 16 seeds. Explicit `entities` always win.

Cost: one query with an `IN` list; no dictionary cache is needed. `serve` may cache the alias
dictionary per view, invalidated by `alias_delta` (optimization, P3).

## 3. Recall pipeline

```
query ─┬─ entity spotting ─────────────── seeds ──┐
       ├─ lexical (items FTS)     ─ ranked list L ─┤
       ├─ vector (active space)   ─ ranked list V ─┤──▶ weighted RRF ──▶ multipliers ──▶ dedupe ─▶ pack ─▶ render
       ├─ graph (seeds + top-5 endpoints) ─ list G ─┘           ▲
       ├─ episodes (messages FTS) ─ evidence list E ───────────────────────────────────┘ (own budget share)
       ├─ rules: on-match for seeds + conflict check from seeds ── never dropped
       └─ watchpoints for seeds and touched ─ reminders
```

### 3.1 Candidate generators

| Generator | Input | Filter | Size | Rank by |
| --- | --- | --- | --- | --- |
| Lexical (L) | Query terms: lower-cased, quoted, OR-ed, ≤ 24 terms, FTS syntax stripped | `ItemFilter` (view, current or `as_of`, statuses, own staged) applied before `LIMIT` | 50 | BM25 (`text` weight 1.0, `search_extra` 0.6) |
| Vector (V) | Query embedding (`query_prefix` + text) in the active space | Current items only; one KNN per bank of the view; oversample `k' = 2k`, re-filter, merge by distance | 50 | cosine distance |
| Graph (G) | Seeds ∪ subject/object of the top 5 of L ∪ V ("vector-seeded spreading activation") | Current; 1 hop from all seeds, a 2nd hop from explicit and spotted seeds only; ≤ 32 edges per node | 50 | hop depth, then `recorded_at` descending |
| Episodes (E) | Same terms as L | View banks; episodes not purged | 10 | BM25 |

Disabled generators (no vector capability, no active space, `as_of` set) are skipped and listed in
`meta.degraded`.

### 3.2 Fusion and multipliers

Weighted reciprocal rank fusion over L, V and G (ranks start at 1, `k = 60`):

```
rrf(d)   = Σ_g  w_g / (60 + rank_g(d))           defaults: w_L = 1.0, w_V = 1.0, w_G = 0.8
final(d) = rrf(d) · T(trust) · C(confidence) · U(utility) · S(status) · B(time-bounded) · A(anchor)
```

| Factor | Values |
| --- | --- |
| `T` trust | principal 1.0, system 1.0, agent 0.9, external 0.6 |
| `C` confidence | `0.5 + 0.5 · confidence` |
| `U` utility | preferences and heuristics with `u_obs ≥ 1`: `clamp(μ + 0.8 · σ · sqrt(ln(1 + N_bank)), 0.10, 1.35)` (§7); otherwise 1.0 |
| `S` status | active 1.0, own staged 0.85, suspect 0.7, probation 0.5 |
| `B` time-bounded | 1.15 for a current time-bounded item (plans, freezes), else 1.0 |
| `A` anchor | 0.7 when the item's content-hash anchor is stale, else 1.0 |

The earlier weights (lexical 1.15, graph 1.20, invariant ×2.0) were not derived from data. All
weights are configuration with these defaults and are calibrated with the evaluation suite in P2
([evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites)). Rules are not ranked
(§5).

### 3.3 Deduplication and bank precedence

After scoring: items with the same `(subject, predicate)` whose predicate has cardinality `one`
(predicate registry in bank settings; default `many`) collapse to one: the most specific bank of
the view wins, then the latest `valid_from`. Identical normalized texts collapse to the highest
score.

## 4. Conflict check

Deterministic, bounded, explainable. Replaces the recursive CTE that joined nodes by `lower(name)`
across all banks (REVIEW F-09, F-16).

```
input: names N (≤ 32), proposed edges P (≤ 32), depth D ∈ 1..=3 (default 3)
STRUCTURAL = {IS_A, CONTAINS, DEPENDS_ON, REQUIRES_RUNTIME, USES_PROTOCOL, MERGED_INTO, RENAMED_TO}

1. keys  := normalize(N ∪ subjects and objects of P)
   nodes := nodes_by_key(view, keys) ∪ aliases, canonicalized through merged_into
   unresolved := { n ∈ N : no node for n and n is not the subject of an edge in P }
2. forbid := rules(view) with polarity forbid and status active (block-capable)
             or proposed (warn-only), indexed by the name key of their target
3. breadth-first over name keys (so one entity spread across banks of the view is one vertex):
     frontier := keys of N; parent := {}
     for depth in 1..=D:
       edges := edges_from(view ∧ current ∧ {active, probation, suspect}, nodes(frontier),
                           STRUCTURAL, subject→object, ≤ 32 per node)
                ∪ { p ∈ P : key(p.subject) ∈ frontier }
                ∪ RENAMED_TO edges walked object→subject as well
       for each edge e not yet visited: parent[key(e.object)] := (key(e.subject), e)
       frontier := new keys; stop when 1,000 keys are visited (meta.warnings: "check_truncated")
4. for every visited key k (depth 0 included) and every rule r in forbid[k]:
     path := reconstruct(k) as [name, PREDICATE, name, ...]
     severity := block  if r.status = active
                         and no edge on path has trust external or status probation/suspect
                 warn   otherwise
5. verdict := block if any block; else warn if any warn;
              else clear if unresolved is empty; else unknown
```

- Matching is on the rule's **target** only. A component that depends on the rule's subject
  (`Api_Gateway DEPENDS_ON Backend_Platform` where the rule is `Backend_Platform FORBIDS
  Python_Runtime`) is not a conflict. `applies_to` is reported as context.
- Proposed edges count as the caller's own claims (`via_proposed: true`); they can produce `block`.
  This is how an agent checks a library the memory has never seen: it supplies what it knows
  (`Docling REQUIRES_RUNTIME Python_Runtime`) and gets a deterministic answer.
- `unresolved` is always reported. "No conflict" for an unknown entity is `unknown`, never `clear`.
- Hosts may enforce `block` as a gate (for example, refusing a dependency change in review). The
  engine itself never blocks an action; it reports.

Cost: one entity lookup, one rules query, at most three graph queries of bounded size.

## 5. Rules delivery

| Rule scope | Delivered by | Budget |
| --- | --- | --- |
| `always` | `context` pinned block (and `recall` when `include.rules = "all"`) | Write-time cap per bank (`rules_always_max_tokens_per_bank`, default 600); `rule.add` refuses beyond it |
| `on_match` | `recall` when its target or `applies_to` is a seed or is reached by the conflict walk from the seeds; `check` | Never dropped |
| `proposed` (from extraction) | `recall` and `context` deltas as `PROPOSED RULE (unconfirmed)` lines; `check` warns only | |

- A forbid anywhere in the view applies. Two rules in the view that contradict each other
  (`require X` in a project, `forbid X` in the org) are both delivered with
  `meta.warnings: ["rule_contradiction"]`; a principal resolves it.
- Rules are never truncated, never dropped for budget, never down-weighted by utility, never
  quarantined by epochs, never evicted. If the delivered rules exceed `max_tokens`, they are still
  delivered and `meta.warnings` contains `rules_over_budget`. This is the testable form of "a rule is
  never forgotten" (Sovereign Invariant Recall = 1.0, [evaluation §3](agent-memory-evaluation.md#3-metrics)).
- The engine guarantees delivery and checking. It cannot guarantee that a model obeys; hosts that
  need enforcement use `check` verdicts as gates.

## 6. Rendering and budget

Packing algorithm for `recall` (deterministic for a given snapshot and input):

1. Lines for RULES and CONFLICTS are always included (sorted: block before warn, then bank
   precedence, then ref).
2. REMINDERS (fired watchpoints, at most 5) are always included.
3. EVIDENCE gets at most 20 % of the remaining budget and at most 3 snippets of ≤ 300 bytes around
   the best match, each tagged with episode ref, date, role and source.
4. Items are taken in descending `final` score up to `k` and packed greedily while they fit, whole
   lines only; an item longer than 400 bytes is cut at a character boundary with `... (get <ref>)`.
5. Packed items are grouped into sections (FACTS, PREFERENCES, HEURISTICS, SUSPECT, UNTRUSTED) for
   display; within a section they keep score order.
6. `meta.tokens`, `meta.truncated`, `meta.dropped` report the outcome.

Token estimate: `ceil(bytes / 3.5) + ceil(structural_chars / 2)` where structural characters are
`{ } [ ] < > : ; " \n`. It over-estimates typical English and code (target: within +0 % / +30 % of
real tokenizer counts, verified in P1 against a real tokenizer in the bench harness). Budgets are
therefore conservative; no tokenizer dependency ships in the engine.

Format and sanitization rules: [interfaces §6](agent-memory-interfaces.md#6-rendering-and-token-budgets).

## 7. Utility model

The discounted Beta-Bernoulli model of the earlier spec is kept, with credit assignment defined and
the definitions corrected (REVIEW F-14). It applies only to **preferences and heuristics**; rules
and facts are never utility-scored.

**Evidence sources**

| Event | Items | Weight `a` | Outcome `y` |
| --- | --- | --- | --- |
| `feedback helpful` | listed refs | 1.0 (or 0.25 when the caller says "shown, not used") | 1 |
| `feedback harmful` | listed refs | same | 0 |
| `feedback irrelevant` | listed refs | no utility change (recorded for evaluation) | - |
| `trajectory.resolve success` | `used` refs | 1.0 | 1 |
| `trajectory.resolve failure` | `used` refs | 1.0 | 0 |
| Exposure without use | items shown by `recall` in the trajectory but not in `used` | none | - |

**Update** (per event, defaults: `γ = 0.97`, `κ = 1.5`, prior `α₀ = 2, β₀ = 1` at commit):

```
α ← 1 + γ·(α − 1) + a·y
β ← 1 + γ·(β − 1) + a·(1 − y)·κ
u_obs ← u_obs + 1                       (events with a ≥ 0.25)
μ = α / (α + β)       σ = sqrt( α·β / ((α + β)² · (α + β + 1)) )
```

`u_obs` replaces the earlier `n_eff = (α + β) − 3`, which is not an observation count once
discounting applies.

**Transitions**

| From | To | Condition |
| --- | --- | --- |
| active | probation | `u_obs ≥ 2` and `μ < 0.45` |
| probation | active | two consecutive helpful events and `μ ≥ 0.45` |
| active or probation | retired (`evicted`) | trust ≠ principal and `u_obs ≥ 3` and `μ + 0.8416·σ < 0.40` |

Eviction is soft: the row stays (`status = retired`), is excluded from reads, and a principal (or
the item's creator) can `revise restore` it. Principal-authored preferences go to probation at most.

**Worked example** (heuristic committed at `α = 2, β = 1`, three full-weight harmful events):

| After | α | β | μ | σ | μ + 0.8416σ | u_obs | Status |
| --- | --- | --- | --- | --- | --- | --- | --- |
| commit | 2.0000 | 1.0000 | 0.6667 | 0.2357 | 0.8650 | 0 | active |
| loss 1 | 1.9700 | 2.5000 | 0.4407 | 0.2123 | 0.6194 | 1 | active (u_obs < 2) |
| loss 2 | 1.9409 | 3.9550 | 0.3292 | 0.1790 | 0.4798 | 2 | probation (μ < 0.45) |
| loss 3 | 1.9127 | 5.3664 | 0.2628 | 0.1530 | 0.3915 | 3 | retired (evicted) |

**Ranking multiplier** `U` (§3.2) uses `N_bank`, the bank's total utility events (replacing the
deferred MemScene trial count), so exploration shrinks as a bank accumulates evidence.

Thresholds and `γ`, `κ` are configuration; the governance suite calibrates them in P3.

## 8. Epochs and quarantine

- `epoch.bump { bank, label, stack? }` (principal or system): increments the bank's epoch and
  records the label (`model:claude-opus-5.5`, `stack:svelte@5`).
- Effect, in one transaction: heuristics in that bank with `epoch < new` and status `active` or
  `probation` become `suspect`; with `stack` given, only heuristics whose `stack` starts with it
  (`svelte@`). Rules, facts and preferences are never touched.
- Suspect items rank at 0.7 and render under SUSPECT. Resolution: `revise restore` (re-stamps the
  current epoch), `revise retract`, or the counterfactual auditor (P4,
  [ingestion §11](agent-memory-ingestion.md#11-counterfactual-upgrade-auditor-p4)).
- Agentic Org bumps the epoch of agent and role banks when an agent's model or provider changes
  (P3 integration).

This replaces the global integer `creator_model_gen`, which assumed vendor-neutral, monotonically
numbered model generations.

## 9. Time and structured queries

Replaces the natural-language "aggregation escape hatch" and "two-stage temporal anchor" closers
(REVIEW F-17) with explicit, deterministic parameters an agent can call.

`list` input: `authority?`, `subject?`, `predicate?`, `object?` (names), `tags?`, `text?` (lexical
filter), `as_of?`, `valid_between?` (`[from, to]`), `around?` (`{ref, before: "7d", after: "7d",
edge: "start" | "end"}`), `status?` (retired only with admin), `mode` (`items` | `count` |
`timeline`), `group_by?` (`predicate` | `subject` | `authority` | `bank` | `day` | `month`),
`order?`, `limit`, `cursor`.

| Need | Call |
| --- | --- |
| "How many times did the migration fail?" | `list --predicate FAILED --subject Prod_Migration --mode count` |
| "List every deprecated service" | `list --predicate STATUS --object Deprecated --mode items` |
| "What did we test the week after the Redis rollback?" | `recall "Redis rollback"` → ref → `list --around m-... --after 7d --edge end --mode timeline` |
| "What was true on 1 March?" | `recall "<topic>" --as-of 2026-03-01` or `list --subject X --as-of 2026-03-01` |
| "Show the history of how we sign JWTs" | `list --subject Auth_Service --predicate USES_ALGORITHM --mode timeline` (includes superseded items with their validity) |

`mode: count` returns `{groups: [{key, count}], total}`; `mode: timeline` renders one line per item
with `valid_from` (and `valid_to`) dates. An optional keyword router inside `recall` (`--route
auto`) may be added later if evaluation shows agents fail to call `list`; it is not part of the
contract.

## 10. Watchpoints and anchors

- **Watchpoints** fire in `context` and `recall` when `touched.entities` (or spotted seeds) match
  `on_entity_key`, `touched.files` match `on_file_glob` (core glob matcher: `*`, `?`, `**`, `[...]`,
  workspace-relative, `/`-separated), or `touched.tools` equals `on_tool`. Fired watchpoints render
  under REMINDERS with their ref; `watch.done` completes one-shot watchpoints.
- **Anchors**: an item may carry `anchor_path` (workspace-relative), `anchor_hash` (blake3) and a
  free-text `anchor_symbol`. When `recall` or `get` runs with `workspace_root` (local mode), the
  engine checks the anchors of the returned items only: path validator → `(size, mtime)` cache →
  blake3 of files ≤ 1 MiB. A changed hash marks `stale_anchor` (rendered `(file changed)`, factor
  0.7). In host mode the host may pass `anchors: [{path, hash}]` it computed itself, since the
  memory process may not see agent worktrees. `maintain anchors` sweeps all anchors of a bank. The
  earlier "Merkle / AST" wording is dropped: these are per-file content hashes.

## 11. Cost per recall (SQLite, typical)

| Step | Queries | Notes |
| --- | --- | --- |
| Entity spotting | 1 | `IN` list on `nodes_by_key` and aliases |
| Lexical | 1 | FTS5 with join filter |
| Vector | ≤ banks in view | exact scan; dominant cost above ~50k vectors |
| Graph | ≤ 2 | indexed `subject_id` / `object_id` |
| Episodes | 1 | FTS5 |
| Rules + conflict walk | 1 + ≤ 3 | |
| Watchpoints | 1 | filtering in the core |
| Anchors | ≤ k file stats | local mode only |

Budgets: [architecture §8](agent-memory-architecture.md#8-scale-envelope-and-performance-budgets).
