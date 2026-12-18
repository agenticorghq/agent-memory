# M2 · Accuracy, evidence and belief revision

**Proposed design.** Start after the [M1 report](m1-evaluation.md) has been reviewed. The lead signs off on source authority, migration and the meaning of abstention. Keep the existing interfaces authoritative until the corresponding IDL change ships. Paths below are relative to `crates/agent-memory-core/src/` unless stated otherwise.

## Why this order

The audit reproduced a future episode in a past read, tool text with untrusted evidence disabled, injected text in snippets, and a successful capture with a final zero-byte message after 256 KiB. A ranker can put an ineligible result first. Fix eligibility and intake before fitting relevance. The 35-question LongMemEval-S sample found every required turn at rank 10 for 28 of 30 positives but returned results on all five negatives. It is a debugging sample. Freeze a larger independent set for selection and confirmation.

```mermaid
flowchart TD
    W[Validate complete input] --> T[Commit source, revision, receipt and work]
    T --> L[Lease extraction or linking work]
    L --> V[Validate evidence and compare lease, privacy epoch and source revision]
    V --> A[Apply assertion versions and provenance atomically]
    Q[Caller, scope, effective time T and revision K] --> E[Eligibility predicate]
    A --> E
    E --> G[Lexical, vector, graph and episode candidates]
    G --> R[Fusion, collapse and optional local rerank]
    R --> S[Support decision and pack]
    S --> F[Current rules and final authorization check]
    F --> O[Typed results, rendered text and cache]
```

## M2.1 · Protect intake and every read path

**Sol medium** owns `write/capture.rs`, `capture_events.rs` and boundary tests. The [current ingestion contract](../../agent-memory-ingestion.md#4-capture-and-episodes) allows a character-boundary cut and specifies 256 KiB after redaction. Today the loop cuts each message to the remaining bytes before redaction, then subtracts the transformed length. The resulting success can hide a lost suffix.

**Proposed contract change for lead review.** Retain 1–200 messages per episode. Reject an oversized episode as a whole. Use checked addition over the UTF-8 bytes of decoded message text only, excluding metadata and framing. Independently enforce a 262144-byte ceiling on the sum before processing and on the sum after complete redaction and sanitization. This intentionally rejects a raw oversize episode even if redaction would shrink it. An in-limit input that expands past the storage limit also gets an explicit size error. Apply transport and request limits separately. Update the ingestion and interface specifications with the implementation and document client compatibility.

Validate the entire batch before storing anything. At 262143 and 262144 bytes preserve the final marker after the documented transformations. At 262145 reject atomically with a stable size error and no event, extraction job or success receipt. Test plain ASCII, multibyte tails, length-changing redactions, a bad second event, retry and SQLite restart. Keep rate limiting and sanitization. Never auto-split a turn.

**Lead** owns a shared internal `ReadScope` with agent, authorized principal, source permissions, privacy generation, T, K and include flags. Read K and the data from the same snapshot. **Sol medium** applies the approved predicate to `read/{recall,about,about_sources,get,relations,context,walk}`, both stores' `episode_search.rs`, projection readers and every snippet expansion. Enforce it before candidate limits where supported, refill from bounded windows elsewhere, and return a degradation marker on exhaustion. Verify it again before rendering and serving a cached response. Permission or generation drift discards the result and permits at most one restart. Raw admin search and export retain their own explicit authorization.

| Candidate | Required for evidence |
|---|---|
| Assertion, alias, relation or mention | Authorized and unerased now, valid at T and visible at K. Check every hop. |
| Episode / neighbor | Occurred by T and recorded by K. Validate each message, including both neighbors, before clipping. |
| Injected host summary | Exclude from evidence even with untrusted enabled. Keep separately authorized inspection possible. |
| Tool / external source | Require both source access and the untrusted opt-in. Never use as an instruction. |
| Derived fact or highlight | Live, permitted support. Recompute from eligible sources or withhold the derivative. |
| Mandatory rule | Use current authorized policy even on historical queries. Do not rank it with facts. |

Exercise the Jan 2 query against a Jan 3 episode, with a matching current control. Test episodic lookup off, allowed tool content on, mixed-trust adjacent messages, typed and rendered output, About, Context, cached reads and two tenants with identical names. Filtering a final string alone fails this gate.

## M2.2 · Make history reproducible

Today `model/memory.rs` carries a valid interval and a recording instant. `pipeline/link.rs` can close the preceding interval. That edit cannot reconstruct the old belief by itself. Use a monotone, per-agent commit revision allocated in the store write transaction. Commit order breaks wall-clock ties. Allow an optional knowledge revision K in the approved read schema. Default to the latest committed revision and default T to the request clock. Reject an unknown, foreign or unavailable revision. A wall clock alone cannot select a revision.

**Lead** specifies the storage port in `storage.rs` and the migration in `migrations/sqlite/store/`. **Sol medium** implements each backend against shared conformance tests. Add an assertion-version relation with stable logical ref, version ID, canonical subject, predicate, dimension, typed value, valid interval, known interval, confidence, trust and source refs. Keep the original assertion and immutable evidence. Link versions with explicit supersession, support or contradiction edges. Index by slot and open revision, and by source for invalidation. Retain the current-row projection for existing readers during rollout.

```text
eligible = valid_from <= T < valid_to  AND  known_from <= K < known_to
open ends = infinity
slot = (agent, subject, predicate, dimension)
```

Under the existing writer lane, load overlapping live versions of the same slot. For an authorized replacement over [a,b), close each old knowledge interval at the new revision. Copy its unaffected left and right valid fragments into the new revision, omit zero-width segments, then insert the replacement. Update edges, projection, receipt, invalidations and work together. A retried operation key returns its receipt. A different payload under the key is a conflict. An equal-value assertion can add independent evidence without duplicating a fact. Do not infer exclusivity from cosine similarity.

| Input | Resolution |
|---|---|
| Explicit correction by authorized equal or higher authority, or verified single-valued predicate | Split the affected interval. Suppress stale current rows before scoring. |
| Weaker conflicting source | Retain its lineage as a contradiction. Never overwrite the stronger assertion. |
| Two incompatible values of equal authority with no reliable order | Keep an unresolved conflict, expose only authorized alternatives and ask for clarification. |
| Compatible preferences such as tea and cycling | Preserve both. Only an explicit replacement or a common exclusive dimension closes one. |
| Two people called Alex | Keep distinct candidates. Merge on confirmed identity, preserve reversible alias history and refuse ambiguous traversal. |

**Worked fixture.** On Jan 1 at K=10 the person lives in Lyon. On Jan 5 at K=20 a verified correction says Paris from Jan 3. Use UTC midnight in 2025.

| Effective time | K=10 | K=20 |
|---|---|---|
| Jan 2 | Lyon | Lyon |
| Jan 3 exactly | Lyon | Paris |
| Jan 4 | Lyon | Paris, with a later correction indicator |

A Jan 4 answer must not quote the Jan 5 episode. After erasure all six reads withhold the affected data. Also test a bounded correction inside an interval, out-of-order arrival, same-millisecond commits and crash before commit. Both stores must produce the same logical versions.

**Migration and recovery.** Backfill existing rows at a recorded cutover revision. Mark earlier knowledge snapshots unavailable unless an authenticated log can reconstruct them. Resume backfill by stable ID, verify row counts, lineage, non-overlap and shadow reads, then change readers. Reject old writers after cutover. Roll back ranking via configuration. On a storage fault use a compatible reader or a verified checkpoint plus committed writes and the latest erasure ledger. Reverting to pre-erasure data is forbidden.

## M2.3 · Extract less, verify more

**Sol medium** works in `ingest/{input,schema,worker,validate,apply}.rs` and `crates/agent-memory-extract/src/`. Preserve claim, renew, submit and fail. Reuse the bounded worker pool and validator. Batch adjacent turns within a token cap, exclude secrets and injected summaries before prompting, and cache by authorized source digest, revision, profile, model, schema and privacy generation. Record input and output tokens per accepted assertion. Never invoke a remote model from a read.

Require one assertion per change with source episode, message sequence and supporting span. Distinguish speaker, subject and person mentioned. Resolve aliases by stable IDs or a unique verified scoped alias. Keep low-confidence candidates pending. Normalize relative dates using the source timestamp, named time zone and locale. Preserve original precision and offset. Leave ambiguous dates unresolved. Compute ordering, elapsed duration and changes from eligible endpoints. Test DST folds, month boundaries, quoted speech, tentative plans, negation, corrections and unsupported rule promotion. A lease, source or privacy mismatch at apply time discards the result. See [M4](m4-hygiene.md) for stale work.

Score span support precision, assertion recall, false merges, false supersessions, dates and cost separately. Use independently annotated recorded responses and an untouched confirmation set. Missing recordings are blocked measurements. No paid runs are implicit.

## M2.4 · Separate relevance from confidence

**First diagnostic.** Use the [M1 size commands](m1-evaluation.md#run-it) with seed 42. Compare the `cross-session-handoff` result at 10k and 100k on SQLite with vectors off. M1 kept the partner assignment but lost the second session’s duty at 100k. The confirmation family also lost that hop with real embeddings. On fit data, trace whether the second record first disappears at candidate generation, expansion, scoring, collapse or packing. Add a new independent relationship example before changing the algorithm. Never key a product decision to a fixture ID or a story term.

**Lead** freezes the selection procedure. **Sol medium** works in `read/recall/{mod,rank,graph,episodes,temporal,rerank,pack}.rs`. Keep lexical BM25, centered binary candidates with exact rescoring and bounded graph expansion. Preserve the existing vector-off degradation for historical reads until a version-aware index proves parity. Allow at most two eligible relational hops initially, with per-seed caps, visited sets, edge provenance and time checks. Expand snippets only around valid evidence. Preserve distinct supporting hops on collapse.

Start with current weighted reciprocal rank fusion and its trust, confidence, time, salience and activation factors. Compare one change at a time. Rerank only an uncertain head when the local model fits the deadline. Preserve raw model margins for calibration. A reassigned fused display score is not a probability. Fit a small monotone calibrator on fit personas using lexical coverage, independent channel agreement, reranker margin, exact entity/time match and completeness of support. Validate reliability bins, Brier score, false injection and missed positives per mode and language on confirmation personas. Do not learn from the locked split.

| Decision order | Proposed behavior |
|---|---|
| Authority denies, erasure, or no eligible evidence | Withhold facts. Avoid disclosing whether a denied record exists. |
| Ambiguous subject or unresolved contradiction | Return clarification or conflict, with permitted evidence only. |
| Insufficient support or calibrated probability below 0.80 | Abstain and return no speculative snippets. |
| 0.80 to below 0.98 | Qualify explicitly. Require citations. |
| At least 0.98 and all required support present | Return supported facts and revision-aware citations. |

These thresholds are initial experiments. Freeze thresholds on confirmation data before evaluating held-out personas. If a modality lacks calibration, expose degraded confidence. Preserve current rules through every decision.

## Exit and handoff

The [common gates](README.md) apply. Require zero privacy, future-evidence, silent-loss and mandatory-rule violations. Proposed held-out goals are at least 98% complete evidence, 99% current facts and preference updates, 98% date normalization, 97% multi-hop coverage and at most 1% factual injection on absent queries. Publish absolute counts, uncertainty and category misses. Do not substitute retrieval for answer correctness. Hand M3 the approved scope, status, citation and invalidation types. If a quality target is missed, retain the failing cases and review before changing the next layer.
