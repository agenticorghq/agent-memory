# M16 · Evidence selection and release decision

**Hold release.** On four new histories M16 matched M15 on every
response. Both passed 148 of 176 checks (84.1%). The required minimum
is 173. All 28 misses had the necessary records in the first three
eligible positions. The reader abstained before the learned passage
score could contribute.

[Architecture](m16-architecture.md) · [Plan](m16-plan.md) ·
[Quality](m16-quality.md) · [Failure analysis](m16-witness/independent.md) ·
[Service](m16-service.md) · [Scale](m16-scale.md) ·
[Scoreboard](m16-scoreboard.json) · [Tests and recovery](m16-checks.md) ·
[Reproduction](m16-verification.md)

## What changed

The [reader](../../../crates/agent-memory-core/src/read/recall/decision/review.rs)
can reconsider an unresolved request against a bounded set of
authorized memories and episode messages. It checks speaker, role,
subject, action, object and qualifiers. A corroborated offer must
survive packing with its attribution. Competing accounts can still
force abstention. A related conversation may appear with an
ambiguous status and the `conversation_context_only` warning.
Hosts should ask for clarification before relying on that lead.

The implementation uses local Rust, a compact [noun hierarchy](../../../tools/m16/wordnet/README.md)
and a [passage scorer](../../../tools/m16/README.md) trained offline on
SQuAD 2.0. It reuses available vector similarities. It adds no model
download, remote inference, durable claim, migration or wire change.
Role metadata cannot authenticate a speaker. The interpretation rules
are narrow and depend on English phrasing.

## Where M16 helped

The [paired comparison](m16-quality.json) uses the same scorer, budgets
and histories for each reader. The forty disclosed histories include a
previously repaired M15 group. We kept the four independent histories
separate and scored them only after freezing the candidate.

| Measure | M13 | M15 | M16 |
| --- | ---: | ---: | ---: |
| Disclosed checks | 1,639/1,760 | 1,629/1,760 | 1,633/1,760 |
| Disclosed supported Recall | 669/720 | 607/720 | 611/720 |
| Disclosed unsupported requests showing evidence | 51/440 | 0/440 | 0/440 |
| Independent checks | 155/176 | 148/176 | 148/176 |
| Independent supported Recall | 59/72 | 47/72 | 47/72 |
| Independent unsupported requests showing evidence | 5/44 | 0/44 | 0/44 |
| Independent abstention precision | 70.9% | 61.1% | 61.1% |
| Independent estimated tokens per Recall | 172.2 | 107.0 | 107.0 |

M16 recovered three permitted tool values and one user message
on disclosed histories. No previously passing M15 check was lost.
Replacing the learned score with a constant reproduced every one of
those outputs. All required episode messages were already present
in M15's independent responses. The remaining misses involved
primary records.

The 35-question public sample also showed a trade-off. Full target
turn coverage rose from 8/30 to 12/30 on answerable questions.
All four additional results were qualified leads. Only seven complete
rankings lacked the warning on either build. Three other new leads
missed all tagged targets. Disabling the learned score produced
13 complete rankings and used 444 more tokens. Two of five
unanswerable questions still returned memories on M15 and M16.
These checks measure retrieval, and the public sample informed
development.

## What still blocks release

* **Selection.** M16 avoided the five independent exposures seen on
  M13 but lost 12 responses that M13 supported. It recognized only
  one of four disagreements. The [diagnostic replay](m16-witness/independent.md)
  matched every non-timing case field. Sixteen misses bypassed the
  second review, and twelve found no qualifying passage.
* **Latency.** On a 100,000-record store, the paired short Recall
  p50 / p99 changed from 26.10 / 74.49 ms to 25.79 / 69.95 ms.
  Long Recall reached 38.40 / 90.49 ms. Capture p99 rose to 41.78 ms
  and 27.15 ms on the two schedules. Limits remain 25 / 75 ms for
  Recall and 15 ms p99 for Capture. One daemon exceeded 512 MiB.
* **Throughput.** With 100 concurrent agents the median rate fell
  from 2,270 to 2,118 acknowledged writes per second against a target
  of 10,000. The single-agent median reached 3,587 against 2,000.
  No scheduled request or capacity write failed.
* **Scale.** The same history passed 44/44 at 1k, 10k and 100k
  with vectors both on and off. At 100k with vectors, the benchmark
  process including the server peaked at 795 MiB. The 23 current
  Recall requests took 25.36 ms at the median and 54.43 ms at p99.
  The separate serial CLI run met both Recall targets at 100k,
  but Capture still took 17.57 ms at p99.
* **Verification.** The workspace passed 1,156 tests, and the six
  ignored checks passed separately. Two process-crash runs preserved
  240,541 acknowledged writes across 100 forced restarts. The host
  could not run network-isolation, block-fault or power-loss checks.
  The missing extraction replay cache also prevents an accuracy estimate.

## Recommended next experiment

Start with the relationship the user is asking about. For a move,
distinguish the date a new address became effective from the date
the agent learned it. For a disagreement, preserve both attributed
accounts. For a handoff, require evidence linking the recipient and
the requested detail. Test each against a near match missing one
required record. The independent trace provides concrete failures to
reproduce on disclosed histories. Use new histories to judge progress.

Keep the unweighted reader as a control. Further complexity in passage
scoring needs to demonstrate a gain in supported answers on new
histories without reintroducing unsupported evidence. In parallel,
measure cold embedding time, Capture queueing and durable flush costs
separately. Maintain the same privacy and acknowledgement guarantees.
