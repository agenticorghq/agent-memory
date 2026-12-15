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
