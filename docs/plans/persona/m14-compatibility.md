# M14 · Compatibility checks after the first evaluation

| Source | Purpose |
| --- | --- |
| `c6ff401` | M13 baseline for the [first comparison](m14-first-pair.json) |
| `88bab2b` | First M14 reader, frozen before seeing the new histories |
| `bbadb47` | Corrections prompted by existing workspace tests and trace regressions |
| `92a84b2` | Require direction and relation evidence for technical identifiers |

The [independent result](m14-independent.md) belongs to `88bab2b`.
Neither the fixes below nor any rerun on now familiar histories
can replace that estimate.

## What the public tests caught

The first optimized workspace run with the local embedding model
passed 1,043 tests, failed 19 across twelve test targets and skipped
six opt-in checks. Cargo exited 101 and code generation exited 0.
The three regular trace commands each exited 0 but reported 7,206
passes, 32 failures and 61 skips. The explicit S7 run failed one
of 82. The S10 and S11 extensions passed 54 and 122 checks, and
S10 passed on memory and in the no-model control.

The checks overlap. For example, a single technical query can run
on two stores, through the server and in two settling modes. A failed
trace can also fail an entire Cargo test. Do not add these counts
to the independent or disclosed history totals.

## Corrections

* **Search and ranking.** Requests for instructions need ranked
  procedures. Treating them like simple questions discarded useful
  lessons, masked utility and feedback changes and damaged paraphrase
  recall. Single compound identifiers are also lexical lookups that
  can reach searchable detail.
* **Result count.** The proof shortlist of 24 had become an unintended
  cap on larger typed searches. The shortlist still establishes
  relevance. Additional records up to the requested count must match
  all search keys in their visible text.
* **Statements.** Preserve the participle when matching a passive
  location or time question. Distinguish the subject of a state from
  a prepositional qualifier. Keep requested dates and locations bound.
  The SDK replay case asks for the previous location at a particular
  knowledge revision.
* **Roles.** An open question about what an officeholder may allow
  can identify the officeholder without establishing the scope of
  their permission. Keep the identification, flag uncertainty, and
  withhold competing continuations. A specific request about an
  object or location still needs its own second witness.
* **Episodes.** A named speaker must supply the answer. In an
  unscoped discussion search a later-ranked adjacent unattributed
  message in that same episode may supply context when it repeats
  the topic in a shared opening passage. It cannot establish the
  answer on its own.
* **Program symbols.** The visible source must contain the intact
  identifiers in order. A related typed predicate can identify a
  property. Tests cover a reversed relationship, a longer symbol
  with the same prefix and two systems mentioned without a dependency.

The targeted debug run at `bbadb47` passed 409 tests. The follow-up
at `92a84b2` passed 410. Both reserved one timing check for the release
build. A separate in-memory replay of S1, S3, S4 and S7 reported zero
failed steps on both revisions.

One first-run failure was an offline replay check. The local queue
still held two records after reconnection. No spool, retry, timeout
or durability code was changed. A subsequent pass alone cannot
explain the original failure.

## What changed at `92a84b2`

| Trace | First reader | Corrected reader | Skipped on both |
| --- | ---: | ---: | ---: |
| SQLite | 7,206 passed, 32 failed | 7,238 passed, 0 failed | 61 |
| Memory | 7,206 passed, 32 failed | 7,238 passed, 0 failed | 61 |
| SQLite server | 7,206 passed, 32 failed | 7,238 passed, 0 failed | 61 |
| Extended S7, SQLite | 81/82 | 82/82 | 0 |
| Extended S10, SQLite, memory and SQLite without a model | 54/54 each | 54/54 each | 0 |
| Extended S11, SQLite | 122/122 | 122/122 | 0 |

These are the totals inside the reports. Each regular trace command
exited successfully on both revisions. The five extended traces had
no failures on the corrected reader.

All 1,584 first-iteration outcomes across the 36 histories matched
the first reader when paired by history, checkpoint and expectation.
This includes 1,345/1,408 on the prior 32 and 153/176 on the four
newly disclosed histories. Primary completeness, negative evidence
exposure and total tokens on common successes were unchanged in each
set. The M13 baseline report for the last four was reused. The paired
report differs from the [first comparison](m14-first-pair.json)
only in the candidate revision. Rebuilding the ordinary benchmark
and repeating the four regular audit histories reproduced their
individual outcomes.

Both evidence matrices still passed 1,887/1,920 with no changes in
which cases passed. The 108 wording results matched byte for byte.
Both immediate reads still missed the handoff. These results confirm
the scope of the fixes. The independent quality gate remains open.

## Workspace and recovery

With the required local model, the corrected release workspace passed
1,066 tests with zero failures and six ignored measurements. Cargo
and code generation both exited 0. The previously failing replay test
passed. The [50-cycle check](m14-verification.md) was then run
separately. The release test driver launches development builds of
the CLI and daemon for this fault test.

| 50 forced restarts, nine agents | M13 | Corrected M14 |
| --- | ---: | ---: |
| Acknowledged writes | 187,667 | 163,573 |
| Presence checks | 215,566 | 201,612 |
| Lost or duplicated writes | 0 | 0 |

These are separate fault schedules. Write counts do not measure
comparative throughput. The network namespace command exited 1
because the host denied `unshare`. Block fault injection exited 3
without device support. The power-loss check exited 1 without a
LazyFS mount. None counts as a pass.

## External controls

On the 100k-passage Natural Questions subset, the default lexical
generator scored 0.5297 NDCG@10 and 0.7432 recall@10. Unwindowed
BM25 scored 0.5335 and 0.7505. With 10k embeddings and a 1,600-code
shortlist the mean recall@50 was 0.9963 for held-out sentences and
0.9953 for questions. The worst five percent averaged 0.9632 and
0.9588 respectively. These values matched M13.

The fixed calendar control correctly resolved 72 dates and left
24 absent. The LongMemEval extraction replay had no recording for
any of 20 jobs, submitted nothing and exited 1 on each revision.
The [separate retrieval sample](m14-transfer/README.md) uncovered a
large regression even with unchanged generator scores.

## What the optional checks caught

The managed model reload, reranker diagnostic, branch and length
measurements completed successfully. The diagnostic reranker took
587.5 ms for 20 pairs. The CLI and verification tests each exited
101 on the frozen `92a84b2` build. These checks are opt-in, so the
workspace total above excludes them.

The stripped CLI measured 1,657,208 bytes. The local timing limits
are p50 at most 3 ms and p95 at most 6 ms for each transport.
All three runs missed at least one limit. These runs differ from
the [scheduled service load](m14-service.md).

| Run, p50 / p95 in ms | Unix socket | Loopback TLS |
| --- | ---: | ---: |
| 1 | 3.71 / 9.88 | 6.53 / 18.57 |
| 2 | 2.06 / 5.90 | 3.15 / 6.68 |
| 3 | 1.40 / 3.51 | 2.47 / 7.33 |

The verification test stopped twice because it expected two dated
events and got none. In “the station beginning and ending service”
the parser treated the station as the object of the first verb.
Repeating “service” after each verb recovered both sources. The
station alone is insufficient to identify both events. The activity
must match too.

## Follow-up at `ac01192`

When two coordinated verbs share a trailing object, the reader now
checks the same subject and object on each leg. The new normal tests
require both source references and the four-day interval, and reject
a different actor, another object or an unrelated change of state.
The [verification procedure](m14-verification.md) and acceptance
thresholds are unchanged.

* The targeted debug run passed 358 tests and the separate diagnostic.
  The required-model release workspace passed 1,068 tests with no
  failures and six ignored measurements. Code generation and both
  comparison tool tests passed.
* The release diagnostic completed on both stores. Median verification
  times in microseconds for direct, nominal, missing and paired
  evidence were 37, 47, 34 and 44 in memory and 47, 60, 45 and 65 on
  SQLite. Each figure comes from 200 measured calls after ten warmups.
  A concurrent archive run shared the worker. Use these as local
  observations only.
* Both evidence matrices reproduced the same 1,887 passes and 33
  misses. All 1,584 individual outcomes across the 36 histories
  matched `92a84b2`. Rebuilding the ordinary audit reproduced its
  173 passes and three failures. No reported event span was invalid.
  All of these replays are regression checks. Service, durability and
  archive measurements remain attributed to the frozen build.
