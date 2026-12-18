# M2 · Evidence and revision

The [design](m2-accuracy.md) describes the target. This record distinguishes changes in the engine from open measurements and proposed follow-up work. [M1](m1-results.md) is the comparison point.

## What changed

- **Intake.** Capture validates the whole message batch and rejects oversized decoded or redacted UTF-8 text. It never silently shortens a message. The episode limit is 262,144 bytes of message text. Extraction validates offered message sequences, authors and source fingerprints again at submit. Unsupported candidates and candidates below 0.5 confidence get an explicit rejection in the receipt. SQLite reserves the proposed state for rules. A staged fact without a trajectory would have no review path. The original source remains available for review subject to erasure.
- **History.** A Recall response includes a store-scoped knowledge revision. Pair it with `as_of` to distinguish a claim effective last Tuesday from a correction learned on Friday. The existing receipt and event counters keep their meanings. SQLite migration 0010 adds sparse metadata and closed assertion versions. Pre-existing rows start at the migration cutover. The in-memory backend uses transaction undo. Bounded corrections restore unaffected tails with lineage. Purging the original also removes the restored assertions.
- **Scope.** Automatic retrieval rejects injected, ineligible, future and erased episode material. Tool and external message snippets require explicit opt-in. The legacy trust default for other memories is unchanged. Current rules and erasure always apply. Ref batches resolve and authorize before any deletion. Historical revision selection does not bypass today's privacy checks.
- **Selection.** Current recall combines the existing lexical and vector lists with bounded relational evidence. Long lexical requests select rare matched terms after probing document counts. A name with multiple identities requests clarification unless an explicit identity selects one of them. Support checks distinguish `answerable`, `abstain`, `conflict` and `ambiguous`. They do not predict the probability that a downstream model will answer correctly.

## Comparability and review

The M1 cases retain their gold labels. The historical checkpoint now passes the actual revision returned before a correction, with the same effective date as the later current-knowledge query. It used to be unsupported. Scheduled delivery and stale work after erasure are still unsupported in this milestone.

In the first candidate, 164 of 164 executable fit checks passed per backend. Four of 164 SQLite confirmation checks injected an unrelated preference on a short multiword lookup. The follow-up requires corroboration beyond one shared term for short keyword queries unless semantic similarity is strong. The independent regression uses a garden plant and a garment. Confirmation has therefore informed development. It is not a held-out estimate.

Two S3 legacy checks failed on both stores and through the server in the initial run. Their clock was 09:06 UTC and the episode occurred at 10:00 UTC. The revised trace keeps the original query at 09:06 as a negative control, advances to exactly 10:00 and checks both original rankings with unchanged evidence IDs. Counts for this trace must be compared separately. The prior fixture and engine remain reproducible at `a560825`.

The token-cache test now probes kernel keyring availability with a transient non-secret value. If the kernel denies that operation, it requires the runtime fallback file and mode 0600. Both branches verify reuse, expiry, logout and no token in persistent files or CLI output. Only a host with working keyrings can exercise the kernel-backed branch.

## Boundaries for callers

An explicit revision selects bounded historical search even when it equals the current revision. The newest 4,096 eligible records by row ID are scanned. The `knowledge_window` warning means earlier matches could be missing. Historical search uses assertion terms and claim endpoints. It disables current vector and graph expansion, personalized feedback, relationships and watchpoint reminders. Alias resolution is current. Portable JSON export and import begin a new history. Restoring an old detached backup requires reconciling later erasures outside the backup.

Direct identifiers, authored messages and derivative links support erasure. An unattributed note with no identifiable name cannot be reliably assigned to a person. Forgetting a fact by ref retains its source, so later fresh extraction from that source can derive another assertion. Use the person erasure operation for personal data. Named time zones and arbitrary locale-specific expressions remain outside the date resolver. The calendar replay is separate from live extraction.

## Quality results

Same seed 42, four profiles per split, settled mode, in-process server, real Granite embeddings and no cross-encoder. Each count uses the first iteration. Repeating fit produced no logical ranking changes on either store. Confirmation ran on SQLite. The table excludes the unsupported checkpoints from the executed denominator and reports them separately.

| Metric | M1 fit | M2 fit | M1 confirmation | M2 confirmation |
|---|---:|---:|---:|---:|
| Executed checks passing | 100/160 | 164/164 | 96/160 | 164/164 |
| Unsupported | 12 | 8 | 12 | 8 |
| Complete primary evidence at 10 | 64/64 | 68/68 | 60/64 | 68/68 |
| Complete episode evidence at 10 | 16/16 | 16/16 | 16/16 | 16/16 |
| False factual injections among absent queries | 40/44 | 0/44 | 40/44 | 0/44 |
| Primary precision / recall at 10 | .3479 / 1 | .3373 / 1 | .3417 / .9688 | .3373 / 1 |
| Primary F1 / NDCG / MRR at 10 | .4597 / .9466 / .9375 | .4495 / .9603 / .9412 | .4493 / .9271 / .9219 | .4495 / .9494 / .9265 |
| Mean SQLite Recall tokens, all decisions | 285.25 | 197.64 | 306.96 | 214.24 |
| Mean SQLite Recall tokens, answerable gold | 250.4 | 259.8 | 273.5 | 283.0 |

The mean falls when the engine withholds irrelevant material. Positive packs got larger and precision fell. M3 should reduce repetition without losing support. Four profiles drawn from one story family do not establish population accuracy.

For an offline check, count only the 72 answerable and 44 absent Recall questions. For each status, estimate the probability of answerable gold as (fit positives + 1) / (fit observations + 2). Freeze that mapping and evaluate the first confirmation iteration. The two bins give Brier 0.000293 and weighted absolute calibration error 0.016634. This is a diagnostic of the decision on related stories, not a confidence score for general answers. With zero injections in 44 negatives, a descriptive two-sided 95% Wilson interval still reaches roughly 8%. Correlation among profiles further limits interpretation.

| Archive, one profile | Executed checks | Complete primary at 10 | NDCG at 10 | Process peak KiB |
|---|---:|---:|---:|---:|
| 10k, vectors off | 41/41 | 17/17 | .8926 | 73,940 |
| 10k, real vectors | 41/41 | 17/17 | .9014 | 450,036 |

The earlier M2 candidate also passed 41/41 at 100k with vectors off. Its 17/17 primary groups
included both hops of the handoff missed at M1 (15/16). NDCG was .8926 and peak usage was
412,968 KiB for the full benchmark process. This diagnostic preceded the final
identity and migration refinements. The 100k latency measurements below use the integrated build.

## Regression and cost controls

| Control | M1 | M2 |
|---|---:|---:|
| Legacy steps passed per store and through server | 7,237 | 7,238 including the added negative |
| Failed / skipped per legacy run | 0 / 61 | 0 / 61 |
| S10 model on, both backends | 53/54 | 54/54 |
| Calendar controls / dated subset | 80/96 and 56/72 | 96/96 and 72/72 |
| LongMemEval-S complete at 10, positives | 28/30 | 28/30 |
| LongMemEval-S nonempty at 10, negatives | 5/5 | 5/5 |
| LongMemEval-S recall / NDCG / MRR / F1 at 10 | .9722 / .8302 / .7883 / .2562 | .9722 / .8302 / .7883 / .2562 |
| BEIR NQ on 100k passages, 3,452 queries, NDCG / recall at 10 | .5297 / .7432 | .5297 / .7432 |
| Code recall at 50 on 10k vectors, sentences / questions | .9963 / .9953 | .9963 / .9953 |
| Synthetic frequent / mixed / rare lexical p95, ms | 7.07 / .67 / .60 | 8.64 / .74 / .62 |
| Real 10k, 1,000 tokens, no reranker p50 / p95 / p99, ms | 24.5 / 30.1 / 40.6 | 25.1 / 30.3 / 55.5 |
| Real 10k, fast reranker p50 / p95 / p99, ms | 39.8 / 52.4 / 85.8 | 40.7 / 52.8 / 72.9 |
| 100 agents, 1 writer each, acknowledgments/s | 3,196 | 2,884 |

On LongMemEval the missed records were three of six required turns in a multi-session question and one of three in a preference question. All five unanswerable probes still retrieved results. The engine is not reliable enough to treat any nonempty result as an answer. Recorded extraction still lacks 20 of 20 responses. No paid provider was used.

The first integrated release workspace run had 789 passes, one failure and five ignored tests. The managed model reload took 2.695 s under concurrent load. The unchanged test passed at 571 ms in isolation against its 2 s limit. The full rerun passed 790 tests with zero failures and five ignored. The regular crash loop, engineering checks, generated schema comparison and fixture validator passed. Namespace isolation, the block-device setup and mounted LazyFS are still unavailable here.

## Process boundary

The namespace-free comparison uses the [same TLS loopback procedure](verification.md) as M1. Values show p50 / p95 / p99 in milliseconds over 200 sequential calls in a warm daemon. Novel queries run before repeats. Synthetic contents and real query embeddings are distinct from the 10k Wikipedia probe above.

| Operation | M1, 10k | M2, 10k | M1, 100k | M2, 100k |
|---|---:|---:|---:|---:|
| Full Context | 1.91 / 2.63 / 5.61 | 1.73 / 1.98 / 4.17 | 1.75 / 2.23 / 5.88 | 1.82 / 2.75 / 5.73 |
| Matching ETag | 1.69 / 3.88 / 5.23 | 1.81 / 2.04 / 2.35 | 1.74 / 1.97 / 4.85 | 1.80 / 1.93 / 2.42 |
| Novel Recall | 30.65 / 39.37 / 74.94 | 30.30 / 39.52 / 90.11 | 34.82 / 47.74 / 64.08 | 35.72 / 43.46 / 51.02 |
| Repeated Recall | 8.31 / 10.55 / 18.40 | 7.96 / 10.15 / 29.62 | 15.13 / 20.56 / 29.41 | 14.91 / 17.98 / 21.47 |
| Two-message Capture | 3.48 / 6.40 / 18.84 | 3.47 / 5.43 / 10.92 | 4.08 / 10.94 / 26.77 | 3.54 / 5.35 / 10.99 |
| Mean Recall tokens | 683.57 | 720.18 | 681.13 | 719.64 |
| Daemon peak KiB | 412,148 | 419,696 | 506,756 | 529,556 |

M2 had no failed calls in these loops. Four 10k novel vector branches missed their cutoff. The standalone fusion and packing test across store sizes went from 0.96 / 1.24 / 1.58 ms to 1.05 / 1.43 / 1.90 ms. At 100k a separate 100-call Remember test over TLS went from 4.19 / 6.32 / 11.21 ms to 4.03 / 7.66 / 7.94 ms. The performance pass should measure query embedding, candidate selection, privacy checks and memory growth before increasing candidate budgets.
