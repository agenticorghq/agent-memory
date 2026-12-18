# M5 · Local latency, throughput and resource limits

**Proposed design.** Profile after [M4](m4-hygiene.md) on the real policy and retention path. Keep accuracy, authorization, privacy, provenance and durable acknowledgment as constraints. Standard Recall means a warm process and open store, a previously unseen query, all normal local hybrid branches eligible, k=20, 1,000 estimated tokens and rendered text. Publish repeat queries, cold process, historical reads, deep budgets and degraded runs separately. No remote model is allowed on a read.

## Where the time went

Phase 0 used two shared vCPUs. The CLI results below used local TLS and synthetic stores with real query embeddings, 200 sequential calls per cell. They include process and transport overhead. The 10k scale run used real Wikipedia vectors and 300 NQ queries in-process. Conditions differ and cannot be subtracted to infer a network cost.

| Operation | Baseline p50 / p95 / p99, ms | Proposed p50 / p99, ms |
|---|---:|---:|
| CLI Recall, 10k, novel | 30.47 / 37.26 / 41.83 | <25 / <75 |
| CLI Recall, 100k, novel | 36.17 / 43.86 / 64.91 | <25 / <75 |
| CLI Recall, 100k, repeated | 15.07 / 19.19 / 28.84 | ≤16 / <40 |
| Context, 100k, full | 1.70 / 2.49 / 2.96 | ≤3 / ≤10 |
| Context, 100k, matching tag | 1.66 / 1.83 / 1.96 | ≤2 / ≤8 |
| Capture, 100k, small two-message turn | 3.49 / 5.82 / 8.67 | ≤5 / ≤15 |
| 10k real corpus, 1,000 tokens, no cross-encoder | 25.6 / 33.4 / 40.9 | <25 / <75 |

The 10k real-corpus run spent 17.8 ms median waiting for embedding. Adding the fast cross-encoder moved the rendered median to 41.7 ms. The 100k novel median needs over 11 ms of savings. Reusing an identical query will not establish that gain. Phase 0 daemon high-water RSS was about 432 MiB at 10k and 492 MiB at 100k. Proposed steady workload ceilings are 450 and 512 MiB respectively, measured at the daemon. Measure model load, index rebuild, CLI and the benchmark process separately.

## M5.1 · Establish a trustworthy profile

**Luna medium** adds measurements only in `apps/agent-memory-bench/src/{scale,capacity,fleet,e2e/}` and testkit. **Lead** reviews trace overhead and controls. Record the base commit, lockfile, binary profile, CPU features, memory limit, storage and sync mode, model hashes, thread counts, cache state, request mix, concurrency and temperatures where available. Pin the corpus, order, embeddings, arrival schedule and answer set. Use identical machines for paired comparisons.

```text
CLI / SDK -> local transport -> authorize and open snapshot
                                |-> submit query embedding -> binary scan -> exact vectors
                                |-> resolve seeds and rules -> lexical and bounded graph
                                |-> eligible episode work
                             join by deadline -> fuse -> optional rerank -> pack -> release
```

Instrument queue time separately from compute, I/O, lock holds, cancellation, stale retries and bytes copied. Collect sampling profiles and allocation counts from a profiling build. Prove the result with normal release binaries. Use native sampling where available and in-process spans otherwise. Attribute the critical path across parallel spans. Do not add independent percentiles.

For the reference run use at least 1,000 measurements per cell, three interleaved baseline/candidate pairs and a warm-up excluded from percentiles. Use fixed-arrival mixed traffic as well as closed-loop tests. Report successes, timeouts, dropped branches, fallback counts and scheduled-to-completion latency. Show confidence intervals across runs. Keep 200-call smoke results explicitly provisional. The network-namespace harness and loopback TLS are distinct measurements.

## M5.2 · Reduce embedding wait first

**Sol medium** owns `crates/agent-memory-core/src/{runtime/query_pool,read/recall/mod}.rs` and `crates/agent-memory-embed/src/`. Try each change independently.

1. Compare existing early embedding with the default. Submit after authorization as soon as the query is canonical, overlap CPU work with lexical, trusted seed resolution and rule checks, and skip embedding for ineligible historical requests. Coalesce identical in-flight work only inside a permitted cache scope.
2. Scope cached embeddings by tenant, privacy generation, purpose, exact normalized query, tokenizer/model hash and truncation policy. Bound bytes and age. Cancel abandoned queued work where safe. Never reuse a full response across callers or generations.
3. Sweep threads, input length and model batch policy. Reserve foreground capacity and let ingestion yield. Only consider a smaller local model after demonstrating equivalence on rare names, long questions, multilingual queries and hard negatives. Use a separate embedding space and rebuild before switch.
4. Allocate an initial median envelope of 4 ms for client, transport and authorization, 15 ms for overlapping branch work, 4 ms for final scoring and packing and 1 ms reserve. Tune from measured critical paths. Enforce the caller's shorter deadline. Log whether a skipped branch was unsupported, late or deliberately bypassed.

## M5.3 · Bound the remaining work

| Owner and source | Experiment | Rejection test |
|---|---|---|
| Sol medium, `runtime/codes/{mod,popcount}.rs` | Reuse scan buffers, preserve centered codes and hardware detection, benchmark candidate breadth against the current shortlist of 32 × k candidates. Fetch exact vectors in page-friendly order and restore stable rank. | Any violation of the unsafe allowlist, ordering, snapshot visibility or candidate recall gates. |
| Sol medium, SQLite `src/{lexical,query,read_vectors,readers}.rs` | Capture query plans for frequent, rare, entity-only and historical requests. Compare prepared statements, projected columns and composite indexes. Budget page cache per open store. | Higher write amplification, WAL growth or stale refill offsets without an overall win. |
| Sol medium, `read/recall/{graph,rank,rerank,pack}.rs` | Reuse per-request buffers. Keep deterministic ties. Invoke a bounded local reranker only on uncertain heads if remaining time exceeds measured tail cost plus packing reserve. | Worse M2 false injection, multi-hop or rare-person coverage, or slower standard tails. |
| Sol medium, `runtime/{store_manager,lanes,commit_pool,workers}.rs` | Measure store churn, queue wait and foreground group size. Bound open handles, worker memory and background slices. Compare WAL checkpoint schedules and existing durable designs. | Any early acknowledgment, starvation, forgotten job, blocked deletion or crash-recovery regression. |

Do not add another permanent tuning flag per experiment. Retain the winning default and a rollback path until validated. Keep the existing safe scalar fallback and documented hardware path. Never reduce durability to win a benchmark. Record energy per 1,000 calls where hardware counters exist, otherwise CPU-seconds, idle wakeups and bytes written as proxies.

## Verification and release

- Compare quality and latency for the same M1 personas at 1k, 10k and 100k with [M2](m2-accuracy.md) checks enabled. Pair full precision with quantized candidate search against the same corpus. Include low-RAM eviction, model-unavailable, active consolidation, erasure and restart.
- Track cold-open time, file and WAL bytes per record, page faults and peak/steady RSS. Repeat sizes in separate processes so a larger previous high-water mark cannot pollute the smaller cell. Report M3 brief and incremental token cost.
- Include one-agent/16-writer and 100-agent/one-writer capacity plus mixed-read/write fleet load. Phase 0 measured 5,376 and 2,266 acknowledgments/s on the shared VM. The existing reference targets are 2,000 and 10,000 respectively. Report overload and bounded backpressure, including the oldest pending durable work.
- Run the [common gates](README.md), 50-cycle crash test and physical power-loss controls on a capable runner. Preserve failures and unsupported cells. A fast run with missing vectors, degraded quality or lower sync guarantees cannot pass.

Roll back individual optimizations in reverse measurement order. Retain original model and index until the new space is complete and verified. Rebuild invalidated caches from eligible sources. Hand M6 the selected defaults, measured resource envelope and failure contract.
