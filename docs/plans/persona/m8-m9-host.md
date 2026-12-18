# Using evidence and time in a durable agent

Use [Recall](../../agent-memory-interfaces.md#82-recall) when a turn
depends on a remembered fact. Keep the memory response tied to the
agent, session, effective time and knowledge revision that produced it.
Apply mandatory policy even when the answer is uncertain. The host owns
planning, tool permissions and the final words sent to the user.

## Deciding what to say

| Result | Host behavior |
|---|---|
| `answerable` | Check that the selected sources actually answer the question. Cite them. Retrieval scores are relative weights. |
| `abstain` | Say which information is missing. A related fact, a reminder or a rule cannot fill the gap. |
| `ambiguous` | Ask the person to identify the intended subject or qualifier. Use a stable reference for the next request. |
| `conflict` | Preserve both accounts. Seek clarification or stronger evidence. A small `k` may hide one side even though the status reflects both. |
| Revision unavailable or request failed | Report the failed read. A failed look-up says nothing about whether an event happened. |

Inspect warnings and degradation flags before relying on completeness.
In particular, `knowledge_window` means the historical scan reached its
limit. A negative in that window cannot establish that something never
happened. Erasure and active policy still apply to past reads.

## Remembering a change

A correction received on Friday may take effect on Tuesday. Set
`as_of` to Tuesday to ask what was valid then using everything known
today. Add the `known_at_revision` returned by a read on Wednesday to
ask what the agent could have reported then. A finite correction can
split the original interval. When the old value resumes, keep its new
source reference. The same value need not mean the same record.

## Describing an interval

For a supported comparison, with structured memories enabled, both
event records accompany a projection like this example.

```json
{
  "event_span": {
    "first_ref": "m-0000000001",
    "last_ref": "m-0000000002",
    "calendar_days": 1
  }
}
```

Resolve both references in the same response. The count is the number of
UTC calendar dates crossed between `valid_from` timestamps. A change
from 23:59 to 00:01 across midnight counts as one calendar day. For exact
elapsed hours use the two original timestamps. Equal instants can have a
stable display order without implying causal order.

When either endpoint cannot fit, no partial span is delivered. For a
truncated pack, retry with `k` of at least two and enough tokens for both
events and mandatory policy. A missing span alone is inconclusive.
Older servers, text-only output and unsupported wording can all omit it.
Avoid writing this calculation back as another observed event.

## Limits

Property and event interpretation uses deterministic English-language
patterns and a shortlist of up to 24 memories. Wording, implicit owners
and specialist synonyms can change the outcome. A supported observation
may be quoted with a short detail when it fits. Longer details can still
be inspected separately through `Get`. Keep the original trust level,
source and revision with any quote supplied to the model.
