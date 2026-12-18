# M16 · Which memories came back?

[Design](m16-architecture.md) · [Evaluation plan](m16-plan.md) ·
[Reproduction](m16-verification.md) · [Paired records](m16-quality.json)

## First run on four independent histories

**Hold release.** All three readers ran every check. M16 scored 148
out of 176 against a minimum of 173. It matched M15 on every delivered
response. All three strict runs exited 1. No expectation, identity
or reader was changed for a second attempt. The [fixture](m16-independent.sha256)
was sealed before development and scored after the candidate, reference
binaries and disclosed comparisons were frozen.

| Four new histories | M13 | M15 | M16 |
| --- | ---: | ---: | ---: |
| Passed checks out of 176 | 155 | 148 | 148 |
| Supported Recall out of 72 | 59 | 47 | 47 |
| Unsupported Recall returning evidence out of 44 | 5 | 0 | 0 |
| Complete primary evidence out of 68 | 52 | 40 | 40 |
| Complete episode evidence out of 16 | 16 | 16 | 16 |
| Correct conflict handling out of four | 1 | 1 | 1 |
| Cases with forbidden matches | 5 | 0 | 0 |
| Cases missing rules | 0 | 0 | 0 |
| Mean tokens per Recall | 172.2 | 107.0 | 107.0 |

Against M13, M16 removed five unsupported returns and lost 12
previously supported responses. Its 28 misses were all abstentions.
On 25 the correct response was answerable and on three it was
conflict. Every required episode was already returned by M15.
The four gains in previously examined histories came from this
same capability, leaving no room to improve it on these histories.

| Failure family | Missed | Observed pattern |
| --- | ---: | --- |
| Event order, interval and relative time | 12 | All three probes failed in every history |
| Address across changes and revisions | 6 | All six in one history, including a knowledge snapshot |
| Direct recall | 4 | Four questions about where an item is kept |
| Connected records | 3 | Both the handoff and a related detail were required |
| Conflicting records | 3 | The reader declined to answer without communicating the disagreement |

The [post-run trace](m16-witness/independent.md) found the required
records in the first three eligible positions on **all 28 misses**.
The decision layer selected none. No missed case reached the learned
passage score.

The four histories scored 39, 39, 32 and 38 out of 44. Failures within
a history are correlated. The 176 checks do not represent 176
independent users. All 16 privacy and erasure checks passed, as did
all 24 eligibility checks. Neither result certifies general safety.

## Previously examined histories

The candidate recovered four missing excerpts, all in the same four-history
group. These were the only changed outputs across 1,760 checks when
comparing with M15, excluding timing and diagnostics. All four changed
from abstention to answerable. Three were tool values where the request
allowed that source. One was a user message with untrusted sources
excluded. They cost 138 extra tokens in total. The 607 supported Recall
checks that passed on both versions used 81,064 tokens on each.

| 40 histories, first iteration | M13 | M15 | M16 |
| --- | ---: | ---: | ---: |
| Passed checks out of 1,760 | 1,639 | 1,629 | 1,633 |
| Supported Recall out of 720 | 669 | 607 | 611 |
| Unsupported Recall returning evidence out of 440 | 51 | 0 | 0 |
| Abstentions on answerable Recall | 47 | 111 | 107 |
| Complete primary evidence at ten out of 680 | 624 | 567 | 567 |
| Complete episode evidence at ten out of 160 | 153 | 142 | 146 |
| Correct conflict handling out of 40 | 24 | 25 | 25 |
| Missing rules | 0 | 0 | 0 |
| Cases with forbidden matches | 9 | 0 | 0 |
| Mean tokens per Recall | 166.0 | 100.8 | 100.9 |

M16 remains six checks below M13 overall. On the same histories it gained
57 checks and lost 63. Removing 51 unsupported exposures matters to a
durable agent that may act on its memories. The price remains high. M16
passed five supported Recall checks that M13 missed and lost 63. More
than a third of M16's 127 misses fall in the temporal category (50).
Conflict handling failed 15 times and multi-hop retrieval failed 15 times.
A second look at single passages cannot resolve many of these cases.

| Group of 176 | M13 | M15 | M16 |
| --- | ---: | ---: | ---: |
| Fit | 176 | 176 | 176 |
| Confirm | 176 | 172 | 172 |
| Heldout | 176 | 164 | 164 |
| Original audit | 176 | 173 | 173 |
| M8/M9 | 167 | 163 | 163 |
| M10 | 173 | 173 | 173 |
| M12 | 167 | 161 | 161 |
| M13 | 139 | 163 | 163 |
| M14 | 157 | 155 | 155 |
| M15 with the prior [identity repair](m15-identity.patch) | 132 | 129 | 133 |

The [earlier trace](m16-witness/README.md) found all 16 required
M15 excerpts among the candidates and none selected. The new reader
selected four. The four misses classified under erasure concern retrieval
*before* erasure. None of the four involved a forbidden match.
The repaired fixture is counted once. None of these 40 histories
estimates performance on unseen inputs.

## Public conversation retrieval

The [35 previously examined LongMemEval questions](m14-transfer/README.md)
measure coverage of tagged turns. Each build used a fresh SQLite store,
Granite 384, hybrid retrieval, 20 requested results and a 1,000-token
budget. The table counts complete target sets in the first ten turns.

| Sample | M13 | M15 | M16 |
| --- | ---: | ---: | ---: |
| Single session, user | 5/5 | 1/5 | 1/5 |
| Single session, assistant | 5/5 | 0/5 | 3/5 |
| Single session, preference | 4/5 | 0/5 | 1/5 |
| Knowledge update | 5/5 | 2/5 | 2/5 |
| Multiple sessions | 4/5 | 3/5 | 3/5 |
| Temporal reasoning | 5/5 | 2/5 | 2/5 |
| Complete target sets | 28/30 | 8/30 | 12/30 |
| Complete without `conversation_context_only` | 28 | 7 | 7 |
| Complete with that warning | 0 | 1 | 5 |
| Unanswerable questions returning memories | 4/5 | 2/5 | 2/5 |
| Mean turn nDCG at ten | 0.8302 | 0.2540 | 0.3873 |
| Tokens on 30 answerable questions | 29,016 | 8,211 | 9,465 |

M16 filled seven previously empty rankings. All seven had the warning.
Four contained every tagged target, three contained none. The latter
were two preference questions and one assistant question. Fourteen
rankings remained empty, and one multi-session result stayed partial.
The same two unanswerable requests still returned memories. Ingestion
rejected 35 writes for invalid input on each of M15 and M16. A complete
ranking does not establish a correct answer or a complete stored history.
An agent should use a qualified passage to clarify the question and
require separate evidence before acting.

## Did learned relevance help?

The [model](../../../tools/m16/README.md) ranked an answer-bearing
sentence first on 4,806 of 5,928 answerable SQuAD 2.0 development
questions. Stem overlap managed 4,742. Even its strict threshold
accepted 403 of 5,945 unanswerable examples. This is a reason to
keep passage relevance separate from factual support.

On the memory task, we replaced all three score calls with the constant
`1.0` in a [separate build](m16-verification.md). We kept the scope,
source, speaker, noun class, vector, warning and competition checks.

* Every scored output on all 40 histories matched M16, including
  evidence, delivery status and token counts. The new reader recovered
  the four excerpts without help from the learned score. This comparison
  does not isolate the effect of each deterministic check.
* On the public sample, the constant scored **13/30 complete** with six
  qualified and seven unqualified. The learned score displaced one
  complete preference ranking with a miss. It also avoided an irrelevant
  assistant ranking and shortened two other misses. It saved 444 tokens
  across the 30 questions. Both versions returned memories on the same
  two negative probes. Neither has a demonstrated factual advantage.
* M15 and both M16 versions passed the same 1,887 of 1,920 evidence
  checks on each backend. All 33 remaining misses per store concern
  attributes. All 192 date projections were correct. The M16 wording
  run matched M15 byte for byte, with 36 supported responses and 72
  empty abstentions. Eleven additional runtime configurations matched
  M15 on pass and exposure counts.

The result argues against widening the model's authority. Before
retaining it as a filter, require better discrimination between a
passage containing the requested value and a related passage where
that value is absent. The constant comparison used disclosed histories
only. We did not select a new candidate after seeing these scores.
