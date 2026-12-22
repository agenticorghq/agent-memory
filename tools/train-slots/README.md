# Do two facts answer the same question?

Fits the linear read-out with which a verifier tells how two memories are related: unrelated, the same again,
replaced, or in conflict (`crates/agent-memory-embed/src/relation.rs`). The verifier itself does not change.

- `slots.txt`: 283 subjects with invented statements in English, Spanish and Portuguese, grouped by the question they
  answer. None comes from an evaluation set of this repository. Its header explains the format. Statements that differ
  only in the day, place or group answer different questions, so the later subjects have many of those.
- `fit.py`: makes the pairs, some of them the way people talk, fits the read-out and prints how well it does on
  subjects it has not seen. How to run it is at the top. About ten minutes on 4 cores.

Each read-out belongs to one weights file. **A verifier without one links and closes nothing by meaning in the
background**, so a new verifier needs a new fit and a line in `FITTED`.

Check the result with `crates/agent-memory-testkit/tests/consolidation_quality.rs` and
`conversation_learning.rs`, and with all persona sets under `docs/plans/persona/m*-independent`: four of them did not
show that facts about different days were called a conflict, fourteen did. Never add their sentences here.
