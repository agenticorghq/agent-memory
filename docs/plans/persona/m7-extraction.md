# M7 live extraction and grounding

**Keep this small model behind review.** On each of two batches, only
three of the five memories accepted by the final validator were supported
by their cited messages. The stricter checks reduced false claims and
also withheld some good ones. Unattended promotion would still put bad
evidence into a personal profile.

## Two live runs

The [reproduction guide](m7-reproduction.md) specifies the public data,
42 preselected user turns, prompt, hashes, local server and Rust client.
Each pass used the same ten human-written PersonaChat roleplay dialogues
in order, in separate scratch stores. The histories contained 138 messages.
Qwen2.5 1.5B Instruct Q4_K_M ran on the CPU through llama.cpp. No paid
inference service was involved.

| Live run | Completed jobs | Failed jobs | Proposed memories | Stored | Labeled turns cited | Successful input / output tokens | Wall time |
|---|---:|---:|---:|---:|---:|---:|---:|
| A, M6 `9dfa012` | 7/10 | 3 | 43 | 17 | 12/42 | 11,271 / 7,047 | 910.22 s |
| B, M7 `34370a1` | 6/10 | 4 | 33 | 5 | 4/42 | 9,638 / 5,343 | 867.69 s |

Jobs without usable responses contribute no stored memories. Their token
use is unknown. A job that completes can include field-level rejections.
The counts of those rejections cannot be subtracted from the proposal counts.
These are offline worker timings on a shared two-CPU runner. The server
used temperature zero, yet the two batches of generated claims differed.
The live totals therefore mix differences in generation with differences
in validation. The separate legacy replay still lacks its recorded answers.

## Holding model responses fixed

For each batch we passed the recorded responses through both versions of
the normal extraction worker and validator, with fresh scratch stores and
the original inputs. We read stored memory text and citations back using
the engine. Replay of each live run on its own build reproduced its store
metrics. We also replayed both saved batches on the calendar repair
`d857b5e` and the frozen candidate `9b62362`. Both reproduced the stored
text, citations, rejections and metrics on `34370a1` byte for byte.
Each row includes all ten dialogues in the coverage counts.
Only jobs with a saved response are available to replay.

| Fixed batch | Validator | Stored | Supported by citations | True elsewhere only | Unsupported or wrong speaker | Selected claims captured with correct evidence |
|---|---|---:|---:|---:|---:|---:|
| A | M6 | 17 | 4 | 5 | 8 | 3/42 |
| A | M7 | 5 | 3 | 0 | 2 | 2/42 |
| B | M6 | 20 | 4 | 12 | 4 | 3/42 |
| B | M7 | 5 | 3 | 2 | 0 | 1/42 |

Batch A contained five supported proposals, 15 true elsewhere and 23
unsupported. Batch B contained five supported proposals, 20 true elsewhere
and eight unsupported. In each batch only three proposals captured a
preselected claim with the correct evidence. A validator cannot recover
facts the extractor never proposes.

The change requires at least half the distinct content stems of a claim
in a single eligible sentence, using the index's Porter stemmer. It checks
explicit user and assistant attribution and filters common second-person,
conditional and wish constructions. The original source offsets and trust
floor are preserved. Word overlap can still miss a paraphrase or overlook
an invented qualification. For example, reporting the duration of a life
event does not establish that the speaker enjoyed it.

## How claims were reviewed

Two independent model reviewers saw the dialogue, the proposed memory and its
cited positions, without the validator decisions. Repeated proposals with
the same text and citations in the same dialogue were graded once. The reviewers
agreed on the three-way category for 58 of 70 distinct proposals. We checked
disagreements against the messages and reconciled label matches separately.
This is a small, model-assisted assessment. It has no human adjudication.

A supported claim needs the correct speaker and support for every substantive
assertion in the cited messages. We accepted ordinary conversational implications
such as responding favorably to an activity, and rejected invented details
such as inferring a living arrangement from pet ownership. A true statement
with the wrong source is counted separately. Capturing a labeled fact requires
its substance and correct evidence. Merely citing the turn is insufficient.

The initial setup trials used the project-oriented Agent prompt. A timeout,
an incomplete response and invented feedback on a synthetic probe motivated
switching to the existing Conversation profile. One intermediate validator
run was stopped after its first dialogue when the source checks changed.
Those development trials are excluded from both ten-dialogue comparisons.
The live source material was used to develop the validator. It is separate
from the sealed retrieval evaluation.
