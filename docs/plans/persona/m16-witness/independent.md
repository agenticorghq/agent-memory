# M16 · Where the 28 independent misses occurred

[First-run results](../m16-quality.md) · [Per-check trace](stages.json) ·
[Earlier episode diagnostic](README.md)

After recording the independent result, we replayed the same four synthetic
histories with an observer in a disposable copy. The observer saw 124
Recall calls. Every case matched the first run in every field except
elapsed time, including the 52 non-Recall checks. The first run remains
the evaluation of record.

## Retrieval, selection and delivery

Every missed case needed one or two primary records. In ten cases the
first eligible record was sufficient to cover the required reference
labels. Another 14 had all required labels in the first two positions,
and the remaining four needed the first three. These are ranks at the
input to the decision layer, after ordinary filtering and ranking.

| Cases requiring primary records | All labels in eligible input | All selected | All delivered |
| --- | ---: | ---: | ---: |
| 40 passed | 40 | 40 | 40 |
| 28 missed | 28 | 0 | 0 |

All 28 misses had an empty selection even before packing. Neither
raising the output token budget nor adding more results to this
list would supply a missing reference. Seeing a reference in the
list alone cannot establish that the text proves the claim.

## What reached the new review?

| Decision route | Misses | Skipped review | No qualifying witness | Passages scored |
| --- | ---: | ---: | ---: | ---: |
| Time | 11 | 11 | 0 | 0 |
| Linked records | 2 | 2 | 0 | 0 |
| Property | 4 | 1 | 3 | 0 |
| Observation | 11 | 2 | 9 | 0 |

The review began on 12 misses. Three property requests entered it
without a record passing the initial route checks. For the other nine
requests the review inspected candidates but never proposed a supported
passage. No learned threshold could rescue these 28 cases. The
[decision code](../../../../crates/agent-memory-core/src/read/recall/decision.rs)
also returns directly on some specialized paths. A skipped review can
mean an intentional restriction.

The 12 time questions included one order comparison routed as a
property. Six other misses concerned the same town across effective
dates and knowledge revisions. All six went through observation.
The three missed conflicts also went through property. These are
observed routes. Further testing is needed to distinguish a routing
error from a missing relationship, speaker or time constraint.

The next experiment should test whether the reader can identify
the requested relationship, bind it to a subject and time, and
verify the complete set of necessary records. Compare a single
claim, two linked accounts and genuinely incompatible reports.
Keep the same access checks and require abstention when a required
participant, date or record is missing. Test the proposal on new
histories before drawing conclusions about generality.

## Reproduce the diagnostic

1. Retain the unmodified independent report from `1737097`. In a
   fresh export of that revision, use the same [sealed history file
   and settings](../m16-verification.md) and apply [stages.patch](stages.patch)
   from the root of the export. Build in an isolated target directory.
2. Run the independent comparison once in serial order on the instrumented
   reader, capturing standard error in `observed.log`. Keep the strict
   exit and the output report even on missed checks.
3. Run `python3 stages.py first.json observed.json observed.log`.
   The [script](stages.py) checks all non-timing case fields and the
   order of the 124 calls. For each expected group it reports the
   first position of a qualifying reference, counting from one. Persona
   indices count from zero. The ordinary audit was restored and paired
   again after this measurement.

The observer maps temporary references to synthetic fixture labels.
It uses one process-wide slot and assumes serial execution. Keep
it out of production, user data and performance measurements.
