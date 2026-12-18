# M14 · Retrieval controls

Use reader `88bab2b` for the M14 side of the
[verification procedure](m14-verification.md). Development runs are
[reported separately](m14-development.md). The [compatibility
replay](m14-compatibility.md) at `92a84b2` reproduced the same
history, evidence matrix and wording outcomes.

## All 32 disclosed histories

The outcome is 29 recoveries and 34 regressions. All gains came
from the four histories introduced for M13. Looking only at that
group would conceal a 29-check decline in the other 28 histories.
The [independent comparison](m14-independent.md) is excluded.

| Set, 176 checks each | M13 | M14 | Recovered | Lost |
| --- | ---: | ---: | ---: | ---: |
| Fit | 176 | 176 | 0 | 0 |
| Confirm | 176 | 172 | 0 | 4 |
| Heldout | 176 | 164 | 0 | 12 |
| Audit | 176 | 173 | 0 | 3 |
| M8/M9 | 167 | 163 | 0 | 4 |
| M10 | 173 | 173 | 0 | 0 |
| M12 | 167 | 161 | 0 | 6 |
| M13 | 139 | 163 | 29 | 5 |
| **Total** | **1,350/1,408** | **1,345/1,408** | **29** | **34** |

M13 exposed evidence on 25 of 352 negative factual Recall calls.
Seventeen showed structured evidence. Eight more showed evidence
only in the rendered response. M14 showed none on either surface.
Primary evidence completeness fell from 517 to 483 of 544. Episode
completeness fell from 127 to 126 of 128. Empty responses to positive
requests rose from 27 to 61. All 160 mandatory rule checks passed on
each reader. For the same 519 successful positive Recall calls,
estimated tokens fell from 107,005 to 72,659.

M14 returned nine verified event spans and 33 pairs without a verified span
against nine and 29 respectively for M13. No inconsistency was
detected in computed dates. A pair of dated observations can be
useful without establishing an elapsed time. Only verified intervals
may carry that calculation.

## Does punctuation change which object counts as evidence?

No, on the [M13 wording experiment](m13-wording.rs). Each request
gets a separate settled store containing one fact. Only the object
in that fact and the wording of the request vary. Each cell below
counts how often the fact appeared in rendered text, out of six
topics **per store**. In-memory and SQLite results were identical.
Vectors were off.

| Fact in store | Request | M13 | M14 |
| --- | --- | ---: | ---: |
| Requested object | Label | 6 | 6 |
| Requested object | Label with question mark | 6 | 6 |
| Requested object | Full location question | 6 | 6 |
| Same modifier, different object | Label | 0 | 0 |
| Same modifier, different object | Label with question mark | 6 | 0 |
| Same modifier, different object | Full location question | 6 | 0 |
| Unrelated object | Label | 0 | 0 |
| Unrelated object | Label with question mark | 0 | 0 |
| Unrelated object | Full location question | 6 | 0 |

Across both stores each version showed all 36 supported facts.
M13 showed a fact on 36 of the 72 unsupported requests. M14
abstained on all 72. This isolates a rendering and decision failure
in the presence of a single candidate. These repetitions measure
wording sensitivity on six familiar topics. They cannot establish
performance on unfamiliar people, paraphrases or large archives.

## Conventional histories

First iteration per group, SQLite server with vectors on, settled,
four histories per group. These 16 histories are part of the 32
disclosed histories. Do not count them again in an overall total.

| Split | M13 | M14 | Lost checks |
| --- | ---: | ---: | --- |
| Fit | 176 | 176 | None |
| Confirm | 176 | 172 | Four routine facts |
| Heldout | 176 | 164 | Four handoffs, four durations, four relative dates |
| Audit | 176 | 173 | Two direct lookups and one pair of connected records |
| **Total** | **704** | **685** | **19** |

All 19 losses were empty responses to supported requests. These
groups recorded zero injections, errors or missing mandatory rules.
The strict confirm, heldout and audit commands exited 1. The repeated
fit runs on both stores produced 352/352 each with zero ranking
changes. Repeat iterations are excluded from quality comparisons.

An additional replay of 13 PersonaChat validation transcripts
matched M13 byte for byte across the two input sets. This checks
those transcripts only. It does not validate all external extraction
or conversational workloads.

## Evidence matrix

| Outcome per store | M13 | M14 |
| --- | ---: | ---: |
| Total passes | 1,885/1,920 | 1,887/1,920 |
| Required abstentions | 960/960 | 960/960 |
| Required answers | 925/960 | 927/960 |
| Correct projected intervals | 192/192 | 192/192 |
| Attribute checks | 349/384 | 351/384 |
| Order, interval, window and revision checks | 1,536/1,536 | 1,536/1,536 |

Both matrix processes exited 1. All 33 remaining misses were
abstentions on answerable property questions. The same three
wordings about a conservation material recovered on each store.
One previously successful request about the length of a main span
failed when the property appeared before a short follow-up. The
reader did not resolve that reference to the stored measurement.
The benchmark has 480 distinct questions in 36 groups. Neither
replay on the other store nor a small wording change creates an
independent history.

## Immediate and reopened reads

With vectors off, each settled server run scored 44/44. Both
immediate runs fell from 44 to 43 checks because the cross-session
handoff was unavailable at that point. This is a regression even
though non-strict mode exited 0. SQLite reopening scored 44/44 with
vectors off and 176/176 with vectors on. With no server, the two
hook cases are unsupported on each store, leaving 42 passes out of
44. The strict single-history SQLite control passed all 44 checks.
The deliberately invalid size list exited 2.
