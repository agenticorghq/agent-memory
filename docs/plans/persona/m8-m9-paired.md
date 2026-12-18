# Paired checks for property evidence and time

The [public API exercise](../../../crates/agent-memory-testkit/examples/evidence_matrix.rs)
uses [36 scenario families](../../../crates/agent-memory-testkit/examples/evidence_matrix/scenarios.rs),
108 fresh stores, 480 question texts and 1,920 distinct requests per backend.
The two builds are M7 (`34c7772` plus the unchanged example from `6d77b39`)
and M8/M9 (`8620d9e`). For each build, the case outcomes agreed across
the memory store and SQLite. The stores are two implementations of one
experiment. The requests are correlated development controls. They do
not increase the sample size of the independent evaluation.

## What changed

| Requirement | M7 passed | M8/M9 passed | Total per backend |
|---|---:|---:|---:|
| Property with evidence present | 96 | 61 | 96 |
| Property missing, on another subject or split across records | 0 | 288 | 288 |
| Effective state before, during and after a temporary correction | 96 | 480 | 480 |
| Earlier knowledge and later correction at the same effective time | 0 | 192 | 192 |
| Two-event interval and incomplete-pair controls | 0 | 384 | 384 |
| Event order and missing or unrelated endpoint | 0 | 288 | 288 |
| UTC day inside and outside the requested window | 0 | 192 | 192 |
| **All requests** | **192** | **1,885** | **1,920** |

There were 1,728 gains and 35 regressions. M8/M9 passed 960/960 requests
requiring abstention and 925/960 requiring positive evidence. Both
backends returned 192 correct structured event pairs, including the
96 requested intervals. No unexpected spans were emitted.

All 35 losses were positive property requests where the wording changed
the property name. The candidate passed 60/60 positive checks that
retained the property label and **1/36** that used alternate terminology.
These variants also change the sentence structure. The experiment cannot
separate the effects of wording and vocabulary. The conservative guard
can suppress a true answer. A host should preserve the original question,
seek clarification when needed and avoid treating silence as proof of
absence. Adding aliases taken from this exercise would invalidate a
generalization claim.

M7 often returned the entire neighborhood of a relevant fact. A single
correct source accompanied by an unrelated record fails these checks.
In the positive property arm there is only one possible source, so a
broad result can pass there while failing the corresponding negative arm.
The numbers measure precision of the whole evidence pack under these
constraints. They cannot be read as general conversational accuracy.

## Scoring and reproduction

The harness drains work, checks queue health and tests the requested
answer status, exact source membership, values and structured and rendered
order. It checks which citations and values remain visible after budget
cuts, including a one-item limit on comparisons. A correction can retain
a link to its predecessor. The harness allows that specific provenance
field and still rejects the old value or record. At the half-open end of
a correction it obtains the continuation ID through List, verifies the
original triple and text, exact start, open end and unique new ID, then
scores Recall against that ID.

The shared source score permits the older API to omit `event_span`.
The projection tally separately checks both references and the UTC day
count against returned effective timestamps. Setup and transport errors
remain in the denominator. Both measured builds exited 1 on each backend
because at least one request failed. The JSON report preserves the
diagnostics and the actual response for each miss.

Run from the repository root with the release toolchain. For the M7
comparison, copy only the example files into a clean checkout of the
baseline first. Use a separate target directory for each build.

```sh
cargo build --release --locked -p agent-memory-testkit --example evidence_matrix
target/release/examples/evidence_matrix memory > paired-memory.json
target/release/examples/evidence_matrix sqlite > paired-sqlite.json
```

The [host guide](m8-m9-host.md) describes the two clocks, status values
and citation contract. The [evaluation gates](m8-m9-verification.md)
cover privacy, performance, long histories and restart testing separately.
