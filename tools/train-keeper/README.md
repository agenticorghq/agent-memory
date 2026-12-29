# Read-outs and an adapter for the curator

Fits the linear read-outs with which `curator-0.5b-v3-q8` picks the sentences of a conversation that are worth
remembering (`crates/agent-memory-embed/src/readout.rs`). The model itself does not change. It reads with its first
12 of 24 layers.

- `sentences.txt`: invented, labelled sentences in English, Spanish and Portuguese. None comes from an
  evaluation set of this repository. Its header explains the marks.
- `turns.txt`: the same for stretches of speech, some of which quote, forward or paste somebody else's text.
- `work.txt`: the same for the work of an agent: reports, reviews, tickets and logs.
- `own.txt`: parts of this repository's documentation without a quote. Only "may be quoted" is trained on it, as examples of no.
- `fit.py`: fits the read-outs and prints how well they do in cross-validation. How to run it is at the top.

Each read-out belongs to one model file: for other weights, write the states again and fit again.
Cross-validated: "keep" finds 96% with 3% false, "leans" finds 64% with 3% false, "quoted" finds 93% with 5% false. "May be
quoted" lets 97% of the quotes through to it, and 27% of the rest.
Read with all 24 layers "keep" was 92% with 9% and "leans" 44% with 3%.

## Does an older memory still hold?

"She has quit coffee" ends "she drinks two coffees every morning". A read-out of the unchanged model finds few of
these, so eight of its layers get a small adapter (`crates/agent-memory-embed/src/outdated.rs`), used for this question
alone.

- `around.txt`: 841 invented facts in English, Spanish and Portuguese, each with news that ends it, one of them in plain
  words, talk that touches it and leaves it true (plans, one-time exceptions, changes that are only imagined or
  denied, news about somebody else), and other facts that stay true after that news.
- `pairs.py`: makes the pairs from it and from `../train-slots/slots.txt`. The same news about somebody else is an
  example that ends nothing.
- `outdated.py`: trains the adapter. How to run it is at the top.
- `unseen.txt`: 43 more facts that are never trained on. `outdated.py` reports how it does on them.

It does not depend on the verifier: a new verifier needs nothing from here, a new curator needs all of it.

Check the results with `crates/agent-memory-testkit/tests/conversation_learning.rs`, never by adding its sentences here.
