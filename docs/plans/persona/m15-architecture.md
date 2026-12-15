# M15 · Evidence in conversation and SQLite reader occupancy

Baseline `b819dde` · [Implementation plan](m15-plan.md) ·
[M14 results](m14-results.md) · [Read service](m14-service.md)

M14 withheld every unsupported negative fact in its independent audit.
It also lost nine supported cases. On the [transfer probe](m14-transfer/README.md)
the 27 target turns behind 21 lost questions all reached the verifier.
A turn ID alone cannot establish that its answer was visible. A second
risk affects every branch of Recall. At 25 arrivals per second with long
queries M14 returned 164 busy errors in three runs. A read connection
can remain occupied for almost the entire local forward pass.

## Design

Separate finding a relevant conversation from proving a claim. Use
the smallest complete visible statement that answers a factual request.
For explicit requests for guidance or a discussion, identify relevant
prior context and tell the caller what that evidence means. Require
the request itself to license this distinction. Preserve explicit
abstention, ambiguity and conflict as usable outcomes for a durable
agent. Do not write a new memory, infer an enduring belief from a
suggestion, or run a remote model.

```mermaid
flowchart TD
    Q[Recall request] --> P[Classify task and bind explicit referents]
    Q --> A[Admit optional query embedding]
    A --> E[Single authorized evidence snapshot]
    E --> H[Ranked visible rows and bounded snippets]
    P --> D{What does the caller need?}
    H --> D
    D -->|State, property, preference, link| S[Typed proofs and effective versions]
    D -->|Order or elapsed time| O[Compare accounts and dated occurrences]
    D -->|Personal fact| F[Speaker, relation, object and answer span]
    D -->|Discussion or guidance| L[Anchored context with explicit qualification]
    S --> K[Project and charge complete evidence]
    O --> K
    F --> K
    L --> K
    K --> V[Validate privacy and publish at this revision]
```

### Decision and evidence

1. Preserve existing labels, literals and procedure search. A question
   asking what happened, who acted, whether something is true, or what
   a user prefers retains its proof requirements, including in polite
   wrappers and follow-ups. A request to find prior discussion or
   suggest an idea may use a context route only with distinctive topic
   support in a visible passage. Return a small set with an explicit
   warning and a non-assertive status. Avoid handing a downstream
   agent an unsupported answer under the guise of context.
2. Resolve a short referring expression only with an unambiguous local
   antecedent. Preserve every scope, trust, temporal and validity
   restriction. Typed state, links and conditions stay authoritative.
   A failed specialized proof cannot fall through to general retrieval.
3. Use a request-local view of up to 24 eligible memories and ten
   eligible snippets. A bounded scan may find a complete statement
   outside the 400-byte rendered prefix. Charge any required verbatim
   quotation to the same source, sanitize it on render and drop both
   together. Do not join neighboring speakers, clauses, or chunks to
   manufacture support. A first-person assertion must preserve actor,
   action, distinguishing objects, modifiers, polarity and value type.
   Existing detail reads remain batched, current only and scoped.
4. Rival reports can describe two opposite orderings of the same
   operations. Compare normalized directed claims before selecting
   events. A real dispute requires two distinct visible witnesses.
   Calendar calculations still require two dated, unambiguous
   occurrences. Never use a report timestamp as an occurrence by
   inference. Withhold an incomplete pair under a tight pack budget.
5. Keep allocation and tokenization bounded. No new index, background
   learner, schema, cache of source text or protocol field. Observe the
   route and count verified and delivered evidence on the existing local
   trace. Do not store queries, identities or labels there. Use synthetic
   counterfactuals for development. Score transfer separately because
   retrieving a relevant turn does not prove a correct answer.

### Reader lifetime

SQLite currently asks Recall to release its admission snapshot when
the last shared slot is occupied or checkout has blocked. A pair of
cold encodes can still occupy two readers. Move the signal earlier for
eligible cold jobs. Measure the effect on both short and long inputs.

```mermaid
sequenceDiagram
    participant R as Recall
    participant S as SQLite
    participant E as Query pool
    R->>S: Bounded checkout and read privacy epoch
    R->>E: Resolve cache ticket or submit cold job
    alt Job admitted and split requested
        R->>S: Release admission snapshot
        E-->>R: Vector or original cutoff
        R->>S: Checkout with remaining wait allowance
        R->>S: Check epoch and collect all evidence
    else No split
        R->>S: Continue in existing snapshot
    end
    R->>S: Validate before publication
```

Keep the ordinary reader reserve, aggregate wait limit, deadlines,
late-job policy, query-cache isolation and historical exclusions.
The admission snapshot contributes no evidence to a split read.
Retain existing behavior on cache hits, disabled vectors and the
memory store. A connection win is useful only alongside usable
answers. Measure busy responses, queueing, late and disabled vectors,
successful full-vector Recall, context and capture tails, WAL growth
and capacity. Do not improve a percentile by dropping requests,
shortening the input, increasing deadlines or turning off retrieval.

## Changes following the disclosed trials

The [development comparisons](m15-plan.md) identified two distinctions
to preserve.

1. A captured turn can be the sole witness to a personal location.
   The episode generator carries a request-local user-role flag at each
   of its ten positions. Only a visible, non-external user message
   without a separately attributed author qualifies. Use the existing
   episode proof for a past placement. A conflicting placement or a
   matched denial blocks selection. Preserve the excerpt channel and
   budget. This does not turn the excerpt into a durable fact.
2. Splitting every cold checkout prevents lexical work from overlapping
   the encoder on an idle store. Preserve that overlap for a lone reader
   with capacity for ordinary reads. On the default four-reader pool,
   one busy Recall and a second cold call trigger release before all
   three Recall slots are taken. A one-connection pool releases on the
   first cold call. This is a nonblocking hint. A contended pool lock
   also favors early release. Existing hard pressure and deadline
   checks still apply.
