# Which sentences are standing wishes

Fits the read-out with which the curator sees that a user says how the assistant should work or answer from now on
([what it is for, results](../../docs/plans/v2.2-standing-wishes.md)): 1,793 numbers in
`crates/agent-memory-embed/src/wish_curator_0_5b_v3.bin`.

- `wishes.txt`: invented, labelled sentences in English, Spanish, Portuguese, German, French and Italian. Its header explains the marks. None
  comes from an evaluation set. The sentences of [`tools/train-keeper`](../train-keeper/README.md) that are worth keeping are used as examples of
  no. 31 of them do tell a wish, and stand in `wishes.txt` with a `+`.
- `fit.py`: fits it in about a minute and prints how well it does in cross-validation: it finds 88 % of the wishes, and takes 3 % of the
  other sentences for one.
- `pasted.txt` and `pasted-unseen.txt`: messages in which somebody else's text has orders in it, and some with a wish of the user. Nothing is fitted
  on them. The test `what_is_pasted_is_no_wish` counts what becomes a wish. Both are used up: write new ones for the next version.
- `requests.json`: requests for a real agent and what its reply has to meet, for the test with agents. `small` has a store for each bank
  of `standing-wishes-open.json`, and `year` a store with a year of other facts and the wishes of that bank.

The read-out belongs to one model file. **A new curator needs a new one.** Then count again with `standing_wishes_learned`, and also with
`conversation_learning`: a wish is always kept, so a read-out that is too generous fills memory with "yes please".
