# Do two facts answer the same question?

Trains what a verifier compares two memories with: are they unrelated, the same again, replaced, or in conflict
(`crates/agent-memory-embed/src/relation.rs`)? The verifier's own weights do not change, so Recall is not affected.
For this one task each of its matrices gets the product of two thin ones added (a LoRA of rank 16), and four sums
over its last inner states give the answer. One more vector is added to each word that both texts have, so that the
verifier sees where they differ: it takes one ordinary name for another otherwise. That is 846 KB per verifier, in the binary.

- `slots.txt`: 625 subjects with invented statements in English, Spanish and Portuguese, grouped by the question they
  answer. None comes from an evaluation set of this repository. Its header explains the format. Statements of
  different lines answer different questions, so many subjects are about things that are easily confused: the same on
  another day, place or group, when something opens and when it closes, a price and a fee, or the same number twice.
  The last 12 are rules with a condition inside that a general rule does away with. The 36 before them are rules that
  begin alike and hold beside each other ("Label the jam jars with the date", "Label the
  jam jars on the lid"). The 64 before those are tasks and offices that go to another person, beside what several
  people share (who edits the parish letter, who acts in the parish play), and rules, some of them long. The 18 before
  those are people who speak of themselves, values that stand before a noun ("the Kiel branch"), instructions, and
  servers in small letters. The 104 before those are small sets of notes such as an agent keeps about servers, people
  and tasks, reports of two sources that contradict each other, and the same sentence with another value.
- `conditions.txt`: 72 pairs of rules that hold for one case each, most with the usual rule beside them ("On ferries, keep
  the bikes in the rack", "On buses, fold the bikes", "Lock the bikes at the gate").
- `replaced.txt`: 42 rules, each with the new one, how the new one names what it replaces ("This replaces answering the
  press ourselves"), and a note about the same work that stays.
- [`events.txt`](../train-keeper/events.txt), beside the curator's examples because its training can use them too:
  what happens again and again. "I ran 3 km this morning" looks like a change of the run of the day before, but both
  stay true, so they are unrelated. Only a correction replaces an event. The habits in the file ("My usual run is 5
  km") change as other facts do. With two sources in front (`SOURCES`: "According to the log, …", "Olaf wrote that …")
  two amounts are a conflict, with the same source twice they are two events.
- `fit.py`: makes the pairs and trains. Some statements are put the way people talk, some with another amount in the
  same sentence ("costs 90 euros", "costs 140 euros"), and a change also without its "now", which makes it a conflict:
  nothing says any more which one is newer. Two statements are also unrelated if they say the same about two things
  ("The backup of Marlin runs at 4.", "The backup of Heron runs at 5."), which `fit.py` makes from the thing that a
  subject names in its header, or if they only share many words with a statement of another subject. That holds for
  the same sentence with another value too ("Adaeze sits at desk 27.", "Ines sits at desk 21."). In half of the pairs
  about two things with a name, the names are ordinary ones (`PEOPLE`). What has changed once can change again, so a
  change also comes after a change. Two statements can come from two people ("Marta: I live in Porto."), the way the
  engine puts it: what each says of themselves (`ONESELF`) or wants done (a line with `!`) is unrelated, and what they
  say about anything else is related as without their names. So is what the text itself says that somebody wants
  (`!!`: "The captain wants no cash on board"), since two people can report it. Of what one person wants done the last
  counts: a new rule replaces the old one about the same thing, also without a "now", and however it is told
  (`NEW_RULES`: "Change of plan: …", "… This overrides the old rule."). Told the same way it replaces no other rule. A
  note with two rules of which one changes is a conflict, so it stays (`two_in_one`). Notes can have a label in front
  ("Rule: …", "Marta's wish: …"), the same one, two or one alone, which says nothing. A task of one person (`TASKS`:
  "supervises", "is responsible for") ends with the name of the next one, but another task of the same person or what
  several people do ("helps with") ends nothing. Of some things somebody has one (`ONLY_ONE`: an employer, a
  workplace, a subject of study), so another one with a "now" ends it, and without it the two are a conflict. Of
  others there can be several (`MANY`: languages, collections), and only "no longer" ends one, and two people can have
  the same. What is said twice is the same again, word for word or with another beginning (`repeated`), but the same
  words in another order can say something else (`SWAPPED`: "Ada is taller than Boris"). A rule for one case ends no
  rule for another case, and an exception doesn't end the usual rule (`conditional`, from `conditions.txt`). A new
  rule that names the old one ends that one only (`named`).
  For each kind of pair there are others that look the same and have another answer. Keep it so, or the
  verifier learns the look.
  How to run it is at the top. About 40 minutes for both verifiers at once on 4 cores.

An addition belongs to one weights file. **A verifier without one links and closes nothing by meaning in the
background**, so a new verifier needs its own and a line in `TRAINED`. Put the numbers that `fit.py` prints at the end
into `crates/agent-memory-embed/tests/relation.rs`.

Check the result with `crates/agent-memory-testkit/tests/consolidation_quality.rs` and
`conversation_learning.rs`, and with all persona sets under `docs/plans/persona/m*-independent`: four of them did not
show that facts about different days were called a conflict, fourteen did. Run those without the answer check too
(`AGENT_MEMORY_VERIFY_ON_READ=false`) and count wrong conflicts, which "passed" does not show. Never add their sentences here.
[Results, and what did not help](../../docs/plans/v2.2-wrong-links.md).
