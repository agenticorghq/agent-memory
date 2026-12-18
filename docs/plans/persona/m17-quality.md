# M17 · What changed in Recall

[Architecture](m17-architecture.md) · [Evaluation plan](m17-plan.md) ·
[Paired results](m17-quality.json) · [Reproduction](m17-verification.md)

**M17 changed no delivered answers on the four independent histories.**
M16 and M17 both passed 158/176 (89.8%). They fell 15 checks short
of 173. Every miss was an abstention. Both readers completed the
first scoring run with strict exit 1. We retained that run and made
no changes to the reader or expectations based on it.

## Four new histories

[Fixture and scoring inputs](m17-independent.sha256) were pinned in
`f34bf56`. Three setup checks passed in a disposable M16 export.
We froze the new reader, the comparison binaries and the earlier
histories' results before running this evaluation.

| Measure | M16 | M17 |
| --- | ---: | ---: |
| Supported answers on 72 answerable Recall requests | 58 | 58 |
| Unsupported answers on 44 absent requests | 0 | 0 |
| Missed answerable requests | 14 | 14 |
| Correctly identified disagreements | 1/4 | 1/4 |
| Correctly identified ambiguous requests | 3/4 | 3/4 |
| All checks with a missing rule | 0 | 0 |
| All checks with forbidden evidence | 0 | 0 |
| Tokens on the 58 shared correct answers | 7,082 | 7,082 |

The prior [M16 score of 148/176](m16-quality.md) came from different
histories. Comparing that score to 158 would overstate progress. On
the same new inputs the two builds have the same pass/fail results,
ranked references, snippets, delivery surfaces and token counts.
Each abstained 62 times, correctly in 44 cases (71.0% precision).
The other 18 calls needed an answer, a conflict or a clarification.

| Where all 18 misses occurred | Misses |
| --- | ---: |
| Everyday fact or routine | 4 |
| Handoff across records | 3 |
| Ordering two events | 3 |
| Calculating an interval | 2 |
| Finding the previous day's event | 2 |
| Incompatible reports | 3 |
| Missing context for a unique answer | 1 |

A concrete limit appears in [the new scenarios](m17-independent/scenes.rs).
One speaker stores clean biscuit cutters in a basket. The question asks
where they are after being washed and put away. The verifier can check
an explicit storage assertion and a named actor. It does not derive
that state from the sequence of actions in this question. Another
request asks how a player submits an appeal to a desk identified in a
separate record. A recipient and a location are insufficient to prove
a submission procedure. These examples illustrate the limits of the
routes. They do not establish the stage of every failure.

## Same 44 previously disclosed histories

| Group | M16 | M17 |
| --- | ---: | ---: |
| Fit | 176 | 176 |
| Confirm | 172 | 172 |
| Held out in the original suite | 164 | 164 |
| Original audit | 173 | 173 |
| M8/M9 | 163 | 163 |
| M10 | 173 | 173 |
| M12 | 161 | 161 |
| M13 | 163 | 163 |
| M14 | 155 | 156 |
| M15 with the registered identity correction | 133 | 139 |
| M16 | 148 | 156 |
| **Passed out of 1,936** | **1,781** | **1,796** |
| Supported Recall out of 792 | 658 | 673 |
| Unsupported returns out of 484 | 0 | 0 |
| False abstentions on answerable requests | 132 | 117 |
| Mean tokens across all Recall requests | 101.46 | 102.01 |

There were 15 gains and no losses. Twelve gains came from **two**
residence histories, each tested at six current, effective-time and
knowledge-time checkpoints. All six in each history shared the same
question. The other gains were two interval requests and one
previous-day lookup. One already-correct ordering answer delivered
the two records chronologically and reported a verified five-day
interval. Both records explicitly date their occurrence.

These gains cover four histories and were measured on known inputs.
Neither the new handoff logic nor the report comparisons gained a
passing checkpoint on these groups. They have positive and adversarial
unit tests. Reliable transfer to other phrasing remains unproven.

On these histories the temporal category rose from 285 to 298
out of 352 and temporal revision improved from 42 to 44 out of 44.
All other category counts were unchanged. Abstention precision
rose from 484/635 (76.2%) to 484/620 (78.1%). The four remaining
misses in the privacy category concern [retrieval before deletion](m16-quality.md).

## What changed since M13

The [M16 comparison](m16-quality.json) scored M13 on the same
40 disclosed and four then-independent histories. All 11 M16
report hashes in those two groups match the M16 inputs here.
We summed the recorded M13 counts across both groups. M13 has
no score on the four new M17 histories.

| Same 44 histories | M13 | M16 | M17 |
| --- | ---: | ---: | ---: |
| Passed out of 1,936 | 1,794 | 1,781 | 1,796 |
| Supported answers out of 792 | 728 | 658 | 673 |
| Evidence returned on 484 unsupported requests | 56 | 0 | 0 |
| Cases with forbidden matches | 14 | 0 | 0 |
| Abstentions on answerable requests | 60 | 132 | 117 |

M17 passed two more checks overall than M13. It returned evidence
on 56 fewer unsupported requests and gave 55 fewer supported answers.
These counts describe different measures and cannot be added to
reconstruct the total. The unresolved problem is recovering supported
answers without reintroducing unrelated or forbidden evidence.

## Other checks on the same build

* The evidence matrix stayed at 1,887/1,920 on both stores. No case
  changed status. All 108 alternate-wording deliveries matched. The
  36 supported requests returned evidence and the 72 overlap and
  unrelated controls withheld it.
* The ordinary memory and SQLite controls retained their outcomes.
  Each passed 176/176 settled checks with vectors, 44/44 settled
  without them and 43/44 in immediate mode. The in-process variant
  without the server passed 42/42 executed checks. Reopened SQLite
  passed 44/44 without vectors and 176/176 with them.
* Fresh ingestion of the 35-question public sample returned every
  required turn in the first ten hits on 12 of 30 positives for each
  build. Five of those twelve were context-only leads. Seven had no
  context-only warning. Both readers returned memories on two of five
  negatives. Both recorded 35 refused writes. This is retrieval
  evidence on a small sample. It cannot certify downstream answers
  or a general absence guarantee.
