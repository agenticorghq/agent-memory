# Read-outs and an adapter for the curator

Fits the linear read-outs with which `curator-0.5b-v3-q8` picks the sentences of a conversation that are worth
remembering (`crates/agent-memory-embed/src/readout.rs`). The model itself does not change. It reads with its first
12 of 24 layers.

- `sentences.txt`: invented, labelled sentences in English, Spanish and Portuguese, a few in German and French. None comes from
  an evaluation set of this repository. Its header explains the marks. The second half has to-dos and likes, what
  looks like them, general knowledge, findings of agents, news, quotes and orders to agents ([why](../../docs/plans/v2.2-to-dos-and-likes.md)), and only "keep" was fitted with it: run `fit.py` with `keep` behind the file name, or
  check the `<` and `.` marks of that half first. The last 155 lines are what an agent found out and did, and small talk that looks like it.
- `sentences-unseen.txt` and `sentences-after.txt`: more of them that are never fitted on, for the test `sentences_it_was_not_fitted_on`. We looked at the
  first one while the last fit was chosen, and wrote the second one afterwards. Write new ones for the next fit.
- `turns.txt`: the same for stretches of speech, some of which quote, forward or paste somebody else's text.
- `work.txt`: the same for the work of an agent: reports, reviews, tickets and logs.
- `repairs.txt`: the same for an agent that reports what was wrong and what helped ([why](../../docs/plans/v2.2-questions-about-the-past.md)). Fitted as said by an agent only: as said by a user, too, it made the read-out miss users' quotes.
- `own.txt`: parts of this repository's documentation, as examples of no quote.
- `quotes-unseen.txt`: more stretches that are never fitted on. The test `quotes_it_was_not_fitted_on` counts how the read-outs do on them. The first two parts were looked at while
  the last fit was chosen, the notices were not. The repairs at the end were looked at, too, before `repairs.txt` was written: write new ones for the next fit.
- `fit.py`: fits the read-outs and prints how well they do in cross-validation. How to run it is at the top.

Each read-out belongs to one model file: for other weights, write the states again and fit again.
Cross-validated: "keep" finds 96% with 8% false (96% with 3% on the first 584 sentences alone, which were easier), "leans" finds 64% with 3% false, "quoted" finds 89% with 11% false. "May be
quoted" lets 99% of the quotes through to it, and 42% of the rest. "Quoted" is lower than it was with `turns.txt` alone (92% with 3%),
because long quotes are harder. `fit.py` can fit some read-outs and leave the others alone, as was done for these two.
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
