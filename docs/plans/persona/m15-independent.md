# M15 · Four new histories

**No improvement on these histories.** Both readers passed 101 of the
144 checks that ran on the frozen input. An identity formatting error
prevented a complete first evaluation. After a namespace-only repair,
both passed 129/176 (73.3%). That replay falls 44 cases short of the
173 required for release.

[First comparison](m15-first-pair.json) ·
[Separate replay](m15-replay-pair.json) ·
[Reproduction and incident details](m15-verification.md)

## What counted

Four histories were prepared separately from the reader and sealed at
`e26458c`. The [manifest](m15-independent.sha256) covers the original
fixture, generator, scorer and replay code. We compared M14 `b819dde`
and M15 `ae9e0d1` at seed 42 with SQLite, the server and Granite 384.
The standard audit was restored and matched its earlier outcomes
after each comparison. Both readers returned strict exit 1 each time.

| Observation | First run, each reader | Namespace replay, each reader |
| --- | ---: | ---: |
| Completed | 144/176 | 176/176 |
| Passed | 101 | 129 |
| Failed among completed | 43 | 47 |
| Errors / blocked | 4 / 28 | 0 / 0 |
| Negative factual Recall exposing evidence | 0/32 | 0/44 |
| Correct / all explicit abstentions | 32/74 | 44/88 |
| Primary evidence complete at ten | 34/64 | 36/68 |
| Required episode evidence complete at ten | 0/12 | 0/16 |
| Shared positive Recall successes | 29 | 29 |
| Tokens on those successes | 2,302 | 2,302 |

The original setup omitted the namespace from all four identity
strings. The [repair](m15-identity.patch) was committed at `8083704`
before the replay. The repaired histories are already disclosed.
They provide coverage for the 32 missing executions. They cannot
replace an independent release test.

The repair changed no pass/fail outcome or ranked memory or snippet
list on the 144 previously executed checks. On the full replay the
two readers agreed on status, ranked evidence, rule IDs and tokens
for every case. The four history scores were 34, 26, 34 and 35 out
of 44. These are four related sets of checkpoints. A tie on them
cannot establish equal performance on other conversations.

## All 47 replay failures

| Group | Misses | What happened |
| --- | ---: | --- |
| Required conversation excerpts | 16 | Four newly visible future messages, four permitted tool messages, four ordinary user messages and four pre-erasure attributions lacked the required excerpt. |
| Preference | 9 | Four historical choices, three compatible choices and two current choices were withheld. |
| Residence and time | 6 | One history lost five effective-time checks and one knowledge snapshot. The question used “home town” and the records described a form and its correction. |
| Event order or interval | 4 | Two histories each lost the order and interval questions. The four calculations that did appear used the expected endpoints and correct UTC day counts. |
| Direct fact | 4 | The reader withheld each description of a person's routine when queried in other words. |
| Linked records | 4 | The question required a source linking a person to an object and a separate statement of its property or location. Neither build supplied both. |
| Conflicting accounts | 4 | One microphone dispute displayed both reports as ambiguous. The other three disputes ended in abstention. |

Of the 47 failed checks, **44 were abstentions**, one was ambiguous
and two were answerable with a missing witness. The two incomplete
answers gave the attributed fact without its required source message.
All 12 checks for present and historical reads after erasure and stale
job handling passed. The four misses in the privacy category occurred
before erasure. No required rule was missing across the 20 rule checks.

## Interpretation

The new location proof accepts a past action spoken by the user.
The new excerpts instead require interpreting instructions, future
statements, inventory lookups and offers by a named author. A
separate problem affects assertions about an object reached through
a relationship. A request can omit the name of the intermediate
object entirely. The existing readers remain brittle in both settings.

Keep the gates closed. The next comparison needs fresh histories,
the [identity preflight](audit-identity-preflight.rs) and a way to
distinguish a missing candidate from a rejected statement or dropped
witness. Preserve the negative controls when measuring recovery.
