# Read-outs for the curator

Fits the linear read-outs with which `curator-0.5b-v3-q8` picks the sentences of a conversation that are worth
remembering (`crates/agent-memory-embed/src/readout.rs`). The model itself does not change.

- `sentences.txt`: invented, labelled sentences in English, Spanish and Portuguese. None comes from an
  evaluation set of this repository. Its header explains the marks.
- `turns.txt`: the same for stretches of speech, some of which quote, forward or paste somebody else's text.
- `fit.py`: fits the read-outs and prints how well they do in cross-validation. How to run it is at the top.

Each read-out belongs to one model file: for other weights, write the states again and fit again.
Cross-validated: "keep" finds 92% with 9% false, "leans" finds 41% with 3% false,
"quoted" finds 86% with 3% false.

Check the result with `crates/agent-memory-testkit/tests/conversation_learning.rs`, never by adding its sentences here.
