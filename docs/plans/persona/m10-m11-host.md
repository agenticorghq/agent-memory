# Reading evidence over a long-running conversation

Keep a person's current commitments, preferences and permissions separate
from the facts retrieved for an individual answer. Recall is a read. A
low score, a conflict, an omitted source or a failed lookup gives the
host no authority to cancel a reminder, withdraw a rule or overwrite a
belief. The [existing host guide](m8-m9-host.md) covers corrections,
knowledge revisions and superseded facts.

## What to do with two events

Suppose someone asks how much time passed between repairing an instrument
and shipping the replacement part. Check the response envelope for errors
and warnings, then inspect the sources in the same response.

| What the host received | What it can say |
|---|---|
| A structured `event_span` with two distinct, visible references | Describe the events and report the UTC calendar day difference. Include both references. |
| Two sources and `meta.warnings` containing `event_span_unverified` | Describe what the observations say. Explain that their order and interval are uncertain. A note about an earlier repair can have the date of the later shipment. |
| Missing `event_span` with no warning | Check the response format, server support and evidence. The absence of a span gives no information about whether the events took place. |
| `abstain` with a truncated response | Retry with enough room for both events and mandatory rules if the comparison matters. Do not remove the subject, scope, revision or time window. |
| `abstain` without truncation | Ask for a missing event or a more specific description. Avoid manufacturing a timeline from two high scores. |

Protocol 1.3 introduces the response warning. It requires no request flag.
With text rendering enabled, the evidence itself includes a caution about
unverified comparisons. A structured-only host must inspect the envelope.
Never infer order from a ranking. A caller that needs certified arithmetic
must check for the structured span. Keep the user's time zone separate
from the UTC date calculation.

## Choosing between accounts

A fact about a meeting does not necessarily establish its cost. When the
user asks about a property, the value and the property have to belong
to the same observation. Preserve the subject and qualifiers in any
follow-up. Even a well-formed match can be wrong under paraphrase, so
inspect the quoted source before acting.

*Since 30 December 2026 the text of a recall tells the reader what to do with
two memories that answer: give both if both can be true or if people disagree,
else the newest, unless one of them is marked untrusted, suspect or stale
([AM-ADR-168](../../REVIEW.md)). The two points below are the older, stricter advice for hosts that decide without a reader.*

* For `ambiguous`, ask which context applies. A season or a site can
  distinguish two otherwise plausible choices.
* For `conflict`, show the competing evidence and request a correction
  or a more authoritative source. Keep uncertainty visible until it is
  resolved. Do not let lexical score, receipt order or message recency
  settle a disagreement.
* For `answerable`, cite what the evidence establishes. A supported
  observation of a plan to buy a ticket does not prove a purchase.
* For `abstain`, withhold the missing fact. Mandatory rules still apply.

When Recall selects competing sources together, a budget that would
expose only one side causes that selection to be withheld. The status
still identifies a conflict or an unresolved choice. Do not use
another agent's store, a current alias or a less restrictive request to
fill a gap. When people correct a fact, write the authorized correction
with its effective time and preserve the distinction between what was
true and what was known at the time.

## Performance and safety boundaries

The vector shortlist can surface a candidate. It cannot certify a
property or a date. The new CPU path uses the same tokenizer and model
and retains the general encoder for unsupported inputs. Existing code
widths, snapshots, WAL settings, privacy checks and model hashes are
unchanged. No migration or memory rewrite is needed. See the
[API reference](../../agent-memory-interfaces.md#82-recall) for the
output contract and the [verification plan](m10-m11-verification.md)
for release criteria.
