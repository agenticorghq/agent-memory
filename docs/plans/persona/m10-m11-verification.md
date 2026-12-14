# M10 and M11 · work order and release checks

The [design](m10-m11-architecture.md) sets the boundaries. One lead
owns integration, quality decisions, measurement and publication.
Runtime, review and independent evaluation have different owners.
The two-core worker runs only one timing workload at a time.

## Parallel work after design review

| Owner | Files and interface | Required evidence |
|---|---|---|
| Temporal reasoning, Sol high | `read/recall/chronology.rs` and its tests. Add `Selection::Observations([MemRid; 2])` for an uncertified pair. | Distinct objects and actions, paraphrase, missing and contradictory endpoints, extra distractors, window and planning controls. |
| Property evidence, Sol high | `decision/attribute.rs` and its tests. Keep `parse` and `support` interfaces. | Support and absence pairs, actual value and incidental quantity, wording changes, pending actions and wrong owner. |
| Query encoder, Sol high | `agent-memory-embed/src/granite.rs` and `granite/`. | Safe projection and attention parity at boundary widths, shape and architecture fallback, measured real-model timings. |
| Candidate scoring, Sol high | `runtime/codes/` and local unit tests. | Exact ordered output against an exhaustive oracle, filters and ties, isolated timing on dense and sparse reads. |
| Independent scenarios, Sol medium | New `docs/plans/persona/m10-independent/scenes.rs` only. | Four new believable histories, 44 original checks each. Read only the original scenario interface and validation contract. |
| API tests, Luna medium | New public tests in `agent-memory-testkit/tests/`. | Both stores, status and visible output, uncertainty and budget cuts, attribution, qualifiers and disagreement. |
| Lead | Decision ordering, conflict, ambiguity, projection, packing, load memory, integration, review and protocols. | Preserve source controls, codegen, full tests and benchmark coverage. Evaluate write and storage costs even if the primary change is read-side. |

No new production dependency, unsafe block, remote model call, fixture
matching or corpus-specific vocabulary. Keep all known histories and
existing expected outcomes unchanged. Agents report proposed changes
and tests to the lead for review. The lead commits coherent checkpoints
to `codex/persona-memory-m1-m2` and verifies the remote branch.

## Acceptance and evidence

1. **Freeze.** Verify the M7 and M8/M9 manifests and original reports.
   Hash the new histories and the unchanged scorer before opening any
   new results. Use the same scene substitution in separate disposable
   source trees for the baseline and final candidate. Confirm traces,
   model, modes, seed and input digests match. Publish strict exits and
   all misses from the first run on both. No tuning on this set.
2. **Known quality.** Compare all 880 known checks at iteration zero.
   Replay the 1,920 paired variations per backend, including projection
   checks. Inspect every loss. Keep known, paired, alternate backend and
   independent denominators separate. Repeat immediate, settled, reopened
   and vectors-off controls. Check the 35 fixed LongMemEval-S queries,
   calendar, extraction replay, corpus traces and real retrieval suites.
3. **Independent quality.** Require at least 173 of 176 with all checks
   executed, no missed mandatory rules, private or erased disclosures or
   unsupported computed spans. Count unsupported evidence across rendered
   and structured surfaces. Report refusals, empty positives, complete
   evidence, retrieval metrics at 10, token changes on matched successes,
   gains and losses by history and descriptive resampling uncertainty.
   A missing status or failed execution cannot count as success.
4. **Performance.** Real Granite 384, no reranker by default, k = 20,
   1,000 tokens. Use three matched blocks of 1,000 scheduled CLI calls
   at 25/s with pinned TLS, 60% Recall, 30% Context and 10% Capture.
   Alternate build order. Keep client waiting time, late vectors and
   errors. Repeat serial calls at 10k and 100k and the SQLite archive
   at 1k, 10k and 100k with and without embeddings. Report p50/p95/p99,
   daemon and harness peaks, logical SQLite lengths, fusion, lexical,
   capacity, fleet, query lengths and reranking separately. Targets are
   Recall p50 below 25 ms and p99 below 75 ms, small Capture p99 below
   15 ms and mixed daemon peak at most 512 MiB. Keep provisional write
   capacity targets of 2,000 and 10,000 acks/s for one and 100 agents.
5. **Reliability.** Run the [verification commands](verification.md)
   with the real model required, locked release workspace, codegen,
   engineering checks, five existing opt-ins including 50 forced kills,
   and any new opt-in probes. Report missing replay data and unsupported
   storage or network checks explicitly. Never infer power-loss recovery
   from process restarts. Validate clean source, binary hashes and branch
   before handing off.

Any unresolved gate keeps the release on hold. Preserve the engineering
branch and publish evidence even when a strict suite fails.
