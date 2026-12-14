# M12 · Evidence, read isolation and durable throughput

## Scope and order

Start at `55222ab`, the [M10/M11 report](m10-m11-results.md). The last
independent set is now disclosed. **1,028/1,056** known checks passed on
that engine. Keep these 24 histories separate from a new set of four.
One integrated milestone covers four related priorities. A different
read schedule can change what evidence arrives, and a writer holding
a lock can delay both policy hydration and Recall.

1. Publish this design and its [verification plan](m12-verification.md).
2. An isolated author writes the new histories. Freeze their digest
   with the original harness before assigning production work.
3. Run evidence, read isolation, durable writes and test development
   in parallel. Give each source file one owner.
4. The lead reviews diffs, exercises failure paths, integrates and
   freezes a candidate, then compares it with the original build.
   Keep the first new evaluation and all failures. Publish to the
   engineering branch only.

## Read and evidence path

```mermaid
flowchart TD
    A[Authorized call and original deadline] --> B{Operation}
    B -->|Context| C[Short read for policy and continuity]
    B -->|Recall| D[Bound long reads per SQLite store]
    D --> E[Single evidence snapshot and privacy epoch]
    E --> F[Vectors, lexical search, graph and eligible episodes]
    F --> G[At most 24 eligible ranked memories for decisions]
    G --> H[Check linked facts, property values and competing claims]
    G --> I[Check endpoint identity, action and time window]
    H --> J[Pack complete evidence and mandatory policy]
    I --> J
    C --> K[Release read and validate current privacy]
    J --> K
    K --> L[Revision from validation read, then publish]
    K -->|Privacy changed| M[Discard and retry once]
```

### Evidence quality

The prior evaluation had eight temporal refusals, one multi-hop loss,
seven unsupported answers and four missed conflicts. All four conflicts
already had both sources in the first three results. Increasing the
candidate count does not address these decisions.

* **Compare propositions.** In `decision/reports.rs` compare the same
  subject, action or attribute, qualifiers and compatible units. Detect
  opposing states, mutually exclusive outcomes and conflicting counts.
  Preserve independent contexts, duplicate reports, unrelated quantities
  and a specific qualifier that resolves a choice. Use affirmative
  source clauses. Require both competing witnesses in the delivered
  response or withhold the evidence. Keep typed supersession intact.
* **Missing details.** In `decision/attribute` recognize common property
  and event questions across word order and inflections. Bind a
  compatible value to the requested slot in one local assertion.
  Reject references to another owner, an incidental value, a plan or
  a related object alone. Exercise paraphrases against value removal.
  Do not grow a dictionary from fixture vocabulary.
* **Linked evidence.** The lead owns routing and output. A question
  asking for a person and a further fact about that person should not
  fall into single-property selection. Use the existing eligible rows
  and actual shared person or entity identity. A conjunction alone
  does not establish a link. Require both witnesses through final
  token and result limits. Avoid new unbounded graph or text scans.
* **Time.** In `chronology` separate action, shared object, actor,
  calendar restrictions and distinguishing endpoint terms. Allow
  supported paraphrases and ellipsis only with unique evidence.
  Preserve strict windows, explicit dates, direction and semantics.
  An observation pair may carry `event_span_unverified`. Never compute
  a span from uncertain witnesses, plans, instructions, conflicting
  actions or a note that merely mentions an earlier event.

Retain the existing authorization, historical cutoff, caller scope,
privacy checks, citation and exposure rules. No global memory cache,
hidden inference, remote read, model or protocol change.

### Reader isolation

A diagnostic at 25 arrivals/s reported 142 failures matching the
100 ms SQLite reader timeout, including 44 Context calls. It did
not distinguish the per-store and global budgets. The ordinary pool
has four connections per store by default. Recall currently holds
a read snapshot across the embedding wait. Both Recall and Context
recheck privacy, and dispatch can open yet another snapshot to read
the response revision.

* Introduce a defaulted `Store::read_recall` that falls back to
  `read`. SQLite bounds simultaneously held long Recall snapshots to
  one below the per-store limit, with at least one usable even at
  a configured limit of one. Keep ordinary checkout available to
  Context, policy validation and other short reads. No extra reader,
  global reservation or new worker. Release capacity on every error,
  unwind, rollback and drop. Use one 100 ms acquisition deadline
  across all waiting, with no lane or global lock held while sleeping.
  Saturation stays visible as `busy`. Test progress after return.
* The lead routes only the main Recall snapshot through this method.
  Read the reply revision on the fresh privacy validation snapshot
  when possible. Drop it before retry, rendering or side effects.
  Preserve historical request and response revision semantics and
  avoid opening a redundant status snapshot. Review the brief path
  independently. Trace reader wait and hold separately from the
  existing embedding queue, run and wait clocks.
* First keep overlap of vector computation and lexical work. Moving a
  cache lookup ahead of privacy admission risks stale data. If a
  pressure-dependent preparation step is needed, it may use only
  the authorized query, with guarded cache generation and epoch,
  bounded work and no change of the evidence snapshot or deadline.
  Reject any change that skips vector work to improve a latency number.

Reservation can transfer contention from Context to Recall. Count
both separately, plus complete vector service. Never count an error
as an abstention or drop a timed-out attempt from the timing sample.

### Durable writes

The last single-store rate exceeded 2,000 acknowledgments/s. With
100 stores and one outstanding request per writer, aggregate throughput
was 2,168 against 10,000/s. One store's batching cannot combine these
independent WALs. The provisional storage benchmark uses a virtual disk.

* Audit `runtime/lanes.rs`, `commit_pool.rs`, SQLite transaction setup,
  repeated revision queries and the order of receipt publication.
  Target measurable redundant work such as repeated SQL compilation
  and unnecessary cross-thread handoffs. Prefer a small change that
  removes work inside an existing boundary. Retain the configured
  concurrency cap, fair progress and protection against panics.
* Measure both single and 100-store cases with design A, SQLite WAL,
  FULL synchronization and real acknowledgments. Check the effect of
  commit concurrency separately from the default comparison. No
  weakening of fsync, idempotency, history, rollback or erasure.
  Never combine independent transactions across agents or count work
  as durable while a commit is outstanding.
* If an optimization cannot demonstrate a benefit, retain the
  diagnostic evidence and omit the risky change. A production default
  needs evidence beyond a single VM or a single throughput peak.

## Ownership and rollback

| Owner | Scope | Lead review focus |
|---|---|---|
| Independent author, Sol medium | New scene data only | Fixture integrity and separation |
| Temporal, Sol high | `chronology.rs` and subtree | False endpoints and arithmetic |
| Property, Sol high | `decision/attribute.rs` and subtree | Unsupported assertions and linked questions |
| Disagreement, Sol high | `decision/reports.rs` and subtree | Aligned claims and qualifiers |
| Reader isolation, Sol high | Storage port, SQLite pool, store and local tests | Ordering, finite waiting, cleanup and low limits |
| Write efficiency, Sol high | Writer path and component tests | Commit ordering, receipt safety and measured benefit |
| Public controls, Luna medium | A new testkit integration test | Visible evidence and withheld pairs on both stores |
| Lead | Routing, projection, revision, tracing, measurement, review and release | Cross-module invariants and all gates |

Use separable commits for each reviewed component. Revert failing
optimizations independently. No persistent format change is planned.
The [host guide](m10-m11-host.md) remains in force.
