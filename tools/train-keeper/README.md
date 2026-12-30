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
- `again.txt`: questions about 58 invented subjects whose answer changes more than once, each with several values and several
  ways to tell a change. So the older memory is itself worded as a change ("Benno's flat is in Leeds now"), which the
  facts above never are. Next to them things of which there can be several, one-time exceptions, what holds only for a while, and the same said again.
- `events.txt`: 54 lines about what happens again and again, each time for itself: meals, purchases, runs, visits, outages, deploys. Today's
  lunch does not undo yesterday's. Only a correction ends an event ("no, lunch was $8, not $7"), and only the one it is about. Next to them 12 lines about habits, prices and states, which hold
  until they change ("my usual run is 5 km"), so that the two are told apart.
- `todos.txt`: 66 tasks ("I need to have the chimney swept"), each with what ends it (done, or not wanted any more) and what is near it and leaves it open. The same for 26 tastes ("I love rowing before breakfast"),
  which remarks alone taught the curator to keep too long. Then 56 short remarks from small talk and 72 long
  ones, which end nothing. The long ones matter: "I just love ... being surrounded by all that nature" shares a mood with "I need some quiet time", and the curator took that for news. Short remarks without anything in common
  taught it nothing about this. To find more of the kind, write remarks, put each next to all older statements and read the pairs that the shipped adapter ends.
  At the end stand 92 memories with what somebody else gave up, bought or likes now, which leaves the user's own as it is, and the other way round ("He gave up the accordion", "I play the accordion"). 62 of them are in Spanish and Portuguese, where
  often only the ending of the verb says who it is about ("Ya no vivo", "Ya no vive"). Unlike the rest, nothing in this file is also trained with speakers in front.
- `pairs.py`: makes the pairs from these four and from `../train-slots/slots.txt`. The same news about somebody else is an
  example that ends nothing. One pair in ten also comes with two speakers in front ("Marta: ...", "Henrik: ..."), as the
  engine gives what two people said: what they say about themselves ends nothing.
  Two plain statements with different values ("The fee is 10 euros", "The fee is 15 euros") are trained as probably over (`MAYBE`), not as surely over: nobody said that something changed. The engine
  closes the older one if the verifier is sure as well that they disagree. Without these pairs the adapter took them for two events.
- `outdated.py`: trains the adapter, from nothing for a new curator or going on from the one there is for new examples.
  The one in the binary was trained from nothing on `around.txt` and `slots.txt`, then went on with `again.txt` and `events.txt` added (4 rounds), and once more with the
  plain pairs described above (2 rounds, with `MORE_EPOCHS = 2`).
  `todos.txt` came last, in 2 more rounds from the file before, with all the others.
  Then 50 memories in Spanish and Portuguese were added to its end and six lines replaced, and the adapter went on for 2 more rounds ([why](../../docs/plans/v2.2-end-what-the-news-is-about.md#the-users-relatives-in-spanish-and-portuguese)). A version with 116 sentences about the same person that leave a fact true ("Joachim got a new frame") was tried and not taken: on our lists it was a little more careful, but on Memora it ended whole lists twice as often.
  From nothing it was only tried for one round, with an earlier draft, and knew little by then: expect to need two steps for a new curator too.
  How to run it is at the top. Leave the machine alone meanwhile: next to other work it takes many times as long.
- `unseen.txt`, `again-unseen.txt`, `events-unseen.txt`, `todos-unseen.txt`: 43 more facts, 9 more subjects, 16 more kinds of events, and 29 more tasks, 40 tastes, 92 remarks, 42 memories next to somebody else's news and 32 next to news that only sounds like their end that are never trained on.
  `outdated.py` reports how it does on them, and on plain pairs made from the second.

It does not depend on the verifier: a new verifier needs nothing from here, a new curator needs all of it.

Check the results with `crates/agent-memory-testkit/tests/conversation_learning.rs`, never by adding its sentences here. The first drafts of `again.txt` and `events.txt` had
subjects of our tests in them, and sentences that also stand in the [test over years](../../docs/plans/years-of-use.md) or in Memora ("I walked 4,200 steps today"). Plain sentences are
alike, so compare every statement that `pairs.py` makes, with numbers counted as equal, with the tests before training. For `todos.txt` that wasn't enough: remarks had been reworded without noticing. Compare runs of five words and rare words too, in all languages, and short sentences without their subject ("I drive an old Saab", "Stellan drives an old Saab"). No comparison of words sees a translation: read the subjects of the tests in the other languages too (knitting, a stolen scooter and at least nine more came in that way, [which](../../docs/plans/v2.2-end-what-the-news-is-about.md#the-users-relatives-in-spanish-and-portuguese)).
