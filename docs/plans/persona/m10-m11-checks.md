# M10 and M11 · evidence, transfer and recovery checks

The integrated engine is `9ad0007`. These checks accompany the [first
704 regressions](m10-m11-regression.md). The [verification plan](m10-m11-verification.md)
defines the release gates. The results here describe several different
populations. Adding up the denominators would count the same histories
and prompts many times.

## What changes when the fact is missing?

Both stores reproduced the [earlier paired result](m8-m9-paired.md)
exactly. Each backend exercised 480 question texts in 36 groups over
1,920 combinations of wording and history. Both programs returned exit
1 after scoring all cases. There were 35 failures on each backend, all
abstentions on answerable property questions.

| Check | In memory | SQLite |
|---|---:|---:|
| Expected abstention | 960/960 | 960/960 |
| Expected answer | 925/960 | 925/960 |
| Explicit interval projection where requested | 192/192 | 192/192 |
| All checks, with projection where requested | 1,885/1,920 | 1,885/1,920 |
| Gains / losses against M8 and M9 | 0 / 0 | 0 / 0 |

All 60 supported prompts using the recorded property name passed.
Only one of 36 asking for the same property by another name passed.
Agreement about an entity does not identify which property is requested.
A useful follow-up would test semantic equivalence between the slot in
the query and an explicitly valued slot in a single eligible observation.
Evaluate with a missing value, a second owner and a different property of
the same owner before using such a match. Keep the existing source and
time constraints.

Effective state, knowledge revisions, orders, intervals and calendar
windows all passed. In a separate 96-event date test, the benchmark
resolved 72/72 dates correctly and left 24/24 unresolved. The input text
set matched the gold file exactly. Only resolutions appear in the output
file, so the aggregate event count and input check matter here.

## Storage and execution controls

* With vectors enabled, the server-backed fit runs passed 176/176 per
  backend. Repeating the histories on fresh stores produced zero ranking
  changes. Reopened SQLite passed 176/176.
* With vectors disabled, the one-history immediate and settled runs
  passed 44/44 per backend. Reopened SQLite passed 44/44. Engine-only
  execution passed 42 checks and could not run the two server hook
  checks on either backend.
* Each standard trace run passed 7,238 checks and skipped 61. This held
  for in-memory storage, SQLite and server dispatch. The extra SQLite
  S7, S10 and S11 runs passed 82, 54 and 122 checks, respectively.
  The in-memory and deliberately missing-model S10 controls each passed
  54 checks.
* The locked release workspace passed 945 tests with zero failures
  and five opt-in tests ignored by that command. Code generation
  matched the checked-in files. Tests required the local embedding model.

## Transfer and extraction

The 35 fixed LongMemEval-S queries gave the same result on both builds.
At ten results, 28 of 30 positive queries had all required evidence.
Recall was 0.9722, nDCG 0.8302, MRR 0.7883 and F1 0.2562. Four of
five negative queries returned evidence. Average estimated usage was
967.2 tokens. The five negatives are a small sample and a reason to
keep testing false recall.

**The legacy extraction replay did not run successfully.** Its command
returned zero even though all 20 jobs lacked recordings, with no
submissions and no memories stored. The harness must be checked at the
job level. No remote inference was used to replace missing data.

As a separate check, replaying the seven and six saved local PersonaChat
responses from the [M7 citation review](m7-extraction.md) through the
candidate produced byte-identical validator reports for each batch.
That includes accepted text, source turns, rejected claims and metrics.
Each batch again stored five memories. The earlier review found correct
citation support for three of the five in each batch. This is a fixed
response regression test, with no new model generation or relabeling.
Keep this extraction model under review before adding a personal claim.

## What the restart test establishes

With `AM_CRASH_CYCLES=50`, the process-kill test exercised nine agents
and 123,050 acknowledged writes. Across 200,420 presence checks after
restart it observed zero lost and zero duplicate writes. The test
finished in 222.30 seconds. The storage and synchronization settings
were unchanged.

The VM lacked device-mapper, a loop controller and the FUSE device for
LazyFS. The block-level preflight failed and the power-loss harness
could not run. The kernel also denied network namespace creation on
a separate retry outside the workspace sandbox. Loopback TLS and
process termination each exercise a narrower failure model. The release
checklist still requires the reference host.

See the [verification commands](verification.md) for the suite and
the [host contract](m10-m11-host.md) for handling incomplete evidence.
