# M7 · Release hardening

Baseline `9dfa012` contains the [M6 report](final-report.md). The original
reserved score remains 168/176. Treat that split as a regression set for
subsequent work. Never relabel a repeat as a new independent measurement.

## Evaluation contract

- Freeze a new `audit` split independently of the runtime changes. Its author
  receives the benchmark interface and existing fixtures, without the new
  retrieval code. Keep all existing scoring and safety checks. Use SQLite,
  the server adapter, real Granite 384 embeddings, four profiles, seed 42,
  settled mode, one iteration and strict exit status. Run it on the original
  and candidate runtimes only after candidate selection. Publish both results
  and the first failures, including any unsupported or unexecuted cases.
- Target at least 98% of executed checks, with zero missing mandatory rules,
  private evidence leaks or unsupported operations. Report coverage,
  abstention precision and false injections separately. Four authored
  histories cannot establish performance in an arbitrary population.
- Exercise changes on fit, confirmation, the previous release cases, legacy
  suites and external questions. Include positive controls for paraphrases,
  qualified choices and multi-hop evidence. A smaller pack caused by missing
  answers is a regression.
- Compare historical reads with the unbounded SQL predicate as an oracle.
  Include deletion gaps, exact page limits, older revisions, visibility and
  eligibility. Keep the 4,096-record limit and incomplete-window warning.
- Repeat real CLI requests over pinned loopback TLS on equivalent store
  copies. Keep 1,000-token Recall, k = 20, real query embeddings, no reranker
  and FULL foreground durability. Record slow Captures, missing and late
  vectors, memory and the actual sample sizes. Separate these synthetic
  stored-vector timings from the real-vector archive.
- Run the [verification matrix](verification.md) and check what the runner
  actually supports. Report process recovery separately from power loss.
  For live extraction, use local inference and public conversation data.
  Score grounded outputs and omissions, not just provider exit status.

The test sequence is a development check, a code freeze, then the independent
comparison. Changes after unblinding require a new independent assessment.
