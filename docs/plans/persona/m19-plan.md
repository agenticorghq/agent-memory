# M19 · Implementation and evaluation plan

[Architecture](m19-architecture.md) · [M18 assessment](m18-results.md) · [M18 scoreboard](m18-scoreboard.json)

## Freeze the comparison

* **Baseline:** Frozen M18 runtime (`a416015`, reports published at `5bb15a1`).
  Frozen M18 binaries (`agent-memory`, `agent-memoryd`, `agent-memory-bench`,
  `persona_pair`, `evidence_matrix`) are archived with SHA-256 digests before
  any M19 code edits.
* **Disclosed development histories (13 groups, 52 histories, 2,288
  checkpoints):** `fit`, `confirm`, `heldout`, `audit`, `M8/M9`, `M10`, `M12`,
  `M13`, `M14`, `M15 repaired` (SHA-256 `79caede4...`), `M16`, `M17`, and now
  disclosed `M18`.
* **Sealed M19 independent histories:** Four brand-new open-vocabulary M19
  histories authored by an isolated subagent, preflight-verified (`3/3` in
  `audit-identity-preflight.rs`, `0` overlaps across all 1,187 prior queries
  and all identifiers, Recall never executed), and pinned at commit `c54a1a0`
  (`docs/plans/persona/m19-independent.sha256`, `scenes.rs` SHA-256
  `eacc0ca0773c644888af01ac6e72458452a17dcb57d86d24238f024e42173885`).
  **Never read, inspected, or scored until M19 binaries are completely
  frozen.**

## Execution order and file ownership

| Phase | Primary files | Unit & adversarial negative tests |
| --- | --- | --- |
| 1. Unified WordNet 3.0 semantic lexicon | `tools/m19/wordnet/{generate_semantic.rs,README.md}`, `crates/agent-memory-core/src/read/recall/decision/lexicon{.rs,/semantic.rs,/semantic.bin}` | Exact irregular lemmatization, document hypernyms, synonym/derivation/troponym links, `&→!→&` indirect antonyms, sibling conflict guard (`proofer` ≠ `oven`, `red` ≠ `blue`, weekdays), embedded `LICENSE.txt` & size budget |
| 2. Optional bounded `SpanAligner` | `crates/agent-memory-core/src/read/recall/decision/semantic.rs`, `crates/agent-memory-core/src/read/recall/{mod.rs,decision.rs}` | `None` when `--vectors off` / not ready / deadline tight, strict max-call cap (`<= 4`), never overrides negation/actor/slot/siblings |
| 3. Chronology refactor | `crates/agent-memory-core/src/read/recall/chronology{.rs,/source.rs,/request.rs,/pair.rs,/roles.rs,/occurrence.rs}` | Coordinated VP dates vs subordinate `after`/`before` unverified dates, `"As of"` date frame, 2-sentence dates, open milestone-yesterday queries, generalized order/interval parsing + bijective alignment, `evidence_matrix` `order`/`interval`/`window` |
| 4. Conflict & ambiguity refactor | `crates/agent-memory-core/src/read/recall/decision/{reports.rs,reports/{attributed.rs,quantity.rs,alternatives.rs,records.rs},support.rs}` | Universal numeric/currency/ratio/unit/ordinal disagreement, negation/failure/antonym conflicts, conflict-vs-ambiguity separation, distinct-day non-conflict negatives, differentiating-qualifier `Ambiguous` |
| 5. Direct recall, linked & preference refactor | `crates/agent-memory-core/src/read/recall/decision/{place.rs,ground.rs,ground/context.rs,learned.rs,linked.rs,linked/handoff.rs,preference.rs,preference/follow_up.rs}` | Spatial storage PP vs provenance queries (`buy`/`order`), fronted adjuncts, verb particles, matched-modality `will`, single-clause & 2-clause multi-hop bridges, general preference verbs with `replaces`/`as_of`/`unless` guards, `m13-wording` `108/108` |
| 6. Testkit hygiene | `crates/agent-memory-testkit/src/latency_store.rs` | Built-in vocabulary fallback when `docs/` is absent outside source tree |

## Verification protocol

1. **Development iteration gates (strictly on disclosed suites):**
   * Unit + adversarial negative tests across all modified modules.
   * `evidence_matrix` on both `memory` and `sqlite` (`>= 1,887/1,920`, zero
     category regressions).
   * `m13-wording.rs` (`108/108`).
   * All 13 disclosed persona groups (`52` histories, `2,288` checkpoints)
     paired M18 vs M19 via `persona_pair` + `tools/m16/compare.py`, targeting
     **`≥ 98%` uniformly across cohorts (~2,250+/2,288)** with **`0`
     regressions** and **`0/572` unsupported returns**.
   * Offline/lexical controls: `memory-fit`, `memory-off 44/44`, `sqlite-off
     44/44`, `sqlite-now`, `persist`, `reopened4`, `S10 lexical`.
2. **Full pre-freeze verification (macOS + Linux Docker) & binary freeze:**
   * `cargo fmt --all -- --check`, `git diff --check`,
     `cargo run --locked --release -p agent-memory-codegen -- check`.
   * `engineering.rs` (`9/9`, every `.rs` file `<= 800` lines, CLI `<= 25`
     crates, zero `unsafe`/`regex`/`tokio` violations).
   * Full locked release Linux workspace test suite (`AGENT_MEMORY_REQUIRE_MODEL=1`,
     `--locked --release --workspace -- --test-threads=1`) + all 6 ignored
     tests + all 8 trace suites (`SQLite`, `Memory`, `SQLite --server`,
     `S7`, `S10` ×3, `S11`).
   * Freeze M19 macOS and Linux binaries and record SHA-256 digests.
3. **Single blind sealed M19 scoring:**
   * Verify `shasum -a 256 -c docs/plans/persona/m19-independent.sha256`
     (`8/8 OK`).
   * Build substituted M18 and M19 readers in isolated disposable `/tmp`
     exports replacing only `crates/agent-memory-testkit/src/persona/audit/scenes.rs`.
   * Score sealed M19 **once** with `persona_pair` + `tools/m16/compare.py`
     and retain the first run unconditionally.
4. **Paired Linux performance & memory confirmation:**
   * Paired M18 vs M19 `tools/m17/arrivals.py` + `tools/m17/summarize.py`
     (confirming Recall p99 `< 75 ms`, `0` late vectors, Capture p99 `< 15 ms`,
     warm daemon RSS `≤ 512 MiB`).
   * Paired 100k vector archive RSS check (`≤ 512 MiB`, `0` residual temp
     files).

## Release decision criteria

* **Sealed M19 quality:** `≥ 173/176` (`≥ 98%`), `0/44` unsupported returns,
  `0` missing rules, `0` forbidden evidence.
* **Disclosed regression & controls:** zero regressions across all 13
  disclosed groups (`2,288` checkpoints), `0/572` unsupported returns,
  `evidence_matrix ≥ 1,887/1,920` (both stores), `m13-wording 108/108`,
  `--vectors off` controls `100%`.
* **Performance & memory:** preserve M18 Track 1 (`≤ 512 MiB` 100k vector
  archive peak RSS) and Track 2 (`< 75 ms` Recall p99, `0` late vectors,
  `< 15 ms` Capture p99, `≤ 512 MiB` warm daemon RSS).
* **Delivery:** publish `m19-results.md`, `m19-quality.md`, `m19-quality.json`,
  `m19-scoreboard.json`, `m19-service.md`, `m19-verification.md`, update
  `START_HERE.md` and `docs/plans/persona/README.md`, clean up `/tmp/am-*`,
  and keep commits local on `m19/semantic-recall-verification`.
