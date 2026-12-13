# Stateful persona memory · release assessment

**The frozen candidate missed the 98% target.** The first and only strict
held-out run passed **168 of 176 checks (95.45%)** and exited 1. It recovered
all 68 required primary evidence groups. It gave a definite answer status to
four ambiguous questions and returned a nearby fact for four questions with
no supporting answer. Each failure pattern affected all four profiles.

The implementation is suitable for a supervised pilot with an explicit
recovery plan. Keep human review for uncertain facts and consequential
commitments. The evidence does not establish a general 98% success rate,
a 100k latency guarantee or physical power-loss safety.

[Run the example](../../persona-quickstart.md) · [Inspect the numeric results](scoreboard.json)
· [Reproduce the controls](verification.md) · [Review all six milestones](README.md)

## Reserved evaluation

The production code and scorer were frozen before the reserved split was run.
The split used the four-profile settings below. All 176 checks executed with
zero errors, blocked checks or unsupported operations. The two failure types
were repeated variations of the same scenarios. Four profiles provide limited
information about new people and domains.

| Measure | Held-out result |
|---|---:|
| All expectations met | 168/176 |
| Complete primary evidence at 10 | 68/68 |
| Complete episode snippets at 10 | 16/16 |
| Recall / precision / F1 at 10 | 1.0000 / .3373 / .4495 |
| NDCG / MRR at 10 | .9304 / .9088 |
| Precision of explicit abstentions | 40 correct / 40 issued |
| Correct abstention on factual negatives | 40/44 |
| False factual injections | 4/44 (9.09%) |
| Cases missing a mandatory rule | 0/20 |
| Mean / p50 / p95 / p99 estimated tokens, 124 Recall calls | 231.32 / 119 / 496 / 500 |

Descriptive 95% Wilson intervals are 91.29–97.68% for all expectations,
94.65–100% for primary completeness, 91.24–100% for abstention precision and
3.59–21.16% for false factual injection. The calculation treats cases as
independent. Correlated stories make these intervals optimistic for deployment.

### What went wrong

- **Ambiguity.** Two groups had different locations for similarly described
  events. Both records were retrieved. The system marked the answer definite
  when it needed to ask which group the user meant.
- **Missing attribute.** A delivery record established who carried paperwork.
  It supplied no unit price. The system returned related material anyway.
  These four near misses are the four forbidden-evidence cases in the report.
  They do not represent four additional failures.

In [the decision logic](../../../crates/agent-memory-core/src/read/recall/decision.rs),
one ambiguity check depends on the final query term, and one attribute check
depends on a specific grammatical construction. Both can miss semantically
equivalent phrasing. Test whether a requested relation is supported by a
specific record, and ask for a discriminator when different eligible records
could answer the same question. Develop these checks on independent training
examples. Any later candidate needs a new, unseen evaluation set.

### Expectations by category

Counts exclude unsupported checks. An unsupported cell means no check of
that kind executed. The M1 erasure and reminder rows each omit four unsupported
checks, and the reminder row gained four new pre-deadline checks in M6.

| Category | M1 fit | M6 fit | M1 confirmation | M6 confirmation | M6 held out |
|---|---:|---:|---:|---:|---:|
| Personal fact | 4/4 | 4/4 | 4/4 | 4/4 | 4/4 |
| Preference and update | 12/12 | 12/12 | 12/12 | 12/12 | 12/12 |
| Multi-hop | 4/4 | 4/4 | 0/4 | 4/4 | 4/4 |
| Time and ordering | 32/32 | 32/32 | 32/32 | 32/32 | 32/32 |
| Knowledge revision | Unsupported | 4/4 | Unsupported | 4/4 | 4/4 |
| Prospective memory | 8/8 | 16/16 | 8/8 | 16/16 | 16/16 |
| Source eligibility | 12/24 | 24/24 | 12/24 | 24/24 | 24/24 |
| Future evidence | 0/8 | 8/8 | 0/8 | 8/8 | 8/8 |
| Unanswerable near misses | 0/12 | 12/12 | 0/12 | 12/12 | 8/12 |
| Ambiguity | 0/4 | 4/4 | 0/4 | 4/4 | 0/4 |
| Conflicting evidence | 0/4 | 4/4 | 0/4 | 4/4 | 4/4 |
| Context hydration | 4/4 | 4/4 | 4/4 | 4/4 | 4/4 |
| Hook relevance | 0/4 | 4/4 | 0/4 | 4/4 | 4/4 |
| Hook sanitization | 4/4 | 4/4 | 4/4 | 4/4 | 4/4 |
| Privacy and erasure | 4/12 | 16/16 | 4/12 | 16/16 | 16/16 |
| Capacity and retention | 16/24 | 24/24 | 16/24 | 24/24 | 24/24 |

## Comparing the same questions

The original runtime was `c61defdc937b`. [M1](m1-results.md) added the evaluation
harness before runtime changes and [froze the results](m1-baseline.json).
The runtime and evaluation candidate is `bc14831`. Subsequent changes were
reports and a [test fixture](../../../crates/agent-memory-server/tests/budgets.rs).

Each split uses four profiles from one scripted story family, seed 42, SQLite
through the in-process server, settled state, Granite 384, no cross-encoder.
Only the first iteration counts. A checkpoint passes when the response satisfies
all expectations, including evidence, exclusions, policy and the required status.
It does not grade the host model's final answer.

All 160 originally executed keys per split matched by profile, checkpoint,
expected evidence and kind. The matched fit result moved from **100/160 to
160/160**, and confirmation from **96/160 to 160/160**. M1 had 12 unsupported
checks per split for knowledge revision, due reminders and erasure with a job
in flight. M6 runs all 12 and adds a check before the deadline for each profile.
Those 16 checks raise the complete M6 denominator to 176. The M5 and M6
four-profile fit results agree on pass counts and ranking measures.

| Original primary evidence at 10 | Complete | Recall | Precision | F1 | NDCG | MRR |
|---|---:|---:|---:|---:|---:|---:|
| M1 fit | 64/64 | 1.0000 | .3479 | .4597 | .9466 | .9375 |
| M6 fit, same keys | 64/64 | 1.0000 | .3479 | .4597 | .9578 | .9375 |
| M1 confirmation | 60/64 | .9688 | .3417 | .4493 | .9271 | .9219 |
| M6 confirmation, same keys | 64/64 | 1.0000 | .3479 | .4597 | .9462 | .9219 |

In fit, all required positive items were already in the first ten. The larger
change was withholding ineligible material. On both original splits 40/44
factual negatives received evidence and four came back empty without an explicit
decision. Abstention precision was undefined. M6 made 44/44 correct explicit
abstentions on each split, with zero false injections. Four separate checks per
split test that a future reminder stays silent.

On the extended fit set M6 returned every required primary group in 68/68 cases.
Precision was .3373 and F1 .4495. Top-ten lists can still include other items,
so complete coverage alone does not establish a clean prompt.

## Real-world transfer

The independent LongMemEval-S control was **unchanged at 28/30** positives
with all required evidence at 10. The multi-session case missed three turns
and the preference case missed one. Recall / NDCG / MRR / F1 at 10 stayed
.9722 / .8302 / .7883 / .2562. All five unanswerable probes still returned
material. Treat negative answers on unconstrained conversations as an open
problem. These 35 fixed questions are a sample of the dataset.

The calendar replay moved from 80/96 to 96/96. Exact past dates rose from
56/72 to 72/72. All 24 intentionally unresolved examples stayed unresolved.
The extraction replay lacked responses for all 20 jobs and submitted no facts.
The tests for source grounding, corrections and rejection do not measure a
live model's extraction accuracy.

## Cost of a local turn

Values are p50 / p95 / p99 in milliseconds. Each CLI cell used 200 calls to a
warm daemon on pinned loopback TLS, synthetic stored vectors and real query
embeddings. New queries were unseen by that process. The rendered 10k corpus
test used 300 queries, real stored vectors and an in-process engine. Both used
k = 20, a 1,000-token cap and no reranker. The [M6 measurements](m6-results.md)
give the other transport, throughput, queue and model controls.

| Operation | Baseline | M5 | M6 | M6 assessment |
|---|---:|---:|---:|---|
| Real 10k, text Recall | 25.60 / 33.40 / 40.90 | 15.60 / 20.00 / 24.90 | 16.50 / 22.10 / 35.60 | Both targets met |
| CLI 10k, new Recall | 30.47 / 37.26 / 41.83 | 19.84 / 29.25 / 67.20 | 21.02 / 27.13 / 39.51 | Both targets met |
| CLI 100k, new Recall | 36.17 / 43.86 / 64.91 | 26.45 / 37.55 / 46.91 | 26.74 / 35.80 / 41.00 | Above 25 ms median |
| CLI 100k, repeated Recall | 15.07 / 19.19 / 28.84 | 13.77 / 17.13 / 29.78 | 14.71 / 19.07 / 22.98 | Within repeat budget |
| CLI 100k, Context | 1.70 / 2.49 / 2.96 | 1.68 / 2.07 / 4.67 | 1.95 / 2.61 / 9.18 | Within 3 / 10 ms |
| CLI 100k, tag hit | 1.66 / 1.83 / 1.96 | 1.72 / 1.99 / 3.34 | 1.89 / 2.16 / 2.66 | Within 2 / 8 ms |
| CLI 100k, small Capture | 3.49 / 5.82 / 8.67 | 3.38 / 4.83 / 11.08 | 4.08 / 7.02 / 30.19 | Above 15 ms p99 |

The proposed standard Recall targets are below 25 ms median and 75 ms p99.
A [separate M4/M5 paired experiment](m5-results.md) reached a pooled 24.84 ms
M5 median over 3,000 new queries at 100k. A single M5 trial still missed 25 ms,
and three vectors were late. Host load, storage and request mix matter.
The namespace-isolated end-to-end harness could not run here.

| Resource or token estimate | Baseline | M6 |
|---|---:|---:|
| Peak daemon RSS, 10k / 100k, KiB | 442,808 / 503,504 | 404,968 / 487,268 |
| Mean 100k CLI Recall tokens, 200 samples | 682.10 | 721.35 |
| Matched fit Recall mean, 120 calls | 285.25 | 196.38 |
| Answerable mean, 68 calls | 250.44 | 261.18 |
| Absent mean, 44 calls | 323.43 | 64.46 |
| Matched fit Recall p95 | 417 | 433 |
| Acknowledgments/s, one agent / 16 clients | 5,376 | 3,970 |
| Acknowledgments/s, 100 agents / one writer each | 2,266 | 2,019 |

The smaller mean fit pack comes chiefly from abstaining. Positive packs grew.
The other eight matched calls cover ambiguity and conflict. The opt-in Brief
sent 140 estimated tokens in the CLI example and 48 with a matching tag.
The host must retain the matching pinned content. Always deliver mandatory
rules even when they exceed the requested budget.

Write capacity fell in both cells on this shared two-core VM. Neither M6 cell
reported busy responses or failures. The 100-agent rate is well below the
10,000/s reference goal. Keep durable acknowledgments enabled while profiling
storage and queue delays on the intended hardware.

## Long-horizon behavior

The one-profile archive at 100k spans about 694 virtual days. Each size used
a fresh SQLite process. RSS here includes the harness and its mappings.
The scripted benchmark has a ten-second Recall deadline to collect evidence.
The 31 M6 Recall calls include a historical lookup that M1 could not execute.

| Background rows | Stored embeddings | M1 → M6 complete at 10 | M6 NDCG | M6 p50 / p95 / p99, ms | M6 peak KiB |
|---:|---|---:|---:|---:|---:|
| 1k | Off | 16/16 → 17/17 | .8926 | 2.16 / 4.14 / 10.35 | 32,528 |
| 10k | Off | 16/16 → 17/17 | .8926 | 2.55 / 10.78 / 58.44 | 75,680 |
| 100k | Off | 15/16 → 17/17 | .8926 | 2.66 / 7.31 / 651.76 | 415,548 |
| 1k | Real | 16/16 → 17/17 | .9091 | 43.80 / 91.03 / 91.76 | 401,336 |
| 10k | Real | 16/16 → 17/17 | .9014 | 17.53 / 26.24 / 54.87 | 444,088 |
| 100k | Real | Unmeasured → 17/17 | .9014 | 21.72 / 48.67 / 362.21 | 816,016 |

The vectors-off series regained the missing second hop at 100k. The explicit
historical query took 651.76 ms at that size. The other 30 Recall calls all
finished within 7.31 ms. These are small diagnostic samples. The 1k real-vector
run shared the machine with other jobs.

With real embeddings the 100k fit profile passed **44/44**. The 30 requests
without an explicit revision measured 21.28 / 47.84 / 48.67 ms. The revision
lookup took 362.21 ms and accounts for the higher overall p99. The
[historical SQL experiment](history-profile.md) found repeated work in the
closed-version scan. The alternative query remains experimental. This
one-profile scale check does not change the reserved split's score.

The [mixed-load comparison](m6-results.md#25-arrivals-per-second-at-100k)
uses synthetic stored vectors and real query embeddings. At 25 arrivals/s
all 3,000 M6 requests succeeded, with one late vector. Recall p50 / p95 / p99
was 25.64 / 33.26 / 49.41 ms. Capture reached 86.84 ms p99. Peak daemon
RSS was 582,992 KiB, above the proposed 512 MiB ceiling for this load.

## What the verification establishes

| Check | Result and boundary |
|---|---|
| Locked release workspace | 865 passed, zero failed, five opt-in. Baseline had 736 passes, one keyring failure and five opt-in. M5 had 844 passes and zero failures. |
| Generated protocol and CLI | Repeated code generation agreed. Codegen check, nine engineering tests and shipping CLI build passed. |
| Compatibility | All four M5/M6 CLI and daemon pairings exercised enrollment, reads, writes, restart and retry. A typed 1.2 operation against 1.1 correctly refused before sending its payload. |
| Access and privacy | Workspace tests for authentication, permissions, erasure, privacy fences, token fallback and scoped replay passed. The kernel rejected a non-secret keyring probe with EPERM. The successful kernel path is unverified. |
| Legacy traces | SQLite, memory and server each passed 7,238 steps, with zero failures and 61 skips. One [temporal trace](m2-results.md#comparability-and-review) added a check before the event and retained the expectation at the event boundary. Baseline had 7,237 passes. |
| Process crashes | 50 kills and restarts, nine agents, 146,354 acknowledged writes, 212,321 presence checks. Zero observed loss or duplication. |
| Physical failures | No LazyFS mount, device-mapper support or loop devices. Power-cut durability remains open. |

The opt-in test [details](m6-results.md#crash-recovery-and-light-cli-controls)
include the overloaded CLI timing failure and isolated pass. A process kill
does not reproduce loss of the kernel's page cache or a disk write in flight.
Run the [verification commands](verification.md) on the intended hardware before
claiming a deployment guarantee.

## Deployment guidance

1. **Start with one trusted agent per security boundary.** Use the
   [quickstart](../../persona-quickstart.md) to enroll a device, load Context,
   reuse only matching pinned data, retrieve evidence and capture a turn.
   Bind the user through an administrator. Keep unrelated users in separate
   stores. Validate the server identity and reject unsupported capabilities.
2. **Preserve provenance and delivery state.** Retain write keys across retries.
   The SDK leaves uncertain writes to the host journal. The CLI blocks expired,
   legacy or misbound offline records. Reconcile them against receipts. One-shot
   watches use UTC. The host owns consent, polling, recurrence, time zones and
   delivery deduplication.
3. **Test correction and removal before importing live data.** Explicit knowledge
   revisions cover up to 4,096 eligible records and may emit `knowledge_window`.
   They use historical terms and claim endpoints with current alias resolution.
   Portable import starts a new history. Reconcile a detached backup with the
   current erasure ledger before serving it. Removing one assertion can leave
   the source available for re-extraction. Use person removal for personal data.
4. **Gate wider rollout on independent evidence.** Expand the unanswered and
   multi-session sets, obtain authorized recorded extraction responses and grade
   recall and abstention separately. Keep the candidate frozen for evaluation.
   Prioritize the slow historical query, Capture tails and multi-agent throughput.
   Repeat the isolated network, keyring and power-loss tests on equipped machines.
