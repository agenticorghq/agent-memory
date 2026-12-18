# M3 · Turn-start briefs and commitments

The [interface guide](../../agent-memory-interfaces.md#compact-brief) defines the client contract.
The [design](m3-hydration.md) also contains longer-term proposals. The implementation uses
one-shot UTC deadlines, an authorized host polling for due work and explicit acknowledgments.
The host owns time zone conversion, recurrence, consent, delivery and recipient deduplication.

## What the caller gets

A normal Context request keeps its previous behavior. Send `brief=true` to get mandatory rules,
approved identity, committed notes, session changes, reminders, a verified profile and supporting
task evidence in a bounded block. The default budget is 512 estimated tokens. If mandatory policy
alone exceeds the limit, all of it is still returned and the response reports the overrun.
Always read the omission counts. Primer and thread header are separate.

A matching tag allows the host to reuse its pinned bytes. Replace the dynamic block on every turn.
The engine caches approved stable material within a bounded cache of 16 entries of up to 64 KiB.
It recomputes policy applicability, personal claims, relationships, staged text and deadlines,
then checks the current revision and privacy generation before publishing. Repeated concurrent
changes can return a retryable busy response. A missed deadline remains visible until a host acts.

Credential bindings are admin-controlled and scoped to one store. Rebind explicitly after a
portable migration. Personalization does not create tenant separation. Use separate agents for
that. Profile selection favors directly attributed claims and approved relationships. A bounded
lexical task hint cannot recover every paraphrase. Use Recall for deeper queries.

SQLite migration 0011 stores scheduling state separately from legacy watches. The new portable
record type preserves ownership, deadline, revision and acknowledgment. Older importers must
reject it to prevent silent loss of the time trigger. An unchanged legacy export needs no upgrade.

## Quality and coverage

Seed 42, four profiles per split, settled mode, local Granite embeddings, server adapter, no
cross-encoder. Each row counts the first iteration. Fit ran twice on each backend and the
confirmation split ran on SQLite. Confirmation was used during M2 development. The final split
remained sealed.

| Measure | M1 fit | M2 fit | M3 fit | M3 confirmation |
|---|---:|---:|---:|---:|
| Passed / executed | 100/160 | 164/164 | 172/172 | 172/172 |
| Unsupported | 12 | 8 | 4 | 4 |
| Complete primary evidence at 10 | 64/64 | 68/68 | 68/68 | 68/68 |
| Complete episode evidence at 10 | 16/16 | 16/16 | 16/16 | 16/16 |
| False factual injections | 40/44 | 0/44 | 0/44 | 0/44 |
| Premature reminders | — | — | 0/4 | 0/4 |
| Due reminders present | — | — | 4/4 | 4/4 |
| Primary NDCG / MRR at 10 | .9466 / .9375 | .9603 / .9412 | .9603 / .9412 | .9494 / .9265 |

The due checkpoint now executes and a new check immediately before it counts separately.
Both read the same watch. The remaining unsupported checkpoint needs a worker lease held
across a deletion. Strict mode therefore still reports incomplete coverage. The legacy persona
trace exercises compatibility Context. The brief contract has dedicated cross-store tests for
rule overrun, account binding, goals, relationship visibility, session isolation and reminder
ordering. The new brief timings below use the opt-in path.

## Verification and limits

The release workspace rerun at `40ff29b` passed **814 tests**, with zero failures and five
ignored. The four-cycle crash loop and generated-file comparison passed. The five opt-in
measurements cover embedding speed, CLI budgets, the fifty-cycle crash loop and two Recall
profiles. An earlier build caught a helper update in progress and an invalid test error accessor.
Two bare-store tests assumed AgentCreate had seeded a self node. Two migration tests advanced
their source version when migration 0011 landed. The fixes create the owner in each fixture and
pin the knowledge test to pre-0010. No production guarantee or assertion was relaxed.

Follow-up review also changed the paging key to retain the original deadline, short ref and row
ID across deferral. It keeps merged watch owners behind the surviving person's privacy fence,
selects up to five reminders **after** fitting the available space and counts supported profile
rows dropped by section caps. A matching ETag retains a current reminder even after the host
reuses its earlier identity block. Cross-store tests cover credential reassignment, staged
notes, grounding and binding. A separate regression exercises a merged owner through cleanup.

The in-process SQLite and memory backends and the server each passed 7,238 legacy steps with
61 skips. Model-backed S10 passed 54/54. The 96 calendar probes include 72 resolved dates and
24 deliberately unresolved controls. BEIR NQ at 100k and the 10k binary code checks retained
M2's results. The fixed LongMemEval sample again retrieved all evidence for 28/30 questions
and material on all five unanswerable probes. Recorded extraction still lacks all 20 responses.
The official network namespace test, block-device fault injection and mounted LazyFS run remain
unavailable in this environment.

In settled mode with vectors disabled both stores passed 43/43 and reopened SQLite passed
43/43. In immediate mode both returned 38/43, compared with M2's 36/41. Three near misses
injected material and the conflict and ambiguity cases received an answerable status. Those
five failures precede entity linking. Their rankings still contained all 17 required primary
evidence groups. Immediate consumers should regard the status as provisional until linkage
finishes. The 172/172 figure describes settled profiles only.

## Latency and resource controls

The initial timing run overlapped workspace tests. The figures below come from a separate
serial rerun after completion, with the archive process paused. The [TLS smoke
procedure](verification.md) uses 200 sequential calls per cell in a warm local daemon. Latencies
are p50 / p95 / p99 in milliseconds. There were no failed calls or late branches.

| Operation | M2 at 10k | M3 at 10k | M2 at 100k | M3 at 100k |
|---|---:|---:|---:|---:|
| Full Context | 1.73 / 1.98 / 4.17 | 1.69 / 2.14 / 3.05 | 1.82 / 2.75 / 5.73 | 1.84 / 2.50 / 4.31 |
| Matching ETag | 1.81 / 2.04 / 2.35 | 1.64 / 2.01 / 4.69 | 1.80 / 1.93 / 2.42 | 1.67 / 1.95 / 2.36 |
| Brief | — | 1.85 / 2.18 / 2.52 | — | 1.74 / 1.93 / 2.23 |
| Brief with matching tag | — | 1.83 / 2.10 / 3.18 | — | 1.90 / 2.15 / 3.22 |
| Novel Recall | 30.30 / 39.52 / 90.11 | 31.85 / 41.10 / 55.83 | 35.72 / 43.46 / 51.02 | 35.69 / 43.66 / 47.02 |
| Repeated Recall | 7.96 / 10.15 / 29.62 | 7.55 / 8.68 / 9.79 | 14.91 / 17.98 / 21.47 | 14.06 / 16.24 / 18.99 |
| Two-message Capture | 3.47 / 5.43 / 10.92 | 3.43 / 4.85 / 7.19 | 3.54 / 5.35 / 10.99 | 3.51 / 6.03 / 19.25 |
| Mean Recall tokens | 720.18 | 723.01 | 719.64 | 721.25 |
| Daemon peak KiB | 419,696 | 446,424 | 529,556 | 520,168 |

The brief included an always rule, an identity edit and a touched watch. It used 140 estimated
tokens initially and sent 48 with a matching tag. That saves 92 transmitted tokens when the
host holds the pinned block. Total model input can still be 140. This fixture has no bound
person or task scan. Full Context and the brief are both below the proposed 3/10 ms p50/p99
in these runs. Novel Recall through the CLI misses the median objective at both sizes.

| Other control | M1 | M2 | M3 |
|---|---:|---:|---:|
| Frequent / mixed / rare lexical p95, ms | 7.07 / .67 / .60 | 8.64 / .74 / .62 | 6.06 / .63 / .55 |
| Real 10k hybrid, 1,000 tokens, ms | 24.5 / 30.1 / 40.6 | 25.1 / 30.3 / 55.5 | 24.9 / 31.6 / 39.3 |
| Same with fast reranker, ms | 39.8 / 52.4 / 85.8 | 40.7 / 52.8 / 72.9 | 41.2 / 50.7 / 62.7 |
| Fusion and packing, ms | .96 / 1.24 / 1.58 | 1.05 / 1.43 / 1.90 | .97 / 1.28 / 1.55 |
| Remember through TLS at 100k, ms | 4.19 / 6.32 / 11.21 | 4.03 / 7.66 / 7.94 | 3.89 / 4.92 / 10.02 |
| 100 agents, 1 writer each, acknowledgments/s | 3,196 | 2,884 | 2,447 |

The fleet result merits investigation. This two-core VM with virtual disk and variable host
load is unsuitable for attributing the single-run difference to one change.

## Archive coverage

One settled profile per size on SQLite through the server. Separate processes isolate the
high-water mark. The 100k case was rerun from an empty store after the environment disconnected.

| Background rows | Vectors | Passed / executed | Complete primary at 10 | NDCG at 10 | Process peak KiB |
|---|---|---:|---:|---:|---:|
| 1,000 | Off | 43/43 | 17/17 | .8926 | 29,844 |
| 10,000 | Off | 43/43 | 17/17 | .8926 | 74,656 |
| 100,000 | Off | 43/43 | 17/17 | .8926 | 414,896 |
| 1,000 | Granite | 43/43 | 17/17 | .9091 | 401,092 |
| 10,000 | Granite | 43/43 | 17/17 | .9014 | 460,852 |

M1 at 100k had 25/40 passes and 15/16 complete primary groups. Both hops of that handoff
were present here. M2 and M3 at 10k with embeddings have the same 17/17 and .9014.
Each M3 archive still reports one unsupported stale-worker probe. A 100k real-vector quality
claim would require a separate run. The TLS comparison above uses synthetic stored vectors.
