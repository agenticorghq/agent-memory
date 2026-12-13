# Evidence and time for long-lived agents

This is the design for one joint release of M8 and M9. The baseline is
`34c7772`, with engine `9b62362`. Read the [M7 assessment](m7-results.md),
[implementation handoff](m8-m9-work.md) and [review and gates](m8-m9-verification.md)
together. The original measurements remain immutable.

## What this subsystem owes the agent

A person can remember a change of jobs, be uncertain about the exact day and
still keep a commitment made before the change. The host needs to distinguish
all three. Memory stores observations and revisions, delivers active policy,
recovers evidence and describes uncertainty. The host owns the conversation,
planning, decisions and action permissions. Recall must never invent a value,
promote its own inference to an observation, or assume a related document
answers the question.

| At this boundary | What must survive | What can go wrong |
|---|---|---|
| Turn start | Agent identity, user binding, relationship, current rules, reminders and session isolation | Reusing another person's pinned bytes or losing a due commitment |
| Request for a fact | Subject, relation, qualifiers, cited source, trust and confidence | Combining the name from one object with the price of another |
| Narrating an event | Dated events, event order and distinct source references | Inventing an endpoint, answering from a future event or forgetting both events under pressure |
| Revising a belief | Separate time of validity and time of acquisition | Supplying today's corrected answer when asked what the agent knew last week |
| Capture and recovery | Complete durable receipt, idempotency, async validation and retry | Treating an acknowledged episode as an already established fact |
| Long-term maintenance | Protected commitments and identity, bounded work, privacy epochs and erasure | Resurrecting erased history through a cache, background job or old snapshot |

M8 and M9 primarily change the middle three rows. The other rows are
regression obligations. Keep ingestion, the durable writer, background
workers, hydration, consolidation, retention, caches and deletion protocols
intact. No new per-agent state accumulates across turns. No external
inference is permitted on a read.

## Diagnosis before code

I re-counted the saved first runs. Both engines scored 144/176 on the M7
audit. In M7 the 32 failures partition into 20 unsupported answers, eight
empty positive packs involving time, and four other decisions. Fifteen
negative Recall calls had structured injections. Five more contained
rendered facts with empty structured lists. The count is 20/44 once per
negative Recall. The other four absence checks use Context. No forbidden
private or erased content was observed.

| Existing path | Why it matters | Decision |
|---|---|---|
| `recall/seeds.rs` and `decision.rs` | Explicit selectors populate `named`. A mention spotted in the question can seed a search without taking the named decision path. | Reuse authorized identity resolution. Keep explicit selectors, spotted entities, weak session focus and pending hints distinct. |
| `read/lexical.rs` and `decision.rs` | Terms are OR-ed. A hit can be only a function word. The compact-query check excludes phrases with stop words. | Assess meaningful corroboration in an eligible record. Preserve exact identifiers, evidence in detail, strong paraphrases and legitimate list requests. |
| `decision/support.rs` | A copular preposition can turn “gap in days” into a demand to find “gap” in one source. Other missing properties pass through. | Classify a supported comparison before testing single-source properties. Support a property and its referent together. |
| `recall/history.rs` and the model predicate registry | Historical candidates are already versioned and bounded. A typed assertion may use different vocabulary from the question. | Interpret canonical predicates within the selected snapshot. Never consult current projections to reconstruct old state. |
| `recall/temporal.rs` | Optional boosts use time as a ranking cue. A boost alone cannot demonstrate both event endpoints. | Resolve the requested time window, match events and retain source IDs for derived intervals. |
| `recall/mod.rs` and `pack.rs` | The original decision precedes the final token and item cuts. Suppressing structured memories leaves rendered text possible. | Use the same evidence for the decision, rendered answer and typed result. Recheck required IDs after packing. |

## Read architecture

```mermaid
flowchart TD
    A[Authorized Recall] --> B[Pin snapshot and privacy epoch]
    B --> C[Resolve subject and policy]
    C --> D[Existing lexical, graph, dense and episode search]
    D --> E[Eligibility, ranking and bounded evidence]
    E --> F{What support is required?}
    F --> G[M8 property or phrase]
    F --> H[M9 event window or comparison]
    F --> I[M9 versioned attribute]
    F --> J[Existing topic, list and multi-hop paths]
    G --> K[Support decision and required sources]
    H --> K
    I --> K
    J --> K
    K --> L[Pack with policy and token budget]
    C --> L
    L --> M{Required sources delivered?}
    M -->|Yes| N[Typed and rendered output]
    M -->|No| O[Abstain and retain mandatory policy]
    O --> N
    N --> P[Recheck privacy epoch before returning]
```

One decision point owns the four existing statuses. The evaluator may keep
eligible evidence, select a subset with required IDs, or withhold it. It
cannot add evidence. An unresolved subject takes precedence. An explicit
time comparison with insufficient endpoints cannot fall through to a
one-row property answer. Ordinary broad search retains the current fusion
and ambiguity behavior. A conflict or choice should remain visible to the
host. Never suppress competing values just because one is ranked higher.

### M8 evidence semantics

Use bounded, deterministic parsing for questions where the requested
property is identifiable. Strip subject aliases from the support vocabulary
only after subject alignment. The relation and referent need support in
the same admissible observation. For example, a bicycle's serial number and
a camera's price do not prove the price of the bicycle. An exact alias for a
property can establish equivalent meaning. Shared generic words, a repeated
question, negation, numeric overlap or another subject's value alone cannot.
When a request is too broad to parse safely, retain the established retrieval
path. Do not treat every multi-hop question as a single-source request.

For short unscoped phrases distinguish search signal from function words.
Retain distinctive exact hits, direct detail support and strong independent
semantic matches. Never use a filtered-out vector, a rule or weak focus
as evidence for the fact. Include eligible episode snippets when deciding
support. A snippet is evidence only for what its selected text establishes.

### M9 time semantics

Three clocks remain distinct. The conversation clock anchors relative
words, overridden by an explicit `as_of` for that request. Effective time
selects a half-open validity interval. `known_at_revision` caps what was
recorded. Current mandatory policy and erasure still apply at read time.
An unavailable revision is an error. A truncated 4,096-record historical
window must retain its warning. Never widen a historical read to today's
vector, name, relationship or graph projections.

Use event `valid_from` as the effective event instant. Explicit day windows
are half-open UTC days, including leap days and days before the epoch.
A pair requires distinct supported events. Order by instant, with a stable
tie break for equal instants. Compute the difference of UTC day numbers,
so two observations on one day have a zero-day span. Sub-day elapsed time,
business days and ambiguous calendar units require separate semantics.
Do not label a calendar-day count as any of those.

A calculation is a read-time projection. Both endpoints must fit. Expose
a compact chronological reference pair and calendar-day count with the
answer, budget the line in text and send no hidden refs when the client
omits structured memories. Do not write a synthetic event. A one-day
lookup can succeed with one event. An unsupported comparison, a missing
endpoint or a pack cut cannot produce a one-sided duration.

### Resource and compatibility budget

- Reuse the initial eligible shortlist, bounded to 24 for support checks.
  Reuse the existing 2,000-byte query cap, selected snippets and the
  per-call snapshot. Skip secondary analysis for ordinary broad retrieval.
  No corpus scans, extra workers, persistent caches or per-row remote work.
- Preserve the original k, token budget, mandatory policy and typed wire
  numbering. Add only an optional output projection if the host needs
  derived information. Old readers retain source memories. Generate from
  the [interface IDL](../../agent-memory-interfaces.md), never by editing
  generated artifacts. No new input requirement or on-disk migration.
- Review both latency and quality before adopting a change. A shorter
  empty answer is not a speed improvement. Maintain the existing writer
  sync, checkpoint safety, scheduled work and bounded memory policy.

## Scope of the claim

The design is a bounded local verifier for supported language and structured
time. Semantic entailment in arbitrary language, general conflict reasoning
and model extraction remain separate problems. The [evaluation plan](m8-m9-verification.md)
keeps those limits visible. Reliability claims need observations across
the entire lifecycle, including restart, mixed load and deletion.
