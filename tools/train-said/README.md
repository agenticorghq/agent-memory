# When does a sentence say the same as a deleted memory?

`forget --purge` takes what a deleted memory says out of the stored conversations. The same words are found without a
model. For other words, the embedder says how alike two sentences are and the verifier compares them in both orders,
and a small logistic formula turns that into yes or no (`same_odds` in `crates/agent-memory-core/src/write/said.rs`).

- `sentences.txt`: invented conversations around one memory each, with every sentence marked: it says the same, or stays.
- `unseen.txt`: more of them, never used for fitting. Don't add their sentences to the first file.
- `changes.txt`: the same value told as a change ("… is 5512 now"), next to what only sounds like it. Not used for fitting.
- `fit.py`: fits the formula. How to run it is at the top.
- `crates/agent-memory-testkit/tests/forget_quality.rs`: deletes each memory from a bank that holds all the conversations,
  and counts what goes with it. Run it after every change here, with `SET=sentences`, `unseen`, `changes` and `values` (the
  same sentence with another value). It also counts what stays and is shown, what the stored
  answer of a dry run brings back, and whether a second look finds something new.

**A new embedder, verifier or comparison of memories (`crates/agent-memory-embed/src/relation_*.bin`) needs this measured
again**, and the formula fitted if it is worse: copy the printed weights into `same_odds`. If the lowest
likeness is below `ALIKE`, lower that too. Two sentences that the verifier takes for two values
of one thing are left out by a rule of its own in `same_odds`, not by the weights.

Results: [docs/plans/v2.2-really-forget.md](../../docs/plans/v2.2-really-forget.md).
