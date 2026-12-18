# M14 · What would make this answer true?

Start from [M13](m13-results.md) at `c6ff401`. The 32 disclosed
histories give 1,350/1,408. In the newest four, 25 of the 37 misses
exposed unsupported evidence, four missed disagreements, and eight
withheld supported answers. Six of those eight were temporal. The
[matched wording experiment](m13-independent.md) shows that the same
source can go from rejected to accepted when punctuation changes. A
better rank for that source cannot fix the decision. There is also a
separate completeness problem on paraphrased attributes.

## Decision

Compile a request into the evidence it requires. Use local learning
for uncertain textual alignment and deterministic checks for identity,
time, authorization, disagreement and what can be shown. An eligible
source is a candidate. The question is whether a visible assertion in
that source supplies the missing part of the request. Store no extra
copy of a person's history.

```mermaid
flowchart TD
    Q[Question or task] --> P[Compile intent and obligations]
    Q --> H[Existing hybrid search in an authorized snapshot]
    H --> S[Eligible ranked memories and visible episode text]
    P --> V{Which proof is required?}
    S --> V
    V --> D[Directed state or qualified preference]
    V --> C[Event, ordered pair or two documented links]
    V --> A[Property and rival claims]
    V --> T[One observation with matching anchors]
    T --> U{Clear match or clear mismatch?}
    U -->|Uncertain| M[Local quantized support estimate]
    M --> B[Check mandatory constraints]
    U -->|Clear| B
    D --> R[Select witnesses or withhold]
    C --> R
    A --> R
    B --> R
    R --> K[Project complete evidence within budget]
    K --> F[Validate privacy and publish at this revision]
```

* **Plan once.** Distinguish open retrieval, a short label, a factual
  question and a comparison using the request itself. Preserve literal
  code, non-English terms and broad task search. Carry time, subject,
  kinds and revision as typed request fields. Recognize questions with
  or without final punctuation. Do not select a more permissive route
  merely because the proof was inconclusive.
* **Build only the needed observations.** Bind the source ID or snippet
  index, allowed owner, predicate or action, object anchors, value,
  polarity, time and conditions as available. Reuse typed triples,
  current or historical versions, mentions and bounded clause parsers.
  The representation lives for one call. Different operators can use
  different fields. Neither a shared owner nor common function words
  nor a vector score fill a missing role. Only the explicit pair and
  link operators may combine sources to satisfy one request.
* **Use local learning selectively.** Train a small classifier from
  generated counterfactual pairs with no persona labels. Compare a
  fixed rule with floating point and signed 8-bit inference. The
  model estimates alignment from structural features, it cannot
  resolve an identity, supply a missing value, lift an exclusion or
  certify a duration. Keep decisive matches and mismatches cheap.
  Require a measurable benefit before making the learned path a
  default. Report its scope honestly. It is not a general language
  model or a replacement for the existing embedding model.
* **Resolve change in context.** Use explicit revisions and validity
  as authority, preserve compatible preferences and retain unresolved
  disputes. For “I used to prefer coffee, but since my surgery I've
  switched to tea unless I'm travelling”, the present default and
  prior preference have different conditions. Travel alone establishes
  neither drink. Keep qualifiers on the quoted source. If a necessary
  condition or effective date is unavailable, withhold that inference. A
  confirmed correction changes the ordinary durable record through the
  existing write path. No speculative online training from reads.
* **Deliver the proof.** Filter before rendering, budget accounting
  and exposure. A selected disagreement, relationship chain or event
  comparison must fit in full. Preserve mandatory rules, timeouts,
  historical isolation and final privacy validation. Instrument
  aggregate stages only, with no text, source IDs or learned profile
  in diagnostics.

## Boundaries and costs

The factual route inspects the existing first 24 eligible memories
and at most ten episode hits. Use only visible snippets, include any
required supplemental quote in the pack, batch detail reads and never
consult a current detail for a past revision. No extra storage scan,
new service, persisted inferred edge, schema migration, model download
or remote query. Keep existing deadline and reader policies. Measure
direct, uncertain and multi-source work separately where possible.
Design targets are 5, 25 and 75 ms respectively. The standard hybrid
gate remains p50 below 25 ms and p99 below 75 ms end to end.

## Alternatives and risks

Increasing top K can recover absent sources but also increases the
chance of finding a plausible distractor. Instrument the shortlist
before expanding it. A general cross-encoder on every pair would
compete with embedding and reader time. Test selective inference first.
A global summary would carry invalidation and deletion costs. Keep
the exact version and source available for each decision. Conservative
verification can suppress correct paraphrases. Count regressions,
source recall, false answers and abstentions separately. A tiny model
may fail outside the training grammar. Reserve new histories for one
independent test and keep deployment gated on that result.

See the [implementation and verification plan](m14-plan.md).
