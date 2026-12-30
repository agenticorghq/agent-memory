# Start here · [agenticorghq/agent-memory](https://github.com/agenticorghq/agent-memory)

## Current state · `main` (`v2.2`)

`v2.2` adds WP-1 to WP-7 of the [sprint plan](docs/plans/v2.2-two-day-sprint-handover.md) to `v2.1`. Read
[the results](docs/plans/v2.2-results.md) first: they include the goals that were **missed**.

- **New:** INT8 embedder weights and SIMD attention, models that unload when idle (113 MiB idle, from 458),
  reasons for each abstained Recall and `dogfood report --check-slo`, consolidation across the whole
  bank with an opt-in background review (`[curator] rem_interval_minutes`), and the opt-in
  [Memory Explorer](apps/memory-ui/README.md) (`[inspect_http]`).
- **Accuracy on new text is about 88%, not 98%.** The [v2.2 blind set](docs/plans/persona/v22-blind/README.md) gives
  308/352 for sync `verifier-v4`. The higher numbers below come from sets that were used to choose between versions.
- **"0 unsupported" in the text below does not mean "no wrong answers".** Questions answered although memory
  had no answer are counted as `injected`: 12 to 26 of 96 on the blind set.
- **Background learning quotes what was said** instead of letting the small curator write, and review rounds keep to
  2 s: [results](docs/plans/v2.2-background-learning.md).
- **Outdated facts and conflicts:** the verifier, with a small addition to its weights for this task alone, says whether two memories are unrelated, the same again,
  replaced or in conflict ([results](docs/plans/v2.2-wrong-links.md); before, a [linear read-out](docs/plans/v2.2-outdated-facts.md)). It is told which words
  both have, and so keeps the same fact about two people apart ("Adaeze sits at desk 27", "Ines sits at desk 21"; on `main`, not in `v2.2.0-alpha.5`). On all our labelled memories and
  small sets of notes the multilingual one makes 26 wrong links (37 before) and closes 88 of 102 outdated facts (87), and in new banks of several people it makes 3 (11). What changes a second time is closed too. After one
  [year of use](docs/plans/years-of-use.md) 75 % of the answers are right (67 %), and 49 of 114 changed facts keep an old value (73; not a blind test, it helped to choose the version). What happens again and again ("I spent 8 euros on lunch today") is called a conflict less often; on Memora one of 52 such events was still ended by it, with the curator trained as below. What one person wants done less often ends what another one wants. A task that goes from one person to another is seen as a change less often than before.
  Text that a user quotes or forwards makes no memory. Three versions before this one went wrong in ways that the older tests did not show: #56 took close notes about two servers or tasks
  of one project for conflicts, #65 missed the same sentence with another value, and #66 took two people for one. **A new verifier needs its own addition** ([how](tools/train-slots/README.md)), or nothing is compared by meaning in the background.
- **Tried and not taken: a comparison trained further so that a new rule ends the old one** ([results, lessons, four new test banks](docs/plans/v2.2-new-rules.md)). It ended 19 of 20 fresh rules (10 on `main`), but gave fewer right answers after a simulated year (203 of 279, from 214 on the `main` of that day).
  So an agent should name the rule that it replaces (`replaces`), which needs no model, and [the answer to a save now names what it may be](docs/plans/v2.2-ask-when-saving.md) (AM-ADR-172, not released): with 50 messages a small model ended 19 of 20 outdated memories (10 before) and a larger one 20 (19, no clear difference), for 11 ms more for each save (one agent at a time; 28 ms if 8 save at once). Where conversations are learned too, the background ends more of them itself, and asking gains less: with the small model's saves, replayed over two rounds, 34 instead of 26 of 40 end (34 instead of 17 without conversations). Nothing ends without a second call of the agent. **Since then the closest memory is always named** (AM-ADR-176), since small models end what they see but seldom look: on 100 sealed messages Haiku ends 71 instead of 59 of 80 outdated memories (65 before the messages of one agent that had stopped early were run again) and Sonnet 40 instead of 37 of 40, for about 90 to 130 tokens more for an ordinary save. After a change of these words run `tools/ask-when-saving`. On `main` since then: "Ada owes Ivar 40 euros" is no longer taken for the same as "Ivar owes Ada 40 euros" (AM-ADR-171).
- **Changes told around the fact** ("he left the bakery" ends "he works at the bakery"): the curator is asked whether an older memory still holds, with a small adapter
  on its middle layers ([results](docs/plans/v2.2-indirect-changes.md)). On 30 sealed conversations 11 of 16 outdated facts are closed (2 before), as many
  true ones are kept, no quoted text becomes a fact (4 of 12 before), and a conversation takes 0.8 s (2.4). Facts that an agent stores itself
  with `Remember` are put to the curator only with `[curator] check_saved_facts = true`, or if they surely disagree with another one (`T-A796`; `v2.2.0-alpha.3` always does it): that takes 1 to 3 s of processor time for each and closes 46 instead of 39 of 70 outdated facts
  ([numbers](docs/plans/v2.2-indirect-changes.md#facts-that-an-agent-stores-itself)). **A new curator needs new read-outs and a new adapter** ([how](tools/train-keeper/README.md)).
- **Facts that change again** ([cause, rule, numbers](docs/plans/v2.2-facts-that-change-again.md)): "The server is in Oslo", later "The server is in Turin" was a conflict, and both stayed current. Now the later one wins
  if the verifier is sure that they disagree and the curator finds it likelier than not that the older one is over: 44 of 64 such pairs close (0 before), and no more true facts on the labelled sets, but 3 more of 80 disputes
  between two named sources lose a side. What another person said is not closed by this rule. The rule also closed things that happen again ("I spent $5 on coffee this morning"), so the curator's adapter was trained further, on such events and
  on facts that change a second time: in the public test Memora the next purchase or walk ends 1 of 52 (12 before). Plain changes close in 57 of 64 pairs (46 with the old adapter), and after a simulated year 211 of 279 answers are right (207) and 47 of 114 changed facts keep an old value (51).
  In return a list that changes in part ("send it to A and B", then without A) ends as a whole more often, and with it what is still true, and in the older conversations 3 more of 174 true facts close. Not yet in a release.
- **News seldom ends what it is not about, and most finished to-dos close** (in `v2.2.0-alpha.6`; [causes, numbers, limits](docs/plans/v2.2-end-what-the-news-is-about.md)): "I just love the feeling of the warm sun ..." ended "I need to plan some quiet research time", about half of the to-dos that were done
  stayed open, and "He has breakfast every day now" ended the user's own "I never eat breakfast". The curator had next to no to-dos in its training, and took long remarks in the same mood for news. Only its adapter was trained further. On our own unseen lists 46 of 58 ways to finish a to-do end it (28 before), a long remark ends another memory in 2 of 2,544 pairs (11),
  and somebody else's news in 5 of 72 (9), all in Spanish and Portuguese. On four people of Memora, together with the partial updates of `T-A1459`, 43 of 97 outdated facts close (35) and 31 of 46 finished to-dos (23), and documents are found as well in a large recall (94 and 79 %). In return a default recall has 58 instead of 64 % of what questions about documents need for two of the four people, and 69 instead of 70 of 80 disputes in notes are shown. A further training on relatives in Spanish and Portuguese (on `main`, after `v2.2.0-alpha.6`) closes 51 of the 97, and on another list of 96 pairs somebody else's news ends a relative's fact 6 times, from 23 ("Ya no vivo en la isla" ended "Mi tía vive en una isla"). It ends 6 instead of 2 of 258 other true facts. None of these tests is blind. **When you write examples, compare them with all tests** ([how](tools/train-keeper/README.md)): two reviewers found some that reworded Memora.
- **A list that loses one item keeps the rest, and what is told again holds again** (on `main`, not released; [rules, what is left alone, numbers](docs/plans/v2.2-lists-that-change.md), AM-ADR-179 and 180): "The choir tour goes through Ghent, Bruges, and Antwerp", then "We had to take Bruges out": the whole list ended, or stayed with Bruges in it. Now "The choir tour goes through Ghent and Antwerp" goes on, and the list as it was told is history.
  On 86 own examples in five languages, each told and saved, 44 instead of 2 of 80 such lists are right and none got worse, and 7 instead of 0 of 13 on seven people of Memora. There a default recall had 73 instead of 77 % of the likes, measured before the last two changes to the rule. Where the words don't show for sure that it is a list, nothing changes. A fact told again after a change holds from that day on, and a plain repeat says `(again Nov 18)`. **Not run yet: the test over a year, the older conversation tests and the time of learning. Run them before a release.**
- **A fact ends only if both models can believe it** (on `main`, not released; [cause, all numbers, limits](docs/plans/v2.2-both-models-agree.md), AM-ADR-175): "He gave up golf as well", said of the user's father, ended "I play golf at the weekend", since the verifier decided alone. Now the curator is asked too, and the older memory stays if it gives the end less than 10 %.
  In talks about likes 252 instead of 212 of 294 true facts stay, for 1 of 111 outdated ones. On Memora 47 instead of 51 of 97 outdated facts close: more than our first rule allowed, but 12 of the 16 endings that are gone were wrong. Where there is no curator, nothing changes. **The bigger finding: in 60 new talks that tell the news as people do, memory ends only 10 of 65 outdated facts, with and without this** (about 3 in 4 in the older sets). The sentence with the news is often not kept, or kept alone and says too little. In a memory of three years Claude Haiku then gives the old value for 22 of 55 such facts, and Sonnet for 4. In a small memory neither does. Reading the sentence before the news as well was tried and not taken: it adds about as many wrong endings as right ones in the 60 new talks, and three times as many in the older ones ([numbers](docs/plans/v2.2-both-models-agree.md#tried-and-not-taken-reading-the-previous-sentence-too)).
- **Since v2.2:** Recall with `verify_on_read = true` takes half the time (p50 78 to 38 ms on AVX2), with the same accuracy
  ([numbers](docs/plans/v2.2-results.md#after-v22-faster-recall)). The goal of 50 ms p95 on a busy CPU was missed then.
- **Fast on a busy CPU too:** with every core taken by other programs, Recall takes 23 to 27 ms p95 without the answer check (40 to 56
  before, goal 50) and 49 to 55 with it (64 to 80), with identical answers ([numbers](docs/plans/v2.2-results.md#after-v22-recall-on-a-busy-cpu)).
  Threads that share a model pass no longer wait long for one that Linux has paused (`agent-memory-embed/src/crew.rs`). At 1M memories 8 clients at
  once are no longer refused ([numbers](crates/agent-memory-testkit/external-results/v22-1m-clients/README.md)).
- **What a server costs while it runs (on `main`, not released; [numbers](docs/plans/v2.2-running-cost.md)):** 300 agents that wait for work take about 0.01 of a core, from 1.5. At 1M memories with 4 clients at once next to no answer goes
  out unchecked, from 89 of 95: `recall.deadline_ms` is 250 by default (80), a call waits longer for a busy verifier, and a checked recall takes a tenth less processor time. The answers are the same.
  A day of an agent with two conversations takes 5.3 s of processor time, from 9.4, and the server peaks at 709 MiB while it learns, from 1,048: [loading the curator](docs/plans/v2.2-running-cost.md#the-model-that-learns-loads-for-a-third-of-the-price) takes 0.9 s instead of 3.1. Since then most sentences
  are [read once instead of twice](docs/plans/v2.2-capture-cost.md#read-once-unless-something-may-be-a-quote), tool calls are not read at all, and fewer facts of technical texts are lost as quotes: 4.4 s for that day (4.9 to 5.6 since to-dos and likes are learned), two thirds of the time for a short talk, and 18 instead of 13 memories
  from a long agent turn. In a test of 5 long pasted texts, each read four ways, 104 of 172 sentences are recognized as somebody else's (48 before).
  A server with both answer checks takes 144 MiB after the start instead of 372, and 466 instead of 719 at its peak while it learns: [the verifier's word list](docs/plans/v2.2-running-cost.md#a-server-with-the-answer-check-takes-less-memory) is stored compactly, with the same tokens. **Still open:** long reports, and 8 clients at once on 1M memories: 24 of 95 answers go out unchecked (40 before calls waited in line and a memory got six connections). They probably need about one core each. [Goals for time, processor and memory](docs/plans/v2.2-running-cost.md#goals): measure against them before a change to recall or learning is merged.
- **What the user wants in every conversation stands at its start** (on `main`, not released; [rule, numbers, limits](docs/plans/v2.2-standing-wishes.md), AM-ADR-177): "Always answer in Spanish" is told once, and `context` lists it from then on, the newest first, within 300 tokens. Learning marks such memories
  with the tag `standing-wish`, and agents can do it with `tags`. After a year of other facts real agents follow 90 of 92 wishes, from 67, and read a third fewer tokens. On sealed conversations in six languages 57 of 60 wishes are listed, none that was taken back stands without the news, and 8 of 90 other sentences are listed by mistake, mostly requests for once.
  Of 63 sentences in pasted texts that nothing marks as somebody else's 9 become wishes, and agents follow wishes. Wishes that were learned before have no mark. **A new curator needs a new read-out for it** ([how](tools/train-wishes/README.md)).
- **To-dos and likes that people mention in passing are learned** (on `main`, not released; [cause, results, limits](docs/plans/v2.2-to-dos-and-likes.md)): "that reminds me, I need to renew my passport" was lost, since the
  labelled sentences had next to no to-dos and likes. On a list written after the change all 12 to-dos (3 before) and 12 likes (9) are kept, and 1 of 17 sentences of general knowledge (8). On two people of the public test
  Memora memory holds 85 % of what it should (47 %), and a default recall returns 70 % (41 %). It also returns more outdated facts without the news that ended them: 24 % (10 %).
- **Tried and not taken: ending old likes by the words of the news** ([results, reasons, what to try next](docs/plans/v2.2-likes-that-change.md)). "I used to love opera, but now I prefer jazz" can be kept beside "I love opera". A rule that looks up what the news
  names gains 3 of 111 outdated memories in our own talks and 1 of 23 unmarked outdated facts on Memora, since the curator's newest adapter already ends most of them. The talks are on `main` as `SPLIT=dev7` and `held7` of `conversation_learning`.
  Naming the newer of two memories in the text of a Recall was tried by hand, too, and [gave no more right answers](docs/plans/v2.2-likes-that-change.md#tried-next-naming-the-newer-memory-in-recall): about 4 in 10 pairs are wrong in a default recall and more in a large one, and a wrong one does harm.
- **Tried and not taken: bringing back what was told together with the subject of a question, and writing the subject into each memory** ([numbers, reasons, lessons](docs/plans/v2.2-what-was-told-together.md)). 745 of 937 memories about documents don't say which one ("The budget is 40,000 euros"). That is the largest gap after one recall, but a small one after a second, so right answers
  on Memora rise by only 0.4 to 0.8 points then, which may be chance (2.5 after one recall; our limit was 3). News about one item often closes a whole list, and that is behind 13 of the 31 facts about documents that are still missing. These people were learned before partial updates. With them, 3 of 5 such lists still closed.
- **Verifiers that anyone may use, also commercially:** `verifier-v5-multilingual` and `verifier-v5` (English) replace all older
  ones, which came from data for non-commercial use only ([results, sources and open legal
  points](docs/plans/v2.2-open-checkers.md), [training](tools/train-verifier/README.md)). They were trained from the bare language
  models with data that allow commercial use and ask for credit only, and from our own examples. On the [third blind
  set](docs/plans/persona/v22-blind-3-results.md#verifiers-from-data-that-anyone-may-use) the multilingual one passes 263 of 352
  (v4.5: 235), answers 50 of 128 questions without knowing (75) and declines 15 of 208 known ones (16). The English one is level
  with v4.3: 212 (213), 65 (69), 25 (18). So take the multilingual one, also for English. **These numbers are for the files of 23 December. The published ones were trained once more** and need `v2.2.0-alpha.3` or newer: the
  multilingual one is stricter and about as good, the English one weaker ([both compared](docs/plans/v2.2-open-checkers.md#the-published-files)). The older ones are gone from the code: a server that has one installed runs without a verifier until the new
  one is installed, and says so when it starts.
- **Recall has no cross-encoder any more.** Two of them, also from data for non-commercial use, were downloaded and used by every server with default
  settings. On today's recall they add nothing on short memories and 10 of 419 questions on whole chat messages, for 10 ms per recall and 135 MB
  ([numbers](crates/agent-memory-testkit/external-results/longmemeval/round54/README.md)). With that, no model known to have such an origin is left in the code.
- **Who said it** ([results](docs/plans/v2.2-who-said-it.md)): "I prefer tea" was kept without its speaker. Now a quoted memory has who said it as its `author`, if the host sends a name with the message, and
  Recall shows `(said by Marta)`. In conversations of several people the right memory comes first for 39 of 42 held-out questions by name (11 before), and what one person says about themselves no longer
  closes what another said. In return 5 of 13 questions about something nobody told get an answer (3 before), which is few and may be chance. Not yet in a release. Memories that were learned before get no speaker.
- **Small memories** ([results](docs/plans/v2.2-small-banks.md)): with 5 to 30 memories, tags and age decided what came first. On held-out questions the right
  memory now comes first for 31 of 33, from 17, without the answer check. **`answerable` is only said when the verifier checked**. Otherwise there is no `answer_status`, and `meta.warnings` has `answer_unchecked`.
  `about` also finds memories that name the subject in their text. Servers should run with the check on: it costs 13 ms per recall idle and 27 ms busy (p50).
- **At 1M memories with 1M captured messages** Recall with the answer check takes 62 to 65 ms p50 and 81 to 85 ms p95, from about
  860 and 1,090 ([numbers](crates/agent-memory-testkit/external-results/v22-1m-messages/README.md)). The store ranks words itself
  (`store-sqlite/src/ranked.rs`, FTS5's scores to the last bit), and message search has its own rule for common words.
- **History of the verifiers** (none of these can be installed any more): [v4.2, which learned that a memory about the right thing
  can lack the answer](docs/plans/v2.2-answerability-results.md), [v4.3, a third of the inner units with the same accuracy: Recall
  in 23 ms](docs/plans/v2.2-thinner-verifier.md), [v4.4 and v4.5, questions in another language than the
  memory](docs/plans/v2.2-across-languages.md), [training with nearly the same memory with and without the
  answer](docs/plans/v2.2-contrast.md).
- **A large recall is for reading:** with the verifier on, Recall returned at most 3 memories even when 200 were asked for,
  and LongMemEval evidence in context fell from 99.5 % to 33.9 %. A call with `k` above 50 now returns every candidate in rank
  order, unverified, and is back at 99.5 % ([round 51](crates/agent-memory-testkit/external-results/longmemeval/round51/README.md)).
- **A default recall returns what is related too:** it returned at most 3 memories, which gave 69 right answers on 118 LongMemEval
  questions. The memories that answer now come first and related ones follow, up to `k` and `max_tokens`: 111 of 118 with 32,000 tokens
  (with the default of 1,000 it is 82 % of 150 other questions, arranged with dates by the test program, see the next point). A recall with `k` = 200 gives 113 to 115. Nothing comes back when no memory answers, as before
  ([round 52](crates/agent-memory-testkit/external-results/longmemeval/round52/README.md)).
- **Right answers, next to what others publish** ([numbers, differences in the setups, ranked gaps](crates/agent-memory-testkit/external-results/right-answers/README.md), measured at `3342611` with Claude Sonnet as the reader, no paid runs): with a large recall
  (`k` = 200) 97 % on LongMemEval if a program arranges it with dates and replies (best published: 90 to 97), 70 to 72 on BEAM (four makers publish 73 to 92 with other readers and graders. On ten of the chats, nearly the shortest, 69 to 71, and the whole chat gives 72 to 73) and 57 to 59 on Memora (best published: 50, and we get 55 to 56 with as many memories).
  **What an agent gets from one default recall is less: 77, 57 and 46, 11 to 14 points below a large one (91 on LongMemEval, with the day in front of each whole message).** Then come finished tasks and replaced values that are still told as if they held, and known things for which the answer check returns nothing. The first are rarer than Memora's count says, which also has "I left out X, as you asked": after a second recall [about 1 in 10, and 1 in 6 for likes](crates/agent-memory-testkit/external-results/right-answers/README.md#what-the-answers-say-about-outdated-facts). `tools/public-tests/answers` repeats it after a change.
- **The text of a recall says when each memory was told, and agents are told when to ask once more** (on `main`, not released; [numbers, limits](crates/agent-memory-testkit/external-results/right-answers/README.md#since-then-the-day-in-the-text-and-a-second-recall), AM-ADR-166): `- m-… Mar 11: Walked 6,200 steps today.` for all kinds of memories, for about the tokens that the
  longer dates of some took before. All days of a reply have their year, `Mar 11, 2026:`, as soon as something that was found is not of this year (AM-ADR-169). The right answers did not change by that. But the tool descriptions, the primer and the skill now say: start small, and when that is not enough ask with `k` 60 and 3,000 tokens, or 100 and 6,000 to count or add up (it was 200 and 12,000, for lists and sums). With 100 and 6,000 readers go from 76 to 88 % on LongMemEval, from 59 to 74 on BEAM (chats 1 to 10) and from 45 to 59 on Memora. The second recall isn't checked, and on 20 BEAM questions that memory can't answer it scored 76 instead of 82, which may be chance: real agents score 75 and 83 on all 40, readers of the small recall 84 and 81, which is no clear difference. The default is as long and as fast as before. **Agents that only had the real MCP tools
  asked for more on their own in 173 of 175 questions. With the new words they pay 30 to 40 % less for as many right answers: 4,500 instead of 6,300 tokens for each on BEAM and 13,100 instead of 21,400 on Memora, on questions that weren't used to choose them ("half", as this page said before, was measured on those that were).** So test a change of these texts with `live.py`, not only with readers, **give no agent two questions of the same store** (they reuse what they read, which can make a change look better than it is), and run the unchanged version twice. **An excerpt's line has a new form** (`- e-… #2 Nov 24 Ana: "…"`), so check programs that read the text. When you measure what an agent reads, take the text of the recall itself: our LongMemEval script had left the dates out, and gave 70 instead of 77 %.
- **Where BEAM loses its points** ([causes, what others do, three trials](crates/agent-memory-testkit/external-results/right-answers/README.md#where-real-agents-lose-points-on-beam)): real agents get 73 of 100. Of the 27 that are missing about 13 are errors or arbitrary choices of the test, 6 are the agent's, and 8 are memory's. Better excerpts with a tool to open a message, and a timeline, gave no gain, so build neither. The user's standing wishes at the end of a recall may help (+4.5, from -3 to 13): they get their own test, not on BEAM.
- **The [third blind set](docs/plans/persona/v22-blind-3-results.md)** asks 80 ordinary questions without an answer (24 before) and 96 in another language
  than the memory. The older English verifiers answered 31 to 34 of the 80 and the older multilingual ones 38 to 58. `verifier-v5-multilingual` answers 28. Across
  English, Spanish and Portuguese it finds 45 of 64 known facts, against 29 of 32 in the same language.
- **The [fourth blind set](docs/plans/persona/v22-blind-4-results.md)** replaces the third, which is used up, and adds ten small memory banks like those of working
  agents. There the memory that answers comes first for 51 of 80 searches with the answer check (44 before #59) and 58 without (38), and 20 of 40 searches
  without an answer get one. Of the 80, 2 are wrongly called a conflict. On the 352 other checks `verifier-v5-multilingual` passes 259 (245).
- **A second reading before Recall answers** (optional, `verifier-deep-v1`, 24 MB, [results](docs/plans/v2.2-deep-verifier.md)): a deeper model reads the best two memories again. On the
  [fourth](docs/plans/persona/v22-blind-4-results.md) and [fifth blind set](docs/plans/persona/v22-blind-5-results.md) 33 and 12 of 128 questions without an answer get one (51 and 24
  before), and 25 and 17 of 208 known ones are declined (22 and 9). That is as accurate as the adapter behind `recall.second_stage_check`, for 3 ms per recall instead of 18. Only
  one of the two runs, and the adapter wins if it is turned on. **A new embedder needs a new one**, since they share the word vectors.
- **A test over years of use** ([how to run it, numbers](docs/plans/years-of-use.md)): `agent-memory-bench years` follows one invented agent for 3 years, without paid services. What was told in the first month and is
  still true is found as well after 3 years (58 of 60) as after one month, and Recall takes no longer. But of 370 questions about what memory was told, 48 % get a clean answer then, mostly because replaced facts stay current:
  214 of 264 changed facts keep their old value. 24 of 60 questions without an answer get memories, and what was deleted still shows in excerpts of conversations. Run it before and after a change in learning or recall.
- **The same life with real agents** ([numbers, causes, what to change](docs/plans/years-of-use.md#with-real-agents), measured at `198a137`): after three years an agent answers 355 of 370 questions rightly (96 %; the automatic count says 64) and a small model 315 (85 %), for 1,267 and 730 tokens each. All 60 questions that nobody
  answered are declined. When the old and the right value come back together, a capable agent picks the right one in 117 of 127 cases and a small one in 89 of 124: the last line "Say so, or ask" made it leave the question open (see the next point). Next come true facts that are
  ended by news about something else, or by another person's claim (17 of 109 lost answers). **So count old values that an agent believes, not those that come back.** `tools/years-agents` repeats it.
- **What an agent hasn't used for months is found again** (on `main`, not released; [causes, limits, numbers](docs/plans/v2.2-unused-memories.md), AM-ADR-173 and 174): Recall left memories out of the search by meaning when they hadn't been used for 100 days or more, and after three years that is 3,900 of 5,094. Now it searches all of them, and two of the six memories that the answer check reads are those closest
  by meaning. In a second simulated life that wasn't used for choosing, the right value is there for 371 of 386 known facts after three years (358), and nothing or something useless comes back for 9 (20). A small model with the real tools has 83 and 82 of 90 facts right on which the two differ (76 and 64), for 1,006 instead of 1,769 tokens. With a million memories it takes as long as before, once the vectors have been read from the disk.
  In return an old value that was never ended comes back more often beside the right one (129 instead of 110), and 30 instead of 27 of 60 questions that nobody answered get something. Neither misled that model. **The automatic count of clean answers falls by that** (248 to 242), so ask an agent before you judge a change by it.
- **Going back to an older version and forth again leaves no gap** (on `main`, not released; [what to know before going back](docs/deployment-guide.md#52-going-back-rollback), AM-ADR-178): a bank that `v2.2.0-alpha.6` began and an older version went on with had two embedding spaces. No version searched both by meaning, and nothing warned about it. Now the server copies the
  vectors into the space that every version finds, in the background and without the model: 125,000 memories in 2.3 minutes, while recalls and saves stay as fast. `v2.2.0-alpha.5` itself still can't search a bank by meaning that a newer version began.
- **When two memories answer, the last line of a recall says what to do** (on `main`, not released; [wordings, numbers, limits](docs/plans/v2.2-the-newest-holds.md), AM-ADR-168): `THESE DISAGREE: … Give both if both can be true or people disagree; else newest.` On 130 questions after three years the small model has 107 to 111 right answers, from 85 to 87, and the capable
  one 123 as before. BEAM, Memora and LongMemEval change by -0.4 to +0.5 points. The answer check calls half of the facts that add up ("allergic to nuts", "to penicillin") a disagreement, and with words that put the newest first the small model told older ones as if they were over. That still happens, less often. If one memory is marked untrusted, suspect or stale, the line says `Say so, or ask`. **A change of these words has to be tested with lists, disputes and a small model** ([how](tools/which-holds/README.md)).
- **Two public tests, Memora and BEAM** ([how to run them, numbers](crates/agent-memory-testkit/external-results/beam-and-memora/README.md)): `agent-memory-bench memora` and `beam`, with local models only. Measured at `803c6e8`. They count what Recall returns, so
  they are not comparable with published numbers, which a language model judged. Learning is what lacks most in Memora: a default recall has 46 % of what should be there, and 60 % if messages are just saved. It kept 1 of 122 new to-dos and 66 of 159 likes
  told in passing. In BEAM memory holds 79 % of what the answers need and a default recall returned 45 %, and the answer check declines half of the questions that need several sessions. For summaries, lists and
  questions over several sessions ask with `k` 60 and 3,000 tokens (that returned 77 % at `37617bc`, 100 and 6,000 tokens 85, and a default one 58). BEAM is CC BY-SA: measure with it, never copy or train on it. The page also lists what other platforms publish.
- **Excerpts of conversations stay next to the answer** (on `main`, not released; [cause, numbers, what was left out](crates/agent-memory-testkit/external-results/beam-and-memora/README.md#excerpts-of-conversations-next-to-the-answer)): when the answer check found an answer, Recall threw away every excerpt
  that didn't answer alone, and never returned more than 3. Now related ones follow, in 30 % of the tokens that the answer leaves. On BEAM a default recall returns 51 % of what the answers need (45 before), with 2,000 tokens 58 % (47), with 4,000 64 % (51), in the same time.
  When nothing answers nothing is returned, as before. On Memora, with today's learning, it gains 2 points (66 to 68 %). More outdated facts come back too, some of them without the news that ended them. Twice as many candidates bring only 1 to 2 points. Reading the best memories as one text answers too many questions that memory can't answer.
- **An excerpt says what in it is over** (on `main`, not released; [numbers, limits](crates/agent-memory-testkit/external-results/beam-and-memora/README.md#what-is-over-in-an-excerpt), AM-ADR-162): `Hi! [over since 2026-03-02, see m-…: I live in Graz.] I like tea.`, if the memory that quotes the sentence
  has ended. The answer is chosen as before. On Memora 61 % of the outdated facts stay away from a default recall or are marked (58 % before, 61 % before excerpts stood next to the answer). With more tokens 3 to 5 points more come back than then, nearly all with the
  news that ended them. Most of what still comes back unmarked is a memory that learning didn't close.
- **Learning from conversations takes a fraction of the processor time** ([results](docs/plans/v2.2-capture-cost.md)): 3 to 16 s for a long
  agent turn, from 60 to 129, and 0.4 to 1.1 s for a short talk, on one low-priority thread. "Ok, thanks" doesn't start the model. The curator runs on our own integer kernels, and
  `[curator] threads` works (1 by default). Up to `v2.1.0-alpha.8` most long agent turns could not be saved and were read up to six times in vain:
  after an update, `agent-memoryd maintain requeue --all` has them read again. What is left is mostly reading.
- **The small curator writes no memories any more** ([cause and numbers](docs/plans/v2.2-made-up-notes.md)): asked to write, it made up "Procedure: …" entries and closed true memories. Learning from conversations
  has quoted since `v2.2`; since #73 `Reconcile` and `auto_curate_writes` keep the caller's words too (not in `v2.2.0-alpha.4`). **Banks that learned with `v2.1.0-alpha.8` or older still hold such entries**:
  `agent-memoryd maintain relearn` takes them back, opens what they had closed and reads the conversations again. `--dry-run` only counts, `maintain relearn-undo` is the way back.
- **A permanent delete covers the conversation too** ([cause, results and limits](docs/plans/v2.2-really-forget.md)): after `forget --purge` Recall still answered from the stored conversation, and background
  learning could make the memory again. Now the sentences that say the same become `[…]`, memories learned from them go as well, and other facts stay. In the test over years 0 of 8 deleted secrets show after a year (8 before). The same words said by another known person stay and are named. Not in `v2.2.0-alpha.5`. The line `NOT IN MEMORY` no longer hints that somebody was forgotten (AM-ADR-170). Told in other words, 96 of 138 are taken out, and
  3 of 179 neighboring facts go by mistake (20 of 25 and 5 of 36 on sentences never used for fitting). A dry run shows what would go and also 40 of the 42 that stay (this not in `v2.2.0-alpha.6`): use it first. **A new embedder, verifier or comparison of memories (`relation_*.bin`) needs deleting measured again**
  ([how](tools/train-said/README.md)), and a test fails until that is done: once nobody did, and 96 instead of 119 went. Agents on MCP can do it too, in two calls of `memory_forget`: the first shows every sentence that would go, only the second deletes ([guide](docs/deployment-guide.md#deleting-for-good)). Up to `v2.2.0-alpha.5` the tool refused every list of refs, so a retraction failed too.
- **Since `v2.2.0-alpha.5` (on `main`, not released): the text of a Recall says whether memory answers.** Agents that use memory over MCP or the command line got a bare list, where the
  answer could stand below ten unrelated facts. The last line now says `ANSWERED BY m-…`, `THESE DISAGREE: …`, `NO MEMORY ANSWERS THIS`, `MATCHED BY WORDS` (keywords, not judged) or `NOT CHECKED`
  ([all of them](docs/agent-memory-interfaces.md#9-rendering-and-token-budgets), [why](docs/REVIEW.md)). The typed reply had `answer_status` all along and keeps its fields.
  A question without its mark that the busy answer check had no time to read is now `NOT CHECKED`. It used to count as keywords, and then either "answered" or "no memory matches" was a guess (AM-ADR-144).
  Keywords that meet a known conflict show it only when it is about them, and the other memories stay in the list (AM-ADR-150).
- **Questions about the past, and an agent's own fixes** (on `main`, not released; [causes, numbers, limits](docs/plans/v2.2-questions-about-the-past.md)): with an earlier date (`as_of`) Recall now searches by meaning, too, and the answer check knows
  the month: 8 of 8 in a small test, from 2, and 44 of 60 after three years, from 39. "I raised it to 512 MB" is learned as a fact and found by the problem that it solved, since the request and the sentence before it are read along: 38 of 48 fixes, from 10. The text of an
  answer shows them as `(asked: "…")`. Blind sets 4 and 5 decline 38 instead of 42 of 416 known facts, with as many wrong answers. In return 133 instead of 136 of 148 facts of ordinary talk are learned. Still open: an outdated value that was never closed is wrong at the earlier time, too.
- **The answer check reads each memory alone first** (on `main`, not released; [cause, all numbers, three missed limits](docs/plans/v2.2-questions-about-the-past.md#when-the-surroundings-hide-the-answer), AM-ADR-181): `v2.2.0-alpha.6` always read an assistant's words with the request before them. A long request hid known answers, and an unrelated one made the
  check less strict. Now that is read only if nothing answers and the question is closer to both together: 173 instead of 240 of 555 questions without an answer get one, with 397 instead of 401 of 462 known answers. Not measured with a million memories. **When you change what the check reads, also test notes that stand after long, unrelated requests.**
- **A question that was asked before is no longer its own answer** (on `main`, not released; [rule, numbers, limits](docs/plans/v2.2-asked-before.md)): conversations are captured, and the verifier took last week's question for the answer to the same one. Now Recall reads the assistant's reply to it, unless that
  only says that it isn't known, and what the user wrote next. Of 123 questions that memory can't answer, asked again after an "I don't know", 34 get an answer, and 62 if the user had talked on about something else (120 before, 17 when asked for the first time). A known fact that is declined at first is now declined the second time, too,
  unless the reply had it, and a fact told with a question mark ("The heating is on, yes?") can be missed. The older tests, in which nobody asks twice, give the same results.
- **Release `v2.2.0-alpha.5`:** `Reconcile` and `auto_curate_writes` no longer save what the small curator made up (#73), and `maintain relearn` takes back what it wrote on servers that learned with `v2.1.0-alpha.8` or
  older (#74). A name in a question no longer hides the memories without it, which mattered for "I" and "user" ([why](docs/plans/v2.2-small-banks.md#a-name-in-the-question), #75). Same models as `v2.2.0-alpha.4`, and no migration of data.
- **Release `v2.2.0-alpha.4`:** saved facts are put to the curator only with `[curator] check_saved_facts = true` (#70: 12 saves take 1.9 s of processor time instead of 9.8), and `verifier-deep-v1` reads the
  best memories again before Recall answers (#71). It takes the same verifiers as `v2.2.0-alpha.3`, and needs no migration of data.
- **Release `v2.2.0-alpha.3`:** bundles four major improvements since `v2.2.0-alpha.2` plus full Rust 1.99 workspace Clippy hygiene (`T-A1238`):
  - **Token-efficient episode recall (`T-A965`):** base64 data-URI elision, `--oneline`/`--sketch` output modes, automatic exchange framing, and block-type balancing.
  - **Opt-in 2nd-stage answerability checker (`T-A678`):** Granite-R2 LoRA v4 (`--targets all`) + `fused_open_w050` log-odds fusion with SIMD/parallel speedups and pinned `models-v2.2-alpha` verifier-v5 / relation adapter hashes.
  - **AX & recall quality (`T-A1236`):** resolved human-readable `Mention.name` alongside `n-*` refs, `min_score_ratio` recall tail floor to trim low-score noise, `decision` kind alignment, and stdio/HTTP MCP schema parity.
  - **Direct-`Remember` implied supersession (`T-A796`):** curator-backed implied-change detection (`overtake` / `may_replace` with `valid_to`/`has_detail`/`origin` guards) on agent-stored facts, plus neighbor pruning under `auto_curate_writes = true`. Since then off by default, because of its cost (`[curator] check_saved_facts`).
- **Next:** one office runs `v2.2.0-alpha.5` with `verifier-deep-v1` instead of the adapter since 29 December. On its own 95 questions both found the same number. Compare time and memory after a day, keep only one of the two, and then run `maintain relearn` there, `--dry-run` first. Its weak sides are preferences (14 of 48 known ones declined) and keywords without an answer. A new one was tried and failed the
  [sixth blind set](docs/plans/persona/v22-blind-6-results.md), so only its training texts and the changes of the training program are on `main`.
- **Tried and not taken: more memories read before Recall answers, with a new `verifier-deep-v2`** ([causes, numbers and lessons](docs/plans/v2.2-preferences.md)). It declined 6 instead of 21 of 208 known facts, but answered 63 instead of 41 of 128 questions
  that memory can't answer, and was not clearly better at preferences. **Practice sets hid that.** So a candidate for Recall has to beat `main` on the used-up fourth and fifth blind sets, in both kinds of error, before a new blind set is written for it.
  A third one, `verifier-deep-v3`, is twice the size and learned from long questions. It did beat `main` there (34 wrong and 29 declined, from 45 and 38), but on the [seventh](docs/plans/persona/v22-blind-7-results.md) it was level with it (95 of 308 wrong for both, 27 and 23 of 628
  declined), so it isn't taken either ([numbers and lessons](docs/plans/v2.2-long-questions.md)). The sixth and seventh set are used up for the second reading. Both verifiers answer more than half of the questions about preferences that memory can't answer: a question about a wish accepts
  [any other wish of the same person](docs/plans/v2.2-long-questions.md#why-preferences-without-an-answer-get-one).
  So the [eighth](docs/plans/persona/v22-blind-8/README.md) asks mostly about preferences and people: 624 questions that memory can't answer and 344 that it can, enough to see a difference of about 5 points in 8 of 10 runs. It is sealed, and nothing has been scored on it. Teaching `verifier-deep-v1` with a large model's verdicts [made it stricter, not better](docs/plans/v2.2-long-questions.md#a-small-model-taught-by-the-large-one-not-taken), so that one never got there.
- **When memory can't answer and the answer check says that it does, agents hardly ever believe it** ([numbers, limits](crates/agent-memory-testkit/external-results/wrong-answers-and-agents/README.md)): for 131 such questions Claude Sonnet and Haiku made up nothing in a reply, with today's last line and with a more careful one (in a form Sonnet filled 1 field wrongly and Haiku 5). So no checker is trained for now, and the eighth set stays sealed.
  When only an outdated value comes back they do give it as the answer (9 and 8 of 9). Known facts that are declined are lost unless the agent asks again, and with the real tool agents do: of 60 such facts Sonnet found all, and Haiku 50 and 57. Now the text says how (`Ask once more in other words, with k: 60, max_tokens: 3000`, AM-ADR-167), and Haiku finds 59, for a seventh to a quarter more tokens in a large memory. For 84 questions about another person or project, or that presuppose something false, neither made up anything. So Recall doesn't show a list of the closest memories: with 200 tokens it has the answer for 8 of 28 in a large memory, and every question without an answer would pay for it. The words were chosen with these questions, so it isn't a blind test, and only Claude models were measured.

## Previous version on `main` (`v2.1` — Dedicated Neural Semantic & Async Self-Maintaining Architecture)

**`v2.1` is live on `main`** (squash-merged from `v2/semantic-memory`, which preserves the full development history alongside M19's preserved snapshot on `m19/semantic-recall-verification` at `1f5c09b`).

- **Architecture, Deployment & Results:** Read [Deployment Guide](docs/deployment-guide.md), [AMP v1 Wire Vectors](docs/amp-v1-wire-vectors.md), [Portable Agent Skill](skills/agent-memory/SKILL.md), [v2 Architecture](docs/plans/v2-semantic-memory-architecture.md), [v2 Tier 1 Results](docs/plans/v2-semantic-memory-results.md), [v2 Tier 2 Curator Results](docs/plans/v2-tier2-curator-results.md), [v2 Tier 2.1 System-1 5-Class Results](docs/plans/v2-tier2.1-system1-results.md), and [v2.1 Production Readiness & Linux Load Trials](docs/plans/v2-production-readiness.md).
- **What changed (`−27,535` lines deleted, `−1.46 MB` `semantic.bin` removed, `0` crates added to `Cargo.lock`):**
  1. Replaced the legacy 25,140-line English syntax verifiers (`read/recall/{decision,chronology}`) with clean hexagonal ports (`ports::Verifier`, `ports::MemoryCurator`) and a ~1,143-line deterministic scoping + neural verification layer (`read/recall/decision/`).
  2. Added pure-Rust CPU SIMD `BertVerifier` (`crates/agent-memory-embed/src/verifier.rs`, `#![forbid(unsafe_code)]`, `<= 2e-6` PyTorch parity, bounded single-flight `verify_within` load shedding on up to 4 threads, zero GPU/Python/ONNX runtime, backward-compatible 3/4/5-class `LabelMap`) plus zero-leakage `4→5` warm-start training & KL-distillation tooling (`tools/train-verifier/train.py`).
  3. Built **Tier 2.1 Laya-style 5-class non-autoregressive System-1 decision engine** (`absent`, `supports`, `contradicts`, `context_only`, **`supersedes`**) in `pipeline/consolidate.rs` with strict asymmetric bi-temporal `valid_to` invalidation (`fwd >= 0.90 && rev < 0.35 && max_contra < 0.30`, never `Status::Retired`, preserving `as_of` history), procedural playbooks (`CuratorAction::UpsertProcedure` → `Kind::Lesson`), probationary relationship/identity evolution, and non-destructive System-1 default (`auto_curate_writes = false`, opt-in `[curator] auto_curate_writes = true` with System-1 → System-2 escalation gating).
  4. Added **pure-Rust CPU quantized `Qwen2.5` / `Qwen3` GGUF Curator SLM** (`crates/agent-memory-embed/src/{qwen_gguf.rs,curator.rs}`, O(1) system-prompt KV prefix cache, pure-Rust safetensors-to-GGUF quantizer, **0 new crates**) + pluggable `CommandCurator` / `OpenAiCurator` adapters (`crates/agent-memory-extract/src/curator.rs`) + `[curator]` / `[recall]` server config (`config_file.rs`, `runtime.rs`) + MLX & Google Colab trainers (`tools/train-curator/`).
  5. **Production Wiring & 3-Layer Integration Stack (v2.1):**
     - **Conscious `Reconcile` RPC + Subconscious Episode Distillation:** Backward-compatible `rpc Reconcile` across `docs/agent-memory-interfaces.md`, `proto/`, `agent-memory-codegen`, `core`, `cli`, and `sdk`, plus `pipeline::distill` + `[worker] extractor = "curator"` so captured episodes and Claude Code / Codex hook transcripts distill asynchronously on CPU (`0 ms` live write ML).
     - **Zero-Dep `agent-memory mcp` (Stdio) + Standalone HTTPS Streamable HTTP MCP (`POST /mcp`) + Portable Skill:** Stdio MCP JSON-RPC 2.0 server (`crates/agent-memory-cli/src/mcp.rs`, 8 tools + MCP-native `MCP_PRIMER` in `initialize.result.instructions` and `agent-memory://primer` + `--print-config`, I-13 fencing, `0` new crates, Linux ARM64 stripped CLI stays **`1,446,720 B`**!) + opt-in dedicated Streamable HTTP / HTTPS MCP listener directly in `agent-memoryd` (`crates/agent-memory-server/src/mcp_http/`, `[mcp_http]` / `--mcp-http-listen`, `rustls` HTTPS or fail-closed loopback HTTP behind reverse proxies like `cloudflared`, per-agent Bearer isolation supporting both short-lived AMP `amt_` tokens and revocable long-lived `amk_` MCP API keys managed live via `agent-memoryd mcp-key create|list|revoke` with zero restart, per-principal `mcp-session-id`, RFC 9728 discovery, `2024-11-05`..`2026-07-28`) + [skills/agent-memory/SKILL.md](skills/agent-memory/SKILL.md) + [docs/deployment-guide.md](docs/deployment-guide.md).
     - **Pinned Model Packaging & Auto-Discovery:** `blake3`-pinned manifests for `verifier-v4.1-multilingual`, `verifier-v4-multilingual`, `verifier-v4`, `verifier-v3`, `verifier-tiny-v3`, `curator-0.5b-v3-q8`, and `curator-0.5b-v2-q8` in `agent-memory-embed/src/{manifest.rs,cache.rs}`, wired into `agent-memoryd model list|install|gc`, `<data_root>/models/` auto-discovery (`preferred_verifier_dir` & `preferred_curator_dir`), and [tools/package-models.sh](tools/package-models.sh). Pre-built stripped Linux `x86_64`/`aarch64` tarballs ship via `.github/workflows/release-binaries.yml` (`v2.1.0-alpha.8` on `main`; model packs were on `models-v2.1-alpha`, now on `models-v2.2-alpha`).
     - **2-vCPU Linux ARM64 Docker Load Trials:** CLI budget **PASS** (`1,446,720 B`, `0.35 ms` Unix / `0.61 ms` TLS p50, `2.4 MiB` RSS); `v3-async` short **beat M19** (`20.49 / 38.65 ms` vs `20.50 / 43.80 ms`, `0` fail, `0` late, `324.0 MiB` peak RSS); `v3-sync` short cleared `< 25 / < 75 ms` (`20.67 / 62.93 ms`, `0` fail, `0` late); single-flight load shedding cut `v3-sync` long p50 `3.7×` (`110.2 → 29.3 ms`).
  6. **Host-Agnostic Hardening, Runtime Metrics, AMP v1 Golden Vectors & Linux `x86_64` Profile A Verification:**
     - **Strict Host-Token Isolation:** Added `--strict-host-token` & `--token-file <path>` (fail-closed, zero `.agents/` or `.git` scan, live token rotation in CLI & MCP), dropped `agt_` prefix filter for arbitrary `[A-Za-z0-9_-]{1,128}` bank IDs, validated & audited `TokenIssueInput.session`, and fixed admin `Status` + `Call.json_request` error envelopes.
     - **Two-Sided Metrics & Pilot/Release Telemetry:** Added tenant-isolated/admin-aggregated `StatusOutput.metrics` (`RuntimeMetrics`: per-verb latency/errors, recall quality/`Reflect`/async supersessions, curator distillation/queue/RSS/model states) and extended `[dogfood]` logging (`text = false` release default vs `text = true` secret-redacted pilot mode) across `Recall`/`Context`/`Remember`/`Capture`/`Reconcile`.
     - **AMP v1 Golden Vectors & Linux `x86_64` Profile A:** Published byte-exact [AMP v1 Wire Vectors](docs/amp-v1-wire-vectors.md) + [amp-v1-golden-vectors.json](docs/fixtures/amp-v1-golden-vectors.json) (including `AgentExport` `blake3` footer + non-destructive `AgentImport(as_agent)` bank cloning), verified `linux/amd64` binaries (`1.68 MB` CLI / `29.6 MB` daemon), `blake3`-pinned tarball installation (`tools/package-models.sh`), end-to-end Profile A Recall (`40/40` hits, `1.13 GiB` peak `VmHWM` with all 3 models loaded), and live subconscious Curator episode distillation (`1` episode → `1` lesson).
     - **Managed Curator Lifecycle (`ManagedCurator`) & Hybrid Curator Context Retrieval:** Added lazy-load + idle-unload (`[curator] unload_after_minutes = 15` default, `0` = always warm, env `AGENT_MEMORY_CURATOR_UNLOAD_MINUTES`) with `malloc_trim()` on Linux glibc (`~324 MiB` idle RSS), upgraded `pipeline::distill`, `write::reconcile`, and `Engine::reconcile_observation` from naive top-24 scans to 4-channel hybrid retrieval (`read::curator_context`: off-txn vector KNN + entity spotting + IDF-prioritized FTS/pending + recency tail, strict rule/external/privacy exclusions), upgraded `agent-memoryd dogfood report` for v2.1 pilot events (`Context`, `Capture`, `Reconcile`, `answer_status`, `error_codes`), and added GitHub Actions CI + multi-arch Linux (`x86_64`/`aarch64`) release binary workflows (`.github/workflows/`).
- **Measured Pure-CPU Results (zero rules, `0` unsupported returns across all modes):**
  - **Tier 2.1 Calibrated 22M `verifier-v4` Sync + Async (`87 MB`, `7.78 ms` 1-pair / `8.73 ms` 4-pair CPU, `8.34e-7` PyTorch parity):** **`174/176` (`98.86%`, CLEARS `>= 173/176` RELEASE GATE, `+9` vs 25k-line M19, `+17` vs M18, `12/12` absence, `4/4` ambiguity, `4/4` conflict, `4/4` multi-hop, `4/4` fact, `4/4` temporal revision, `0` unsupported)** on sealed blind `m19-independent` (`p50 13.2 ms / p95 74.2 ms`), **`171/176` (`97.2%`, `fit 44/44`)** on 4-split, and async `158/176` 4-split / `156/176` (`100%` recall@10, `4.7 ms` p50) `m19-independent`.
  - **Tier 2.1 Calibrated Multilingual `verifier-v4.1-multilingual` (mMiniLMv2-L6-H384, BF16 paged 250k XLM-R vocab + `12 MiB` hot prefix RAM, cross-tokenizer EN KL-distilled from calibrated `verifier-v4` with 1:1 SQuADv2 same-para negatives + entity-bank QA, `2.56e-6` EN/ES/PT PyTorch parity):** **`166/176` (`94.32%`, `+9` vs prior multilingual, BEATS 25k-line English M19 `165/176`, `0` unsupported, `17.2 ms` p50)** on sealed blind `m19-independent` sync, **`166/176` (`94.32%`, `+13` vs prior multilingual, `fit 43/44`, `confirm 43/44`, `heldout 42/44`)** on 4-split sync, async `158/176` 4-split (`+1`, ties EN `v4`) & `156/176` (`100%` recall@10, `5.9 ms` p50) `m19-independent`, **`100.0%` ES/PT Pool B (`560/560`)**, **`98.77%` EN Pool B supersedes / `100.0%` contradicts / `99.65%` absent**, real-engine EN + native ES/PT E2E PASS (`24.4 ms` ES bg consolidate, `0.24 ms` live Recall).
  - **Tier 2.1 Multilingual `verifier-v4-multilingual` (prior `verifier-v3`-distilled checkpoint):** `100.0%` ES/PT Pool B (`560/560`), `m19-independent` async `156/176` (`4.22 ms` p50) & sync `157/176` (`89.20%`, `13.36 ms` p50), 4-split async `157/176` / sync `153/176`.
  - **Tier 2.1 22M `verifier-v3` Sync + Async (`87 MB`, `7.97 ms` 1-pair / `8.32 ms` 4-pair CPU):** **`165/176` (`93.75%`, TIED 25k-line M19, `+2` vs `v2`, `+8` vs M18, `4/4` ambiguity, `4/4` conflict, `4/4` multi-hop, `0` unsupported)** on sealed blind `m19-independent` (`p50 12.2 ms`), and `161/176` (`91.5%`) on 4-split (`p50 10.3–13.1 ms`).
  - **Tier 2.1 22M `verifier-v3` Async-Only (`verify_on_read=false`, `0 ms` live ML):** **`158/176` (`89.8%`, `+1 / −0` vs `v2-async`, `0` false supersessions)** 4-split (`p50 3.7–5.7 ms / p95 12.2–13.7 ms`), `156/176` (`88.64%`, `100%` recall@10, `p50 3.7 ms`) `m19-independent`; real CPU E2E (`17.86 ms` bg consolidate, `0.40 ms` live Recall) + sealed OOD Pool B **`100.0%` conflict P/R** & **`94.1% P / 90.6% R` asymmetric supersede** (`100.0% P` at `>= 0.95`, `0` orthogonal FPs).
  - **Tier 2.1 KL-Distilled 4.4M `verifier-tiny-v3` (`17.5 MB`, `0.35 ms` 1-pair / `0.43 ms` 4-pair CPU):** Async-Only `156/176` (`88.6%`) 4-split & `156/176` (`88.64%`, `p50 3.5 ms`) `m19-independent`, `100.0%` OOD supersede precision (`0` FP); Sync `150/176` (`p50 3.5–5.8 ms`).
  - **Tier 2 Local GGUF Curator (`curator-0.5b-v3-q8`, `500.8 MiB`, full 152k multilingual vocab, multi-turn `[user]/[assistant]` + EN/ES/PT):** **`100.0%`** JSON syntax & strict schema validity (`140/140`), **`7/7 (100%)`** byte-exact BF16 parity, **`96.67%`** pure-Rust CPU 7-class Macro-F1 (`97.37%` MLX 600-row, `+12.1 pts` vs `v2`), **`98.08%`** exact target-ref (`51/52`), **`100.0%`** `supersede` / `flag_conflict` / `upsert_procedure` / `add` / `noop` F1, **`90.0%` CPU / `93.3%` MLX** `update_relationship` F1 (`+20.8–24.1 pts`), **`97.32%`** multi-turn transcript accuracy (`218/224`), **`99.04%`** ES/PT multilingual accuracy (`103/104`), **`100.0%`** prompt-injection refusal (`0` rule forgeries), real-engine `tier2_curator_e2e` PASS (`live Remember 0.46 ms`, `live Recall 0.40 ms`, `0 ms` live ML).
- **Cached local models (untracked in Git):** `~/.cache/agent-memory/models/{granite-r2, verifier-v2, verifier-tiny-v2, verifier-v3, verifier-tiny-v3, verifier-v4, verifier-v4-multilingual, verifier-v4.1-multilingual, curator-0.5b-v2-q8, curator-0.5b-v3-q8}`.

---

## Previous Milestone Snapshot · M19 (`m19/semantic-recall-verification`, Preserved Untouched)

M19 is preserved on `m19/semantic-recall-verification` (`1f5c09b`, frozen runtime `a97b16e`, branched from M18 at `5bb15a1`). [PR #31](https://github.com/agenticorghq/agent-memory/pull/31) contains the M1–M17 history. The [M19 release assessment](docs/plans/persona/m19-results.md) and [M19 scoreboard](docs/plans/persona/m19-scoreboard.json) record the full paired evidence and hardware disclosures.

## Resume a session

1. On a new machine, clone `https://github.com/agenticorghq/agent-memory.git`
   and stay on `main` (`v2.1` active line; `v2/semantic-memory` and
   `m19/semantic-recall-verification` remain preserved as history branches).
   In an existing checkout, check where you are and what has changed.
   Preserve existing work. If the branch or runtime has moved, inspect
   the newer commits before using the numbers below.

   ```sh
   git status --short --branch
   git log -5 --oneline
   git log -1 --oneline -- apps crates proto migrations Cargo.toml Cargo.lock
   git diff --stat a97b16e -- apps crates proto migrations Cargo.toml Cargo.lock
   ```

2. Read the [M19 assessment](docs/plans/persona/m19-results.md) and the
   [baseline](#m19-baseline-and-remaining-gaps). The [milestone index](docs/plans/persona/README.md)
   holds the M1–M19 history. The [decision ledger](docs/REVIEW.md#current-decisions)
   and [specifications](docs/README.md) describe the product contract.
3. If continuing milestone work, check for a newer plan or result first.
   For measurements, [reproduce the baseline](#reproduce-the-baseline).
   For host integration, start with the [two-turn CLI and Rust example](docs/persona-quickstart.md)
   and [host guide](docs/plans/persona/m10-m11-host.md).

## What this subsystem must do

Give a long-running agent continuity across sessions, restarts and
changes of mind. Instances of the same named agent share state. Keep
other agents isolated. Preserve identity, mandatory rules, user and
relationship state, episode provenance, learned facts, procedures
and future commitments. Distinguish when a fact was true from when
the agent learned it. A correction must change the current answer
while preserving authorized history. Erasure must remove access across
all surfaces, including old snapshots and background work.

| Follow a turn | Start in the implementation |
| --- | --- |
| Authenticate, authorize and dispatch | [Server gateway](crates/agent-memory-server/src/gateway.rs), [core dispatch](crates/agent-memory-core/src/dispatch/mod.rs) |
| Hydrate rules, identity, state and reminders | [Context](crates/agent-memory-core/src/read/context.rs), [brief](crates/agent-memory-core/src/read/brief), [reminders](crates/agent-memory-core/src/read/reminders.rs) |
| Find, verify and pack cited evidence within budget | [Recall](crates/agent-memory-core/src/read/recall/mod.rs), [decision](crates/agent-memory-core/src/read/recall/decision/mod.rs), [neural verifier](crates/agent-memory-embed/src/verifier.rs), [packing](crates/agent-memory-core/src/read/recall/pack.rs) |
| Capture episodes, remember facts, reconcile and apply revisions | [Capture](crates/agent-memory-core/src/write/capture.rs), [Remember](crates/agent-memory-core/src/write/remember.rs), [reconcile](crates/agent-memory-core/src/write/reconcile.rs), [revision](crates/agent-memory-core/src/write/revise.rs) |
| Extract, asynchronously consolidate and maintain the store | [Pipeline](crates/agent-memory-server/src/pipeline.rs), [consolidate](crates/agent-memory-core/src/pipeline/consolidate.rs), [ingestion](crates/agent-memory-core/src/ingest), [extraction](crates/agent-memory-extract), [maintenance](crates/agent-memory-core/src/write/maintain.rs) |
| Check behavior through the public contract | [Protocol](proto), [CLI and SDK](crates/agent-memory-cli), [benchmark](apps/agent-memory-bench), [persona fixtures and scoring](crates/agent-memory-testkit/src/persona) |

## M19 baseline and remaining gaps

The [paired service trials](docs/plans/persona/m19-service.md) ran
`12,000` scheduled operations across frozen M18 (`a416015`) and M19 (`a97b16e`)
on the same isolated 2-vCPU ARM64 Linux 6.18.58 container (`8 GiB` RAM,
virtual overlayfs, no AVX-512). Recall times are median / p99. The archive
runs include compaction cleanup and the benchmark process. Keep these
workloads separate.

| Measure (paired 2-vCPU Linux ARM64) | M18 | M19 | Goal |
| --- | ---: | ---: | ---: |
| Short Recall, ms | 21.08 / 50.89 | **20.50 / 43.80** | <25 / <75 |
| Long Recall, ms | 27.41 / 57.41 | **27.20 / 56.79** | <25 / <75 |
| Late vectors (short / long, of 1,800 each) | 0 / 0 | **0 / 0** | 0 |
| Capture p99, short / long schedule, ms | 10.78 / 11.12 | **10.90 / 7.69** | <15 each |
| Warm daemon peak at 100k, MiB | 336.4 | **331.9** | ≤512 |
| Full vector archive peak at 100k, MiB | 297.5 (M18 run) | **303.1** (0 resid tmp) | ≤512 |
| Durable writes/s, 1 / 100 agents (overlayfs) | — | **8,046 / 8,936** | 2,000 / 10,000 |
| Durable writes/s, 100 agents (`/dev/shm` ceiling) | — | **14,899** | 10,000 |
| Disclosed histories (13 groups, 52 histories) | 2,142/2,288 | **2,280/2,288 (+138 / −0)** | Track gains and losses |
| Sealed M19 independent histories (4 new histories) | 157/176 (89.2%) | **165/176 (93.75%, +8 / −0)** | ≥173/176 |
| Unsupported returns on those new histories | 0/44 | **0/44** | 0 |

**M19 broke the `~89%` unseen generalization ceiling while preserving all
M18 memory and performance wins, but finished `8` checks short of the
`≥ 173/176` release gate.**

* **Semantic Recall verification (MAJOR BREAKTHROUGH — 8 CHECKS SHORT OF
  GATE):** Replacing closed lexical synonym tables with a compiled
  Princeton WordNet 3.0 binary lexicon (`semantic.bin`, `1,461,785` B
  static rodata in `agent-memory-core`) and a bounded Granite `SpanAligner`
  lifted all 52 disclosed histories from `2,142` to **`2,280/2,288`
  (`99.65%`, `+138 / −0`, `0/572` unsupported, 10 of 13 cohorts at
  `176/176`)** with `1,887/1,920` on both `evidence_matrix` backends and
  `108/108` on `m13-wording`. On the four blind sealed M19 independent
  histories (retained unconditionally on first run), M19 lifted frozen M18
  from `157/176` (`89.2%`) to **`165/176` (`93.75%`, `+8 / −0`, `0/44`
  unsupported, `80.0%` abstention precision, `4/4` conflict, `12/12`
  preference, `4/4` multi-hop)** with **zero lexical-synonym misses**. All
  `11` remaining misses are structural abstentions (`7` `chronology/`, `2`
  fronted-preposition ambiguity, `2` multi-clause/container direct recall).
  See [M19 quality analysis](docs/plans/persona/m19-quality.md) and
  [paired quality counts](docs/plans/persona/m19-quality.json).
* **Service latency, memory, and capacity preserved (ZERO OVERHEAD):**
  Paired Linux ARM64 `arrivals.py` (`12,000` calls) confirmed `0/3,600`
  late vectors, `20.50 / 43.80 ms` short Recall, `27.20 / 56.79 ms` long
  Recall, `10.90 / 7.69 ms` Capture p99, `331.9 MiB` max warm daemon RSS,
  `303.1 MiB` full 100k vector archive peak RSS (`0` residual scratch
  files), and `14,899 acks/s` 100-agent `/dev/shm` throughput (`8,936
  acks/s` overlayfs). Stripped Linux CLI stayed byte-identical to M17/M18
  (`1,446,720` B, SHA-256 `59d704df...`).

**Reliability evidence and open host checks.** The [M19 verification report](docs/plans/persona/m19-verification.md)
records **`1,194` passing Linux workspace tests with zero failures**, all
`6` ignored tests passing separately, `persona_pair` (`2/2`),
`engineering.rs` (`9/9`), `agent-memory-codegen check`, all `8` trace
suites (`7,238/0/61` ×3 standard plus `S7 82`, `S10 54` ×3, `S11 122`), and
`50` forced `kill -9` cycles (`105,125` acknowledged writes across 9
agents, `187,043` presence checks, `0` lost, `0` duplicated). Bare-metal
x86-64 AVX-512 NVMe runs, external corpora (`CORPORA_DIR`, `LME_DATA`,
`EXTRACT_CACHE`, `CALENDAR_CACHE`), `dmsetup`/loop block faults,
`unshare -n` namespace isolation, and LazyFS power-loss verification were
unavailable on this host and remain open checks.

## Proposed M20 work

Start with `docs/plans/persona/m20-architecture.md` and
`docs/plans/persona/m20-plan.md`, using [M19 architecture](docs/plans/persona/m19-architecture.md)
and [M19 plan](docs/plans/persona/m19-plan.md) as templates. Seal four
fresh M20 independent histories (moving M19's four histories into the
regression suite) before modifying Recall code.

1. **Close the final `8` checks to `≥ 173/176` via three general
   structural fixes (Primary release blocker):**
   - *Chronology clause structure & cross-conjunct anaphora (`7/11` sealed
     M19 misses):* Parse prepositional scope inside `"Which came first on
     <Scope>, A or B?"` and imperative `"Place <A> and <B> ... in date
     order"`, resolve cross-conjunct `"its"` possessives inside compound
     VPs (`"brought <Obj> ... and completed its ..."`), and allow WordNet
     compound head-noun alignment (`"cloth"` ↔ `"tablecloth"`).
   - *Fronted-preposition ambiguity (`2/11` sealed M19 misses):* Handle
     leading `"At/In/On what ..."` interrogatives in
     `decision/reports/ambiguity.rs`.
   - *Multi-clause lead-in & container-subject direct recall (`2/11` sealed
     M19 misses):* Carry declarative lead-in antecedents across `;
     where/what/which ...` into elliptical objects (`"the spares"`), and
     support container-subject `"Which container ... holds <Obj>?"`
     queries in `decision/ground/`.
2. **Confirm bare-metal x86-64 AVX-512 NVMe targets and open checks:**
   Re-run paired `arrivals.py`, `capacity`, external corpora, and
   privileged fault suites on bare-metal x86-64 AVX-512 NVMe hardware to
   confirm `< 25 ms` long Recall p50 and `≥ 10,000 acks/s` NVMe capacity.
3. **Fix pre-existing `fleet` bench panic:** Fix the zero-divisor panic in
   [latency_store.rs](crates/agent-memory-testkit/src/latency_store.rs#L33).

## How to run a milestone

* **Plan first.** The lead owns the architecture, detailed work order,
  shared interfaces, integration, personal review and release decision.
  Once the plan is reviewed, use cost-effective agents in parallel for
  independent work when authorized. Assign one writer per file. Keep
  fresh evaluation fixtures separate from implementation. See the
  [delegation guide](docs/plans/persona/README.md#how-to-delegate-a-package).
* **Protect the contract.** Keep production Rust-only and reads local.
  Respect the [unsafe allowlist](.github/unsafe.allow), [engineering rules](docs/agent-memory-implementation-plan.md)
  and 800-line target for Rust files. Keep generated protocol files
  synchronized. Preserve authorization, trust, redaction, idempotency,
  historical visibility, mandatory rules and deletion guarantees.
* **Freeze the comparison.** Record revisions, model and fixture hashes,
  seed, budgets, hardware, cache state and sync policy. M18's four
  histories are now regression data. Reserve new independent histories,
  preflight setup without scoring Recall, freeze both readers, retain
  the first evaluation and inspect every changed delivery. Never tune
  against hidden cases, encode benchmark-specific rules or move the gates.
* **Publish evidence.** Keep focused commits and push reviewed checkpoints
  to the working branch. Verify the remote head. Record failures, skips,
  unavailable inputs and before/after results. Update this page and the
  [milestone index](docs/plans/persona/README.md) with the tested revision,
  release decision and next action. Keep credentials, live stores, model
  files and private benchmark artifacts out of Git.

## Reproduce the baseline

Use the [M19 build and replay procedure](docs/plans/persona/m19-verification.md)
and [full verification runbook](docs/plans/persona/verification.md).
The M19 paired Linux suite ran inside an isolated 2-vCPU ARM64 Linux 6.18.58
container (`8 GiB` RAM, virtual overlayfs, Rust `1.100.1`, Granite 384,
Python 3.11+, no AVX-512). Bare-metal reference measurements should use x86-64
with AVX-512 and NVMe storage. A fresh checkout needs its own toolchain,
model, corpora and replay inputs.

From a clean M19 checkout (`a97b16e`), point `AGENT_MEMORY_MODEL_DIR` at the
[pinned local model](crates/agent-memory-embed/src/manifest.rs).
These commands check the sealed manifest and run the core verification steps.

```sh
shasum -a 256 -c docs/plans/persona/m19-independent.sha256
cargo fmt --all -- --check
cargo run --locked --release -p agent-memory-codegen -- check
AGENT_MEMORY_REQUIRE_MODEL=1 cargo test --locked --release --workspace \
  --no-fail-fast -- --test-threads=1
git diff --check
```

Run the separate ignored tests, trace suites, real-corpus controls,
matrix, archive sizes and paired service trials in the runbooks.
Use [the comparison tool](tools/m16/compare.py) on matched histories
and [the arrival runner](tools/m17/arrivals.py) with [its summarizer](tools/m17/summarize.py)
for latency and memory. Use disposable stores and distinct build
outputs for substituted fixtures. Run timed workloads one at a time.
Report missing inputs or host capabilities explicitly.
