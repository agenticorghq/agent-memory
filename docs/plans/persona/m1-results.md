# M1 · Initial measurements and remaining failures

**Decision.** The harness can distinguish retrieving a relevant record from delivering safe, sufficient context. These measurements do not support a 98% quality claim. They prioritize evidence eligibility, omission and clarification in [M2](m2-accuracy.md). No production retrieval or storage logic changed in M1.

## Persona results

Engine base `c61defdc937b`, release build, seed 42, settled mode, fresh stores, in-process server, real Granite multilingual 384-dimensional embeddings, no cross-encoder. Each split uses four principal profiles in one story family. Fit was repeated twice on each backend. The table counts only the first iteration. The confirmation family changes names, setting, questions, dates and distractors. The held-out split remains reserved.

| Measure | Fit, SQLite | Fit, memory | Confirmation, SQLite |
|---|---:|---:|---:|
| Authored checkpoints | 172 | 172 | 172 |
| Completed / unsupported | 160 / 12 | 160 / 12 | 160 / 12 |
| Execution errors / blocked | 0 / 0 | 0 / 0 | 0 / 0 |
| Met all expectations / completed | 100 / 160 | 100 / 160 | 96 / 160 |
| All primary evidence at 10 | 64 / 64 | 64 / 64 | 60 / 64 |
| Primary recall at 10 | 1.0000 | 1.0000 | 0.9688 |
| Precision at 10 | 0.3479 | 0.3479 | 0.3417 |
| F1 at 10 | 0.4597 | 0.4597 | 0.4493 |
| NDCG at 10 | 0.9466 | 0.9466 | 0.9271 |
| MRR at 10 | 0.9375 | 0.9375 | 0.9219 |
| Complete snippet groups | 16 / 16 | 16 / 16 | 16 / 16 |
| Injection on all absent probes | 40 / 44 | 40 / 44 | 40 / 44 |
| Injection on ordinary near misses | 12 / 12 | 12 / 12 | 12 / 12 |
| Empty negatives without an explicit decision | 4 / 44 | 4 / 44 | 4 / 44 |
| Explicit abstentions | 0 | 0 | 0 |
| Mean reported Recall tokens | 285.25 | 285.25 | 306.96 |

Explicit abstention precision is undefined. No logical ranking changed in either fit repeat. Both stores used identical fixture hashes. Repeating the same family cannot establish statistical generalization. These samples are too small for a reliable estimate of a 1% false-positive rate. Eligibility controls, missing capabilities and policy checks are included separately from positive retrieval metrics.

| Completed expectation checks | Fit | Confirmation | Interpretation |
|---|---:|---:|---|
| Facts and preferences | 16 / 16 | 16 / 16 | Includes explicit replacement and a compatible preference. |
| Temporal | 32 / 32 | 32 / 32 | Evidence for event order, duration and relative time. No generated answers were scored. |
| Multi-hop | 4 / 4 | 0 / 4 | The confirmation top ten omitted a required record for the partner's duty. |
| Ambiguity and conflict | 0 / 8 | 0 / 8 | Both alternatives appeared. An explicit decision was missing. |
| Ordinary absence | 0 / 12 | 0 / 12 | Every unanswered near miss received factual results. |
| Identity and touch reminders | 12 / 12 | 12 / 12 | Context included the rule and identity. The touch controls behaved as expected. |
| Future evidence and current control | 0 / 8 | 0 / 8 | Four past reads contained a later episode. Both probes also check stronger current-rule delivery. |
| Source eligibility | 12 / 24 | 12 / 24 | Injected summaries appeared with both settings. Tool evidence appeared with untrusted disabled. |
| Person removal | 4 / 12 | 4 / 12 | Pre-removal controls succeeded. Current and historical reads still found pseudonymized content under the stronger removal test. |
| Hook handling | 4 / 8 | 4 / 8 | Sanitization passed. An unrelated query still retrieved facts. This does not imply the excluded command text was exposed. |
| Capture size | 16 / 24 | 16 / 24 | In-limit controls survived. All eight 262145-byte inputs were accepted with a shortened final message. |

The twelve unsupported observations per split are three capabilities repeated across four profiles. These are selection by knowledge revision, time-triggered commitments and a harness-controlled leased-job race during erasure. An ordinary engine-only run adds two unsupported raw-hook probes per profile. An in-memory store cannot be reopened.

## Scale and consistency

Each row here uses one fit profile, seed 42, with 43 distinct checkpoints. The foreground story is identical. The older archive grows from unrelated and domain-adjacent writes. The standard size series is vector-off. The separate real-model rows show why these conditions must stay distinct.

| Background writes | Vectors | Complete primary | NDCG at 10 | Injection | Benchmark peak RSS, MiB |
|---:|---|---:|---:|---:|---:|
| 0 | Off | 16 / 16 | 0.9192 | 9 / 11 | 24.0 |
| 1,000 | Off | 16 / 16 | 0.8754 | 9 / 11 | 27.4 |
| 10,000 | Off | 16 / 16 | 0.8738 | 9 / 11 | 64.8 |
| 100,000 | Off | 15 / 16 | 0.8617 | 9 / 11 | 366.1 |
| 1,000 | On | 16 / 16 | 0.8908 | 10 / 11 | 399.4 |
| 10,000 | On | 16 / 16 | 0.8822 | 10 / 11 | 432.3 |

At 100k the `cross-session-handoff` query retained the assignment but lost the partner's duty. Complete primary coverage fell 6.25 percentage points, more than the proposed one-point limit. This is one missed checkpoint in a single story. The vector-enabled persona series was run through 10k only. A 100k hybrid quality result remains open. The separate 100k hybrid loopback check below measures speed on a synthetic store.

The 100k vector-off run had 30 Recall probes with in-process p50 / p99 of 3.16 / 7.55 ms and a mean of 176.3 estimated tokens. At 10k with real vectors the same probe count gave 27.17 / 51.63 ms and 282.47 tokens. These samples include a mix of historical and current calls. Their small size and shared CPU make the tails provisional.

Immediate mode on memory and SQLite and reopened SQLite each completed 40 cases, with three unsupported, 26 passing and 14 failing. With vectors off, immediate primary NDCG was 0.9539 and settled/reopened was 0.9192. The benchmark process includes the authored archive and mappings. Use daemon measurements for product RSS. Persona replay prioritizes evidence quality, waits for eligible vector work before graph expansion and uses a 10-second recall deadline. Its call timings are diagnostic, particularly on the shared runner.

## Legacy controls

The controls use the same subsets and definitions as Phase 0. The legacy score definitions remain unchanged. Keep their denominators separate from the new group-based persona scores.

| Control | Phase 0 | M1 |
|---|---:|---:|
| All suites on memory, SQLite and in-process server, per run | 7,237 pass, 0 fail, 61 skipped | Same on each, with the same gate results |
| P1b S7 / S11 | 82 / 122 pass | Same |
| P1b S10, model on, both backends | 53 pass, 1 fail | Same |
| P1b S10, model off, SQLite | 54 pass | Same |
| Calendar, all / expected past dates | 80 / 96 and 56 / 72 | Same |
| Recorded extraction | 20 / 20 missing recordings | Same, fidelity unmeasured |
| LongMemEval-S sample, complete at 10 | 28 / 30 | Same |
| LongMemEval-S sample, negative nonempty | 5 / 5 | Same |
| LongMemEval-S sample, recall / NDCG / MRR / F1 at 10 | 0.9722 / 0.8302 / 0.7883 / 0.2562 | Same |
| Candidate recall at 50, real 10k prefix, sentence / NQ | 0.9963 / 0.9953 | Same |
| BEIR NQ, 100k passages, 3,452 queries, NDCG / recall at 10 | 0.5297 / 0.7432 | Same |

The LongMemEval-S sample uses 30 scored and five absence questions, cached embeddings checked against the real model, k=20 and 1,000 tokens. The mean pack was 966.7 tokens on scored queries. The S10 failure is the existing real-vector hook relevance case. Recorded extraction and trace commands can return success despite failed rows. Inspect their reports.

### Performance controls

The benchmark-only change cannot explain a product speedup. Run-to-run variance is visible on the two-vCPU shared VM, including changes in the disk sync time. These are control observations, without a claim of improvement or an SLA pass.

| Existing benchmark | Phase 0 | M1 |
|---|---:|---:|
| Synthetic 10k lexical p95, frequent / mixed / rare, ms | 7.39 / 0.76 / 0.66 | 7.07 / 0.67 / 0.60 |
| Real 10k, 1,000 tokens, no reranker p50 / p95 / p99, ms | 25.6 / 33.4 / 40.9 | 24.5 / 30.1 / 40.6 |
| Real 10k, 1,000 tokens, fast reranker p50 / p95 / p99, ms | 41.7 / 52.9 / 57.2 | 39.8 / 52.4 / 85.8 |
| Capacity, one agent and 16 clients, acks/s | 5,376 | 6,149 |
| Capacity, 100 agents and one writer each, acks/s | 2,266 | 3,196 |

Frequent-only lexical p95 remains above its 3 ms control budget. The 100-agent run remains below the reference target of 10,000 acks/s. The fast reranker exceeds the proposed 75 ms p99 in this run.

### Client and daemon smoke checks

The official network-namespace test could not create an isolated namespace. The comparison below used a real CLI and pinned local TLS daemon on loopback, with synthetic store contents and real query embeddings. Each cell has 200 sequential calls in a warm process. Novel queries were then repeated in the same order. Times in this table use the Phase 0 percentile index, floor(n × p) capped at n − 1. This differs slightly from the persona report's nearest-rank estimator.

| Operation | Phase 0 p50 / p95 / p99, ms | M1 p50 / p95 / p99, ms |
|---|---:|---:|
| 10k novel Recall | 30.47 / 37.26 / 41.83 | 30.65 / 39.37 / 74.94 |
| 10k repeated Recall | 7.79 / 8.75 / 9.89 | 8.30 / 10.55 / 18.40 |
| 100k novel Recall | 36.17 / 43.85 / 64.91 | 34.82 / 47.74 / 64.08 |
| 100k repeated Recall | 15.07 / 19.19 / 28.84 | 15.12 / 20.56 / 29.41 |
| 100k full Context | 1.70 / 2.49 / 2.96 | 1.75 / 2.23 / 5.88 |
| 100k unchanged Context | 1.66 / 1.83 / 1.96 | 1.74 / 1.97 / 4.85 |
| 100k two-message Capture | 3.49 / 5.82 / 8.67 | 4.08 / 10.94 / 26.77 |

All 2,000 measured loopback calls completed. One 10k novel Recall recorded a late branch. The 100k run had no late branches. The 100k novel median remains above 25 ms. Capture p99 exceeds the proposed 15 ms budget in this run. Mean 100k Recall pack size was 681.13 estimated tokens against 682.10 before. Full and matching-tag Context reported 131 and 47 tokens respectively. Daemon high-water RSS was about 402.5 MiB at 10k and 494.9 MiB at 100k against 432.4 and 491.7 MiB before.

The separate 100-call Remember test at 100k recorded 4.19 / 6.32 / 11.21 ms over loopback TLS, against 4.45 / 7.81 / 11.40 ms before. The separate fusion sweep recorded 0.96 / 1.24 / 1.58 ms for fusion and packing, against 0.97 / 1.27 / 1.80 ms. One call crossed the fusion cutoff.

## Workspace and environment

The final serial workspace command was `cargo test --release --locked --workspace --no-fail-fast -- --test-threads=1`. Its 757 passes, one failure and five ignored tests compare with 736 passes, one failure and five ignored at Phase 0. All 21 new persona tests passed. The nine engineering tests, including the file-size and unsafe allowlist checks, and `agent-memory-codegen check` passed. The normal four-cycle crash test passed. The separate 50-cycle crash test also passed with nine agents, 127,329 acknowledged writes and 202,868 presence checks across restarts. No acknowledged write was lost or duplicated.

The existing token-cache test at `crates/agent-memory-server/tests/token_cache.rs:42` failed in both runs and when retried outside the sandbox. A direct, non-secret kernel keyring probe returned EPERM. The CLI's generic cache lookup can find a runtime-file fallback, which the test treats as proof that the keyring accepted the token. The separate fallback test passed. Leave the keyring-success path unverified pending a capable runner. An offline replay assertion also failed once under competing load. The complete offline suite passed on its own and in the final serial workspace run.

The official namespace check, block-device fault tests and LazyFS injection could not run here. The runner denied network namespace creation, lacked a device-mapper setup and had no mounted LazyFS. These remain open. No live extraction credentials or spend were used. The recorded extraction cache lacked all 20 requested responses.

The [machine-readable baseline](m1-baseline.json) contains fixture hashes, counts and failure IDs. See the [command and scoring guide](m1-evaluation.md) and [verification runbook](verification.md) for reproduction and interpretation.
