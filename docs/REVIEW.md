# agent-memory: review and decision ledger

This file is the single decision ledger. The newest entry,
[round 87](#round-87-2026-12-30-one-space-for-a-bank-that-two-versions-wrote-to) (the server brings a bank that two versions wrote to back to one embedding space), comes first. Rounds [86](#round-86-2026-12-30-what-the-user-wants-in-every-conversation) (what the user wants in every conversation stands at its start), [85](#round-85-2026-12-30-the-closest-memory-is-always-named) (a save always names the closest memory), [84](#round-84-2026-12-30-a-fact-ends-only-if-both-models-can-believe-it) (a fact ends only if both models can believe it), [83](#round-83-2026-12-30-what-wasnt-used-for-months-is-still-known) (every recall searches the unused memories by meaning, too, and the answer check reads the two closest), [82](#round-82-2026-12-30-a-save-names-what-it-may-replace) (a save names what it may replace), [81](#round-81-2026-12-30-the-same-words-in-another-order) (the same words in another order are not the same), [80](#round-80-2026-12-30-a-permanent-delete-says-what-it-leaves) (a permanent delete says what it leaves), [79](#round-79-2026-12-30-the-year-of-a-day-and-no-hint-of-a-forgotten-person) (the days of a recall all have their year or none, and a forgotten person leaves no hint), [78](#round-78-2026-12-30-which-memory-holds-when-two-answer) (which memory holds, when two answer), [77](#round-77-2026-12-30-how-to-ask-again-when-nothing-answers) (when nothing answers, the text says how to ask again), [76](#round-76-2026-12-30-the-day-of-every-memory-and-a-second-recall) (every memory has its day in front, and an agent is told when to ask once more), 75 (calls wait in line, and goals for what a server may cost), 74 (an excerpt says what in it is over) and [round 73](#round-73-2026-12-30-the-past-and-an-agents-own-fixes) (questions about an earlier time are searched by meaning, and
an agent finds its own fixes again) are next. After rounds 72 to 56 below comes
[round 55](#round-55-2026-12-23-recall-in-a-small-memory) (in a memory of 5 to 30 entries tags and age decided what
came first; now the question does, and `answerable` is only said when a verifier checked), then
[round 54](#round-54-2026-12-23-no-cross-encoder-any-more) (Recall has no cross-encoder any more), then
[round 53](#round-53-2026-12-23-recall-on-a-busy-server) (Recall on a busy CPU: the threads of a model pass no
longer wait for a paused one, and a Recall waits for its turn, where it was refused after 100 ms), then
[round 52](#round-52-2026-12-23-an-answer-brings-what-is-related) (with answer checking on, a large recall
still gives 113 to 115 right answers of 118, but a default one gave 69, because it returned at most 3
memories; the answer now comes first and the related memories after it, and a default recall gives 111), then
[round 51](#round-51-2026-12-22-a-large-recall-is-for-reading) (with the verifier on, recall returned at
most 3 memories however many were asked for, so the evidence was in context for 33.9 % of LongMemEval
questions; a recall of more than 50 no longer picks, and is back at 99.5 %), then
[round 48](#round-48-2026-12-12-the-full-longmemeval-qa-with-gpt-readers) (the first paid run over
all 500 questions: 88.6 % with gpt-5.4-mini and 85.0 % with gpt-4o, graded by the official GPT-4o
judge), then
[round 47](#round-47-2026-12-11-the-evidence-fits-a-12k-context) (a deep recall reads the vector
list 200 deep and dates in the question count by default; with the retrieved user turns packed
densely, a 12k context holds all the evidence for 99.5 % of LongMemEval questions and a 6k one for
96.4 %, against 92.6 % and 86.6 %; the Sonnet reader scores 114 of 118 at 12k), is first below, then
[round 46](#round-46-2026-12-11-a-bigger-reader-budget) (`recall` takes up to 32,000 tokens and 200
memories, since a 30k context holds all the evidence for 96.9 % of LongMemEval questions against
92.6 % at 12k; question sub-queries were tried and dropped), then
[round 45](#round-45-2026-12-10-p2-c7c-the-two-open-1m-gates) (both open 1M gates pass: full recall
was measured on a cold store, and the code index now loads from a contiguous snapshot file), then
[round 44](#round-44-2026-12-10-p2-c7b-one-million-memories) (the engine measured at 1M
memories: three slow reads found and fixed, recall under budget except when the query is embedded),
then
[round 43](#round-43-2026-12-10-p2-c8-tpm-device-keys-through-agent-memory-keys) (a device key can
live in the TPM, used through a small helper so the light CLI links no TPM library), then
[round 42](#round-42-2026-12-10-p2-c7a-lexical-indexing-leaves-the-acknowledgement) (a new memory
waits in a queue for the full-text index, so writes are about a quarter faster, and recall still
finds it by its words at once), then
[round 41](#round-41-2026-12-10-p2-c6b-entity-merges) (the admin merges two entities and can undo
it, reads follow the merge, and near duplicates that are not people merge daily), then
[round 40](#round-40-2026-12-10-p2-c6a-near-names-and-review) (a near spelling of a known name
resolves to it, except for people and agents, whose near pairs wait in `review`), then
[round 39](#round-39-2026-12-10-p2-c5b-replay) (each sleep cycle revisits the most salient recent
memories and links them to what happened since), then
[round 38](#round-38-2026-12-10-p2-c5a-reflection) (an agent asks what to reflect on, and the
server has a worker reflect for it once enough salient experience piles up), then
[round 37](#round-37-2026-12-10-dogfooding-the-recall-log-the-scoreboard-and-replay) (dogfooding:
the server logs the agents' memory use, a scoreboard scores it, and real conversations replay
offline), then
[round 36](#round-36-2026-12-10-p2-c4c-the-built-in-worker-reads-workspace-documents) (the server
reads workspace documents itself, section by section, through one path validator), then
[round 35](#round-35-2026-12-10-p2-c4b-rules-from-documents-and-changed-documents) (an admin
document yields rules only with a verified quote, and a changed document marks every reader's
memories stale), then
[round 34](#round-34-2026-12-10-p2-c4a2-documents-read-for-the-agent) (a host registers a
document's sections and a worker projects them into the agent's memories, at capped trust), then
[round 33](#round-33-2026-12-09-p2-c4a1-reading-a-document-consciously) (an agent that reads a
document remembers its takeaways anchored to the section they came from, and can ask what it knows
from it), then
[round 32](#round-32-2026-12-09-p2-c3-epochs-and-quarantine) (older lessons are quarantined when
the model or stack changes, and come back by proving themselves), then
[round 31](#round-31-2026-12-09-the-best-cross-encoder-reads-30-deep-aside-keys) (the best
cross-encoder reads 30 deep; aside keys find facts said in passing; recency costs nothing under
rerank), then
[round 30](#round-30-2026-12-09-p2-c2-and-c1-utility-trajectories-and-the-job-queue) (P2 begins: lessons earn their rank,
trajectories stage what they learn, and the server runs its own extraction worker), then
[round 29](#round-29-2026-12-09-recall-names-the-source-thread) (recall names the thread a memory
came from), then
[round 28](#round-28-2026-12-08-a-cross-encoder-reorders-recalls-top-20) (a cross-encoder reorders
recall's top 20), then
[round 27](#round-27-2026-12-08-t1-threads-and-provenance) (threads and provenance: one agent, many
threads, one memory), then
[round 26](#round-26-2026-12-08-feedback-that-changes-recall-f1) (feedback that changes recall, and
hook outcomes recorded without signals), then
[round 25](#round-25-2026-12-08-importance-ranks-again) (importance ranks again; relative dates,
newest marks and the advice weight for answer quality), then
[round 24](#round-24-2026-12-08-p1b-exit) (the P1b exit: P1 is done) and
[round 23](#round-23-2026-12-08-p1b-gaps-closed) (the P1b gaps closed);
[round 22](#round-22-2026-12-08-p1b-closeout) is the P1b closeout. Read it top down:

1. [Current decisions](#current-decisions): what holds now, in one place.
2. [Round 21](#round-21-2026-12-08-specs-in-line-with-p1b-as-built): the specs brought
   in line with P1b as built: where each of the builders' 30 `SPEC:` notes and the closeout's
   eight went, the `surprise` label scoring `w · s` (AM-ADR-83), the inflation gate against a
   typical reporter (AM-ADR-84), capture trust by connection (AM-ADR-85), `identity revert`
   undoing every later change (AM-ADR-86), forgetting a person in one final transaction
   (AM-ADR-87), the configuration file (AM-ADR-88), two optimisations deferred until measured
   (AM-ADR-89), the follow-ups for the code (F10 to F18) and the owner items (the reference
   runner, re-embedding after a model change).
3. [Round 20](#round-20-2026-12-08-p1a-closeout): the P1a closeout: four readers per store, the
   fusion reserve at 4 ms, one id grammar on the server (F1), login after a revoked device, a service
   admin key without `AGENT_MEMORY_SERVER_ID`, the upload, import and trash sweeps (F5, F6) and
   `tls rotate` refusing a second rotation within 24 hours.
4. [Round 19](#round-19-2026-12-08-specs-in-line-with-p1a-as-built): the specs brought in line
   with P1a as built: where each of the builders' 35 `SPEC:` notes, A11's notes and the earlier
   phases' notes went, one id grammar (AM-ADR-79), the extraction prompt profiles (AM-ADR-80), no
   `vector_wait_ms` (AM-ADR-81), a lexical candidate floor of 50 (AM-ADR-82), and the follow-ups for
   the code.
5. [Round 18](#round-18-2026-12-08-access-by-credential-only-and-recall-within-99-ms-from-a-sandbox):
   the owner's principle "the memory cares only what a credential may do to it" (no polkit check, no
   Secret Service, the owner admin key, the peer uid as hygiene; D5 and D7 resolved) and recall
   within 99 ms end to end from a sandbox (deadline-driven recall, the 32-token query cap, A1a-9)
   (RC-71, RC-72, AM-ADR-77, 78; the exact IDL change).
6. [Round 17](#round-17-2026-12-08-p1-implementation-plans): the implementation plans for P0, P1a
   and P1b ([p0](plans/p0.md), [p1a](plans/p1a.md), [p1b](plans/p1b.md)), the spec gaps they found (storage schema version 2 and port
   additions, scope moved between P1a and P1b, recall's episode generator) and eight owner decisions.
7. [Round 16](#round-16-2026-12-03-e2-longmemeval-through-the-engine): E2: LongMemEval-S through
   the engine (turn / session `recall_all@10` 0.821 / 0.881), the first fusion calibration and the
   new defaults, QA ready and waiting for the owner; P0 next.
8. [Round 15](#round-15-2026-12-03-e1-done-and-what-e1b-found): E1 done; frequent-only H16 at
   10k and 100k re-budgeted to 10 ms (AM-ADR-75), how the fusion weights are calibrated
   (AM-ADR-76), `mentions.current` kept, and E1b's read-path readings written into the specs.
9. [Round 14](#round-14-2026-12-02-what-e1a-found): the owner's documented `unsafe` for the
   runtime POPCNT scan (AM-ADR-74) and E1a's storage readings (link-hint triples, foreign-key
   indexes, triggers, port additions, `ops_log` BLOB, store ids, background commits).
10. [Round 13](#round-13-2026-12-02-spec-gaps-found-by-the-e0-build): the 17 spec gaps the E0
   build found, decided before E1 (same-instant supersession, rule targets as mention edges, link
   hints, the `store_scoped` IDL marker, AMP-JSON details, limits, the storage port additions).
11. [Round 12](#round-12-2026-12-02-eval-first-phase-order-owner-decision): the owner's eval-first
   build order: phases E0 (foundation and the bench, in progress), E1 (retrieval engine) and E2
   (LongMemEval through the engine) before the server, CLI and access layers (RC-70, AM-ADR-73).
12. [Round 11](#round-11-2026-12-02-real-1m-vector-figures-and-the-longmemeval-baseline): the
   measured 1M vector figures (centring required, codes in their own table with a cold-open budget),
   lexical search at 1M re-budgeted to 70 ms, and the LongMemEval baseline's two fixes (a floor for
   frequent terms, absent terms dropped) (RC-67 to RC-69, AM-ADR-70 to 72).
13. [Round 10](#round-10-2026-12-02-spikes-s-6-search-at-scale-and-s-8-libsql): spikes S-6 and
   S-8, which finish the storage and search design: centred binary codes with 32 candidates per
   result, frequent lexical terms kept for scoring, H16 at 1M re-budgeted, a pruning lexical engine
   as a later option, and libSQL not adopted (RC-65 and RC-66, AM-ADR-66 to 69).
14. [Round 9](#round-9-2026-12-02-spike-s-7-fleet-power-loss-write-concurrency-s-pg): spike S-7:
   power loss verified, durable commits off the CPU threads, honest fleet budgets, cheap migrations and the
   Postgres `schema_per_agent` conditions (RC-60 to RC-64, AM-ADR-61 to 65).
15. [Round 8](#round-8-2026-12-02-spike-s-5-linux-half): the Linux half of spike S-5: keystores,
   the token cache, the polkit password check and FIDO2 as the strong admin presence (RC-57 to
   RC-59, AM-ADR-58 to 60; the polkit check, the Secret Service and mandatory presence withdrawn in
   round 18).
16. [Round 7](#round-7-2026-12-02-fixture-findings): the 43 spec findings from writing the first
   evaluation fixtures (FX-01 to FX-43) and the LongMemEval gaps, all resolved (RC-53 to RC-56,
   AM-ADR-52 to 57).
17. [Round 6](#round-6-2026-12-02-httpjson-api-and-protocol-rules): the owner's HTTP/JSON API in
   place of gRPC, browser sessions, and the wire-protocol rules folded into the IDL (RC-51 and
   RC-52, AM-ADR-49 to 51).
18. [Round 5](#round-5-2026-12-02-spike-results): the results of spikes S-1, S-2 and S-3 and the
   decisions they closed (RC-47 to RC-50, AM-ADR-44 to 48).
19. [Round 4](#round-4-2026-12-02-owner-decisions): the owner's answers to OQ-1 to OQ-4 and the new
   direction for access, transports, lifecycle and storage, and OQ-5 (no signed builds) (RC-36 to RC-46,
   AM-ADR-35 to 43).
20. [Round 3](#round-3-2026-12-02-independent-review): the independent review of the round-2
   design (43 findings, R3-01 to R3-43) and how each was resolved. Where round 4 replaced a round-3
   resolution, the current decisions win.
21. [Round 2](#round-2-2026-12-02-owner-direction): the owner's new direction, the requirement
   changes and decisions it produced, and the findings and risks it introduced. Round-2 decisions
   amended in round 3 carry a "Round 3" note; round-4 amendments are listed in the decision index.
22. [History: first-round review](#history-first-round-review): the first review's ledger, kept
   intact as history. Where it and the current decisions differ, the current decisions win.

## Round 89 (2026-12-30): a memory is judged alone first

| Id | Decision |
| --- | --- |
| AM-ADR-181 | **The answer check reads each memory alone. If nothing answers, it reads those of the assistant's words once more with the request and the sentence before them, but only where the question is closer to both together than to the memory alone.** (Changes AM-ADR-161, which always read them along.) A long request hid the answer of 3 of 43 notes, and an unrelated one made the check less strict: 240 instead of 139 of 555 questions that memory can't answer got an answer. Now it is 173, with 397 instead of 401 of 462 known answers, and 39 instead of 38 of 48 of an agent's own fixes are found. Three limits set before the measurements are missed, and the version was chosen after seeing them ([all numbers](plans/v2.2-questions-about-the-past.md#when-the-surroundings-hide-the-answer)) |

Rejected: always alone (21 of 48 fixes), and a second reading of all memories with what was before them (246 of the 555). One reading only, of whichever text is closer, finds 2 of the 43 long notes less and is not better elsewhere.

## Round 88 (2026-12-30): what is left of a list, and what is told again

| Id | Decision |
| --- | --- |
| AM-ADR-179 | **News that takes one item from a list ends the list, and what is left of it goes on as a memory of its own, with only words of the old one** (`pipeline/partial/rest.rs`, `pipeline/shorten.rs`). The curator is asked about the item and about the rest, each by itself, since it seldom finds a whole list over for the sake of one item, and often ended all of it. The list as it was told stays as history. If the news is taken back or deleted, the list comes back, and to delete what is left for good is to delete the list. There is one rule for what is a list, and everything else is left as before, because a rest that reads wrong would be a memory that nobody told. On seven people of Memora 7 of 13 such lists are right (0 before). The test over a year was not run before the merge. ([rules, what is left alone, numbers](plans/v2.2-lists-that-change.md)) |
| AM-ADR-180 | **A fact told again after it had changed holds from that day on** (`pipeline/retold.rs`). It was merged into the old one at once and kept the first day, so what holds now looked like the oldest of three. Now memories with the same text are compared first and merged after. If something in between ended or disputes the old one, the new one stays with its own day. If nothing did, it is kept once, and a recall says when it was last told, `(again Nov 18)`. |

## Round 87 (2026-12-30): one space for a bank that two versions wrote to

| Id | Decision |
| --- | --- |
| AM-ADR-178 | **The server brings a bank with two embedding spaces of one model back to one, by itself.** A bank can have two: `v2.2.0-alpha.6` or a newer version began it with the new code centre, and an older one, which finds a space only by its exact name, began a second one after going back. No version searched both, and nothing said so. The vectors of both are the same model's and only the 1-bit codes differ, so no text is encoded again. A background round copies 128 vectors into the space with the older centre, with codes for it, and leaves out those of which that space has a later one. Recall searches the first space until all is copied, then both change places in one transaction, and the first is deleted in batches. **The space with the older centre stays, since every version finds it**: afterwards going back is safe for that bank, too. After each step a worker pauses 19 times as long as the step took (20 ms to 5 s), one bank at a time. The spaces themselves say what is left, so a restart goes on, and passes what is copied already eight batches at a time. A fault in it is reported and holds up no job. A bank with one space costs one look at its spaces in each round, and no write |

With 125,700 memories on four cores the move takes 138 seconds with two restarts, and 7 seconds of processor time. After the first 100 everything is found, the rest is deleting. Under constant use, three runs of each: recalls 51 ms p50 and 74 p95 during the move, 51 and 71 on `main` without it, saves 31 and 47 against 30 and 48. Without pauses recalls took 67 and saves 38. A page of a space's vectors is now found by the key of their codes: `memory_vectors` has no index by space and row, so each page had read and sorted the whole space (15 to 23 ms at that size, 0.3 to 1.7 now). An export of such a bank reads the same pages.

Found by the review and fixed on the way: a vector that was added while the first search read the code index could be missing from that index until the store closed.

Rejected: encoding the memories again, which needs the model and minutes for what a copy does. A second search in every recall, which each healthy bank would pay for. A count of the waiting memories in `status`: the protocol is frozen, and during the move everything is still found that was found before

## Round 86 (2026-12-30): what the user wants in every conversation

| Id | Decision |
| --- | --- |
| AM-ADR-177 | **`context` lists the standing wishes of the user, newest first, within 300 tokens, and the primer tells the agent to follow them.** ("Always answer in Spanish".) They are ordinary memories with the tag `standing-wish`, which learning sets with a read-out on the reading that it does anyway, and which an agent can give itself. **This relaxes the rule that nothing in the fenced text is followed:** this one section is, but never against the admin's rules, and nothing of trust `external` gets into it. A pasted text counts as said by the user, though: a message with a recognized quote tells no wish, and still 9 of 63 sentences of pasted texts became one if nothing said whose text it was (0 of 38 if something did). The newest holds, since learning often misses that one wish ends another, and so a wish that is told again gets the new day instead of being merged into the old memory. After a year of other facts real agents follow 90 of 92 wishes instead of 67, for a third fewer tokens; in a small memory nothing changes. On conversations that were scored once 57 of 60 wishes are listed, and 8 of 90 other sentences by mistake ([numbers](plans/v2.2-standing-wishes.md)) |

Rejected: a new kind of memory, since AMP v1 is frozen and every filter by kind would have to know it. A search for wishes at the start, since it needs a model and brings what is merely close. And the wishes at the end of each recall, which would be paid for again and again.

## Round 85 (2026-12-30): the closest memory is always named

| Id | Decision |
| --- | --- |
| AM-ADR-176 | **The answer to `remember` always names the most alike memory (at least 0.80), even if the comparison finds no relation.** (Relaxes AM-ADR-172, [numbers](plans/v2.2-ask-when-saving.md#the-closest-memory-is-always-named).) News told in passing looks unrelated to the verifier, so a small model never saw the old memory in half of the cases, and it ends nearly every outdated one that it sees and seldom one that still holds. On 100 sealed messages Haiku ends 71 instead of 59 of 80 outdated memories, and Sonnet 40 instead of 37 of 40, with about as many true ones ended. **As it first ran, Haiku ended 65, which misses the limit of 10 more:** one agent had stopped before it had saved anything, and its 17 messages were run again. That was decided after seeing the number. An ordinary save costs about 90 to 130 tokens more, and no more time. Another limit was missed as written: 2 instead of at most 1 more `replaces` or `forget` after ordinary messages, both right |

Rejected: a sentence in the primer that asks for full sentences about what no longer holds. It helped on talks that we had read, and not on new messages. Naming two or three memories each time finds the old one after 1 more of 71 saves, and after up to 3 more of 53 in a memory of three years, for about twice as many named memories

## Round 84 (2026-12-30): a fact ends only if both models can believe it

| Id | Decision |
| --- | --- |
| AM-ADR-175 | **What the verifier takes for the end of a memory ends it only if the curator gives that at least 10 %.** ([Cause and numbers](plans/v2.2-both-models-agree.md).) The verifier sees two sentences, and took "He gave up golf as well", said of the user's father, for the end of the user's own golf. This holds for what a conversation taught, in the background review too, and for saved facts with `check_saved_facts`. Where there is no curator or it fails, the verifier decides alone as before. In talks about likes 252 instead of 212 of 294 true facts stay. It missed the first rule set for it (47 instead of 51 of 97 outdated facts close on Memora, where 2 fewer were allowed), since that rule counted wrong endings as good ones, and passed the second one on new talks, where only one fact comes out differently |

Rejected: 93 instead of 90 % for what the curator ends alone. On our lists it saves 3 of 16 wrong endings and costs 7 of 265 right ones

## Round 83 (2026-12-30): what wasn't used for months is still known

| Id | Decision |
| --- | --- |
| AM-ADR-173 | **Every Recall searches all memories by meaning, those that weren't used for months, too.** (Ends the exception of H32 that kept `cold` memories out of that search unless `deep` or, since AM-ADR-160, `as_of` was given.) A fact that is told once is cold after 100 days or more, and after three years 3,900 of 5,094 current memories are. Only shared words found them, and that was the cause of 10 of the 20 questions whose answer a recall missed in the [test over years with real agents](plans/years-of-use.md#where-the-lost-answers-were-lost). How cold a memory is still counts in the ranking. If ended memories fill the shortlist of a search for what holds now, so that fewer than asked for are left, those without an end get a list of their own: the old values of something that changes every day are many. That costs a second search, and learning looks for neighbours in the same way; neither was measured, since it is rare. The code index held the cold ones before already and skipped them one by one, so the memory use doesn't change, and neither does the time once their vectors are in the page cache, also with a million memories of which 77 % are cold. With `known_at_revision` there is still no search by meaning. `deep` stays in the protocol and changes nothing |
| AM-ADR-174 | **A third of the memories that the answer check reads, two of six by default, are those closest to the question by meaning** (`verify/places.rs`; looked for [among the first 24 of the ranking](agent-memory-recall.md#38-what-the-answer-check-reads)). The others are the best of the rest, so no more is read. The ranking also counts shared words and recent use, which put six of the 20 answers at place 7 to 37. Round 73 had tried and rejected this, with as many new wrong answers as right ones, when the cold memories were not in that search. With them, in a second simulated life that was asked only after the limits were written, the right value is there for 371 of 386 known facts after three years instead of 358 (367 with AM-ADR-173 alone) |

A small model with the real tools has 83 and 82 of 90 known facts right on which the two versions differ, from 76 and 64, reads 1,006 instead of 1,769 tokens for each, and makes nothing up. In return an old value that was never ended comes back beside the right one more often (129 instead of 110 of 386), which misled that model in none of 35 cases, and 30 instead of 27 of 60 questions that nobody ever answered get something ([causes, limits, numbers](plans/v2.2-unused-memories.md)).

Rejected: the cold memories only when the first search finds no answer. It would search twice for each question that memory can't answer, and there is no time to win. More memories read by the answer check: [measured before](plans/v2.2-preferences.md), it answers more questions that memory can't answer.

## Round 82 (2026-12-30): a save names what it may replace

| Id | Decision |
| --- | --- |
| AM-ADR-172 | **The answer to `remember` names up to three similar memories that still hold, and the same text sent again with `replaces` ends one without saving anything twice.** The comparison in the background is seldom sure that a new rule ends an old one, and training it further cost more than it gained (Round 81). The agent knows. Nothing ends without its second call. With 50 messages a small model ends 19 of 20 outdated memories, from 10, a larger one 20, from 19 (no clear difference), and neither ended one that still holds because of the list. One goal was missed as written (at most 1 of 30 memories that hold may end, with the larger model 2 did), but `main` ends the same two, so it was merged after seeing the numbers. **This relaxes the rule that a save waits for no embedding:** the memory is durable as fast as before, but the answer takes 17 ms instead of 6, and up to half a second if the models are busy. The names are in the text of the answer and in a warning, so AMP v1 stays as it is ([numbers, limits](plans/v2.2-ask-when-saving.md)) |

Rejected: a list of what is merely alike, since that is something for nearly every note. And no save before the agent has answered: a save must not get lost.

## Round 81 (2026-12-30): the same words in another order

| Id | Decision |
| --- | --- |
| AM-ADR-171 | **Two memories don't count as the same in the background if one has all the words of the other in another order** (`reordered` in `pipeline/word_order.rs`). "Ada owes Ivar 40 euros" closed "Ivar owes Ada 40 euros", since a model of this size reads the order poorly. A part that only moved to the other end is still the same ("On Mondays we meet"). On two banks for this 38 of 40 true facts stay current (31 before, both verifiers together), as many repeated facts are recognized (12 of 16), and the 19 other halves of `consolidation_quality` give the same results. In return 3 of 8 rules about an order are ended by the opposite order, 6 before, and lists in another order ("tea and coffee", "coffee and tea") stay as two memories. `forget --purge` doesn't have the rule yet ([numbers](plans/v2.2-new-rules.md#names-that-change-places)). |

Rejected: a comparison trained further so that a new rule ends the old one by itself. It ends 19 of 20 fresh rules (10 before), but after a simulated year 203 of 279 answers are right instead of 214 ([results](plans/v2.2-new-rules.md)).

## Round 80 (2026-12-30): a permanent delete says what it leaves

| Id | Decision |
| --- | --- |
| AM-ADR-165 | **What a permanent delete leaves in the conversations is named.** Of 138 sentences that say the same in other words 42 stayed, and the answer said nothing of them, although for memories that only come close it did ([numbers](plans/v2.2-really-forget.md#what-stays-is-said)). Now the dry run quotes them with who said them, when and where, and how to delete one too. The answer of the delete itself gives only the places, since it becomes part of a conversation again. For the same reason a sentence in a captured answer, known by the source in front of it and by the same words in another place, is only a copy: it goes when the other one goes, is left out when it is captured after the delete, and is neither judged nor named. A test without models fails when the comparison of memories is trained again and deleting isn't measured. That had happened with AM-ADR-155, and cost 23 of 119 sentences |

Rejected: a new fit of the formula, and a rule for "the code is 5512 now". Both take more true sentences along, and a delete can't be undone, so what isn't certain is shown instead. Looking for each sentence that goes in the same words everywhere: a short one is part of others that mean something else. Leaving out what stays from every captured message: an assistant that repeats a true sentence would lose it.

## Round 79 (2026-12-30): the year of a day, and no hint of a forgotten person

| Id | Decision |
| --- | --- |
| AM-ADR-169 | **The days in the text of a recall all have their year, or none of them has.** (Amends AM-ADR-166.) None has it when everything that was found, memories and excerpts, is of the present year, also what the tokens had no room for. Before, each day was judged by itself, so `Jan 2:` stood beside `Mar 4, 2028:`, and Claude Haiku took it for a memory without a date in 4 of 4 runs of one question. Always giving the year costs 2 tokens for each memory, so fewer fit: a default recall has 57.5 instead of 58.2 % of what the answers of BEAM need, and 66.3 instead of 67.2 % on Memora. With this rule both stay as they were, and so do all counts of the [test over years](plans/years-of-use.md) after one and after three years. |
| AM-ADR-170 | **`NOT IN MEMORY` and `unmatched_terms` name the same words whether a person was forgotten or never known.** Hidden memories stay in the full-text index until they are erased, so a word that only they have counted as known, and the missing line told that there had been something. Now such a word is named as missing. A word is known if a memory that comes back or one that still waits for the index has it, or one of the newest 200 memories that have it isn't hidden (4 are read first, then 32, then 200). With 200 newer ones that are all hidden, a word is named though an older memory has it. The same holds with `as_of`. With `known_at_revision` it was so before. Only banks that have forgotten a person pay for it: in the memory of three years a recall takes 67 instead of 62 ms (p50) for a short question, 70 instead of 63 for one of 40 words and 89 instead of 67 for one of 2,000 bytes. |

## Round 78 (2026-12-30): which memory holds, when two answer

| Id | Decision |
| --- | --- |
| AM-ADR-168 | **When Recall finds two memories for one question, the last line of a recall says `Give both if both can be true or people disagree; else newest.`** It said `Say so, or ask` after `THESE DISAGREE`, and `Give them all, or ask which is meant` after `MORE THAN ONE ANSWER`, and so a small model left open which value holds although one was simply told later: the largest cause of lost answers in [the test over years](plans/years-of-use.md#where-the-lost-answers-were-lost). The check can't tell a changed value from things that add to each other: it calls about half of those (14 of 24 own examples) a disagreement. The reader can tell them apart. With words that put the newest first, a small model told older facts that still hold as if they were over, so "give both" stands first. If one of the two memories is marked untrusted, suspect or stale, the advice is `Say so, or ask.`: a page that was read later must not win by its day. On 130 questions after three years Claude Haiku answers 107 to 111 rightly, from 85 to 87 of 129, and Claude Sonnet 123, from 121 to 123. On own examples that were used once, Haiku has 114 to 117 of 172 right, from 76 to 79, and Sonnet 82 of 86, from 62 to 81, with as many or more right for each kind: things that add up, disputes, and newer memories that are vague, in jest or about an earlier time. Two of the four Haiku agents ignored the line there, and by one of two graders an older fact that still holds is told as over more often than our limit allows. BEAM, Memora and LongMemEval change by -0.4 to +0.5 points. The words of the line are advice and may change. Its start, the typed reply and what comes back are the same ([wordings, numbers, limits](plans/v2.2-the-newest-holds.md)). |

## Round 77 (2026-12-30): how to ask again when nothing answers

| Id | Decision |
| --- | --- |
| AM-ADR-167 | **When the answer check has read what is closest and none of it answers, the last line of a recall says `Ask once more in other words, with k: 60, max_tokens: 3000, look elsewhere, or say you don't know.`** The answer check also declines things that memory does know, and such a second recall isn't checked, so it shows them. Agents with the real tool mostly ask again on their own: of 60 declined facts Claude Sonnet found all with the line of before, and Claude Haiku 50 and 57 in two runs. Of the 13 that it missed it hadn't asked again for 12. With the new line Haiku finds 59 (one run) and gives an outdated value for the last one, Sonnet still finds 60, and for 84 questions that memory can't answer neither made up anything, also when the question is about another person or project or presupposes something false ([numbers](../crates/agent-memory-testkit/external-results/wrong-answers-and-agents/README.md#an-agent-that-can-ask-again)). **"In other words" matters:** without it Haiku nearly always sent the same question again, and three facts didn't come back in either of two runs. Haiku reads a seventh to a quarter more tokens for a question of this kind in a large memory, and Sonnet a fifth to a quarter fewer. The words were chosen with the same questions, so this is no blind result, and only Claude models were measured. The line stays as it was if there was nothing to read, or only something about a person who was deleted (so it gives no hint), for a call with `kinds` or `about` (ask without them), for one with `known_at_revision` (checked at any `k`), and when `max_tokens` has no room for the longer one. The typed reply is the same: `abstain`, and no memories. |

Rejected: a list of the closest memories in the first recall when nothing answers. In a large memory it has the answer for 8 of 28 declined facts with 200 tokens, 19 with 1,000 and 25 with 3,000, and every question without an answer would pay for it, while the second recall finds all 28 with Sonnet and 27 with Haiku. So the text never shows a memory as "maybe" next to `NO MEMORY ANSWERS THIS`, and no setting is needed. Also not taken: a further training of the answer check ([why](plans/v2.2-long-questions.md)).

## Round 76 (2026-12-30): the day of every memory, and a second recall

| Id | Decision |
| --- | --- |
| AM-ADR-166 | **In the text of a recall every memory has its day in front, in the shortest form that reads as a date, and an agent is told to ask once more when what came back is not enough.** `Nov 24:`, or `Nov 24, 2025:` if that is not the present year (also with `as_of`), is 2 to 4 tokens. It is `valid_from`. Before, an event had its day and the distance to today, a claim "since", and a fact, a preference or a lesson nothing (this replaces the relative dates of AM-ADR-92; `newest of N` stays). Excerpts have the short day and the number of the message (`e-… #7`), without the hint how to read on, so the same tokens hold about as many memories as before. Right answers did not change by that ([numbers](../crates/agent-memory-testkit/external-results/right-answers/README.md#since-then-the-day-in-the-text-and-a-second-recall)). What changes them is the second recall: an agent may ask once more **whenever the first one is not enough**, not only for lists and sums. With `k` 100 and 6,000 tokens (200 and 12,000 before) readers go from 76 to 88 % on LongMemEval, from 59 to 74 on BEAM (chats 1 to 10) and from 45 to 59 on Memora, level with a large recall for every question but for 2 to 3 points on LongMemEval. **The second recall isn't checked:** on 20 BEAM questions that memory can't answer the score was 76 instead of 82, one or two questions, so the MCP instructions say that nothing judges it, and that you don't know if none of it says the answer. Real agents then score 75 and 83 on all 40 such questions, readers of the small, checked recall 84 and 81. That is no clear difference (a loss of 10 points can't be excluded), so the second one gets no sign that nothing in it answers. **Agents that only had the real tool ask for more for nearly every question**, so the words decide what they pay. Of four wordings we took the one with the most right answers for its tokens: leave `k` out in the first call, then 60 and 3,000 tokens, and 100 and 6,000 only to count or add up. It gives as many right answers as `main` before for 30 to 40 % fewer tokens a question: 4,500 instead of 6,300 on BEAM and 13,100 instead of 21,400 on Memora, on questions that weren't used to choose the words (on those that were, less than half). With 3,000 tokens for sums too, a few more of those went wrong, which may be chance ([numbers](../crates/agent-memory-testkit/external-results/right-answers/README.md#with-the-real-tool-does-an-agent-ask-again-on-its-own)). The default stays at 20 memories and 1,000 tokens. |

Rejected: a larger default `k` (at 1,000 tokens the tokens bind, and nothing changes), a larger default `max_tokens` (each question pays for it, also those that are answered already), 200 memories and 12,000 tokens as the second step (no better, for half as many tokens again), a last line that counts what was left out (not tried, since agents ask again without it), and shorter refs (they are what `get`, `revise` and `forget` take).

## Round 75 (2026-12-30): many clients on one large memory

| Id | Decision |
| --- | --- |
| AM-ADR-163 | **Recalls that wait for a store go in the order they came, and a store has six connections, five for Recalls.** Before, any waiting call could take a free connection, and three ran at once. With 8 clients on 1M memories and 4 cores 24 of 95 answers go out unchecked, from 40, and p95 is 264 ms, from 344. The order and a cheaper search by meaning give the p95 and most of the checks, the connections the rest and a lower p50; with 5 and 6 clients they cost about 2 of 95 checks ([results](plans/v2.2-running-cost.md#many-clients-on-one-large-memory)). It replaces "three at once" in AM-ADR-136. The process keeps 128 connections at most, as before. |
| AM-ADR-164 | **What a server may cost is written down as goals**, for 1M memories and 1M messages on 4 cores ([table](plans/v2.2-running-cost.md#goals)). They were set after measuring, so they guard against getting slower and don't show that the numbers are good. 8 clients that never pause miss theirs on 4 cores, and probably need about one core each. |

Rejected: a longer default limit (it hides the full cores), going by who has to give up first (a stream of calls with a short `deadline_ms` would hold back all others), 5 or 8 connections, a larger page cache or file window, and one thread for each model (no clear gain).

## Round 74 (2026-12-30): what is over in an excerpt

| Id | Decision |
| --- | --- |
| AM-ADR-162 | **An excerpt of a conversation says which of its sentences are over.** Since AM-ADR-159 more excerpts come back, and with them facts whose memory was closed long ago. A sentence is over if a memory that quotes it from this message had ended by the recall's time and nothing with the same words holds then. It is put in brackets with the day and the memory that ended it: `[over since 2026-03-02, see m-…: I live in Graz.]`. Marking and leaving out keep the same outdated facts away (tried on 3 people of Memora); the mark tells more, since the newer memory is often not in the reply, and a question that only says "in March" can still be answered. It is done after the answer check: cutting before it changed answers in both directions. Only whole sentences in the same words count, so an assistant's paraphrase stays as it is. A memory of several sentences ends as a whole, and so does its quote, also where one of them would still hold; of the 78 marks in default recalls and those with 2,000 tokens on Memora, 1 comes from such a memory ([numbers](../crates/agent-memory-testkit/external-results/beam-and-memora/README.md#what-is-over-in-an-excerpt)). Changes interfaces §8.2 and §9 and recall §10 |

## Round 73 (2026-12-30): the past, and an agent's own fixes

| Id | Decision |
| --- | --- |
| AM-ADR-160 | **A question about an earlier time is searched and checked like one about today.** `as_of` turned vectors off, from a time when they held current memories only. Now only `known_at_revision` does. The search by meaning includes the cold tier, recent use doesn't rank, and the answer check reads the question and each memory with the month in front ("In March 2031: …"), since that a fact held then is known from the store and not from its words. A stored message gets the month in which it was said. 8 of 8 in a small test, from 2 ([causes, numbers, limits](plans/v2.2-questions-about-the-past.md)). Changes interfaces §3.2 and §8.2 |
| AM-ADR-161 | **What the assistant said is found and judged in its place.** "I raised it to 512 MB and it was gone" doesn't say what was gone. The request it replied to and the sentence before it are read from the stored conversation, for the aside key and for the answer check, and the text shows `(asked: "…")`. The memory keeps its own words, so nothing is written twice, and what is deleted from the conversation is gone here, too. Two memories of one exchange are parts of an answer, not two to choose from, unless they contradict each other. A new port method, `memories_heard_with`, finds what has to be embedded again when a message is erased or its speaker forgotten. What an agent repairs is learned by examples, as in AM-ADR-156 |

Rejected: keywords that say that a question is about the past (F-17), reading each memory together with the one it replaced when nothing else answers (2 more of 8 answers to "where was it before?", and 7 more wrong ones over three years), always reading the two closest memories by meaning (as many new wrong answers as right ones), and `repairs.txt` as said by a user, too (fewer of the users' quotes were recognized).

## Round 72 (2026-12-30): excerpts of conversations next to the answer

| Id | Decision |
| --- | --- |
| AM-ADR-159 | **What was said in conversations stays next to the answer, as related memories do.** When the answer check named the memories that answer, every excerpt of a conversation that didn't answer alone was thrown away, while related memories stayed (AM-ADR-134). For questions that need several conversations, those excerpts often hold the rest. They now follow under EVIDENCE when memory answers, and never when nothing does, so no question is answered that was declined before. The last line names only what answers, an excerpt with the number of its message. Excerpts get as many of the 10 best as fit into 30 % of the tokens that the answer leaves (3, and 20 %, before), also in recalls that nothing checked. They come before related memories, so they take some of the room of these. An excerpt that answers may take more than the share, and without it no related one is shown. What was said around it stands below it, if it has no excerpt of its own. If it is a question that was asked before (AM-ADR-158), the answer is the reply, or what the user said next: the last line names that too if the search found it, and otherwise it is only shown. A repeated question that got no answer is never returned as related. A checked recall for some kinds, or about something, gets only those that answer, since the search for messages doesn't know either ([numbers](../crates/agent-memory-testkit/external-results/beam-and-memora/README.md#excerpts-of-conversations-next-to-the-answer)). The check reads nothing more, so a recall costs the same time. Not solved: an excerpt of something that no longer holds can stand next to the new answer, with only its date to tell, and what the agent has just said or asked itself can fill the excerpts. |

Rejected: looking at 100 instead of 50 candidates for each way of searching, which brings 1 to 2 points and no more of the words that the answers need. A larger `k` by default, which changes nothing at 1,000 tokens, since the cut at a quarter of the best score comes first. Leaving sentences out of excerpts that repeat a memory or that a closed memory came from: fewer outdated facts at best for some, and more lost than won. Reading the best two or three memories as one text when none of them answers alone: in BEAM that looked good (15 of 32 declined known questions answered, and 1 of 9 unknown ones), but on the used-up blind sets 4 and 5 it answers 71 instead of 45 of 256 questions that memory can't answer, for 17 instead of 42 of 416 known ones declined. A stricter form fails on set 4 too (43 instead of 33 of 128, and 20 instead of 25 of 208).

## Round 71 (2026-12-30): a question is no answer to itself

| Id | Decision |
| --- | --- |
| AM-ADR-158 | **A stored message that only asks what the query asks is not read alone, but with what was said then.** The verifier took the question of last week for the answer to the same question, in 121 of 123 cases. A message with at most two new words is now put to the verifier as if it were a query: a question or the same search words ask, everything else tells. Its reply counts unless it hardly answers and fits "What does the assistant not know?". What the user wrote next counts, too, if a question doesn't lose support with it. For search words it always counts. If neither is left, the message is not read. No new model, no list of phrases ([rule, numbers, limits](plans/v2.2-asked-before.md)). Two prices: a known fact that is declined at first is now declined the second time, too, where it used to come back together with everything else. A fact told with a question mark ("The heating is on, yes?") can be taken for a question. |

Rejected: to leave out such messages with their replies (59 of 124 facts that only the reply had were lost), and training the verifier for it now (a new one needs new additions and a new blind set).

## Round 70 (2026-12-30): the verifier's word list

| Id | Decision |
| --- | --- |
| AM-ADR-157 | **We cut words with our own Unigram model where the library's is too large.** `tokenizers` kept the 250,000 pieces of the multilingual verifier in about 230 MiB. `embed/src/pieces.rs` implements the library's `Model` for them in about 13 MiB ([numbers](plans/v2.2-running-cost.md#a-server-with-the-answer-check-takes-less-memory)), so everything around it stays the library's. It takes only plain Unigram vocabularies, and any other goes to the library. Two tests compare every token with the library's own model. `serde`, which was in the lock already, is now a direct dependency of `agent-memory-embed`: no new crate. |

Rejected: a shorter word list, since that changes tokens and scores. Closing quiet agents after 2 minutes instead of 10: it saves at most 1.5 MiB each, and large memories would read their word counts again.

## Round 69 (2026-12-29): to-dos and likes

| Id | Decision |
| --- | --- |
| AM-ADR-156 | **What learning keeps is changed by examples, not by rules.** To-dos and likes that people mention in passing were mostly lost, because next to none of the labelled sentences was one. 685 new sentences in five languages teach the read-out "keep" to tell "I need to renew my passport" from "I need to go now", and a finding of an agent from general knowledge. Nothing else changed: no word lists, no new step, and reading a sentence costs the same. Each memory that is learned beyond that costs about 1.2 s of processor time in Memora, with the questions about older memories that it might end. It says yes from 42 % on, where the test conversations give as much small talk as before ([numbers](plans/v2.2-to-dos-and-likes.md)). A to-do is an ordinary fact, and ends when somebody says that it is done, like any fact that is no longer true. A kind of its own, with a state, would need a change of the frozen protocol. |

Rejected: a second read-out only for to-dos and likes. One is enough when it has examples, and two would have to agree about sentences that are both.

## Round 68 (2026-12-29): two people with the same kind of fact

The background called "Adaeze sits at desk 27" and "Ines sits at desk 21" a conflict, and did not close a value that had changed once when it changed again.

| Id | Decision |
| --- | --- |
| AM-ADR-155 | **The comparison is told which words both memories have.** One trained vector is added to the word vector of each token that is in both, in the background comparison alone. Together with new training pairs it keeps the same sentence about two people or things apart, without a rule about names ([numbers](plans/v2.2-wrong-links.md#the-same-facts-about-two-people)). The file of an addition starts with this vector, so older `relation_*.bin` files don't fit. What happens again and again is told apart from what changes. What each of two people says about themselves or wants done is meant not to count against the other. The price: a task that goes from one person to another is seen as a change less often (21 of 112 closed, from 25, and 39 from 51 with the English verifier). |

## Round 67 (2026-12-29): a conversation is read once

| Id | Decision |
| --- | --- |
| AM-ADR-154 | **A sentence is read in its place only if it may be a quote.** Reading each sentence alone tells whether to keep it. Reading it again after what came before told whether it is somebody else's text, and cost more than the first reading. A read-out on the first reading, of the sentence and its neighbours, now says where a quote may be, from a doubt of 5 % on. A doubtful sentence that is kept, or that a later kept one may lean on, is read in its place, with 6 before it, one after it, and what stands between it and the next doubtful one. If a quote may go on after that, so does the reading. What it says there still decides. "Quoted" was trained again, with the work of agents and with long quotes, and says yes from 40 % on: a quote that becomes the speaker's own fact does more harm than a lost fact. Tool calls (`[tool_use …]`) are left out of what every curator reads, as tool results always were ([numbers](plans/v2.2-capture-cost.md#read-once-unless-something-may-be-a-quote)). If a permanent delete takes away the beginning of a stored tool call, what is left of it counts as said when that conversation is read again. A new curator needs all of these read-outs. |

Rejected: one reading in place for everything ("keep" fitted on it agrees with today's in 86 % of the sentences), and to stay with the first reading alone (in the middle of a long quote it sees nothing).

## Round 66 (2026-12-29): the later of two facts

| Id | Decision |
| --- | --- |
| AM-ADR-153 | **Of two facts that disagree, the later one wins if the curator agrees.** "The server is in Oslo", later "The server is in Turin": neither says that something changed, so the verifier calls it a conflict and both stayed current. It says the same of two restarts with two causes, which both stay true, so the later one can't simply win. If the verifier is 90 % sure that two memories disagree, the older one closes when the curator finds it likelier than not (50 %) that it no longer holds. Each alone still needs 90 %. This needs both to come from the same person, or from nobody who is known; what another person said is only closed by one that is 90 % sure alone, as before. Trust, time order, events and long notes keep their rules. A fact that an agent saves is put to the curator too, with `check_saved_facts` off only if the verifier is sure that it disagrees with something: that can load the curator's model. In return 3 more of 80 disputes between two named sources ("the wiki says") lose a side. The rule first closed things that happen again ("I spent $5 on coffee this morning"), because no model had seen such pairs. No cutoff separates them from changes, so the verifier's addition and the curator's adapter were both trained on them, and on facts that change a second time: of 96 pairs of events 3 close, from 11 with the verifier trained alone ([cause and numbers](plans/v2.2-facts-that-change-again.md)). |

Rejected: the later one always wins if the verifier is 90 % sure and both are the same sentence with one other value. In the test over years it would have closed 129 of 242 pairs that are no new value of a fact, mostly things that both happened.

## Round 65 (2026-12-29): an agent on MCP deletes for good in two calls

Over MCP `memory_forget` was described as retracting only, and no agent there could delete something that a user wants gone.
It also never worked as its schema says: `refs` as a list was refused with "expected an object", so even a retraction failed.

| Id | Decision |
| --- | --- |
| AM-ADR-152 | **Over MCP the first call with `purge` only shows, and the second one deletes.** The first is a dry run. It shows every memory and sentence that would go, and a code. The code has 16 bits of a hash of each of them. The call that brings it back runs the dry run again and deletes only when everything that this one finds was shown. Otherwise it marks what is new and gives another code. The delete searches a third time. It can find a sentence more when a dry run had no time for every message, or when one was captured just before. The answer quotes that as "(not shown before)". To refuse then would leave a big or busy server unable to delete. Who said a sentence and where is left out of the hash, since talking about the delete says the same sentences again, and so does an answer of the tool that was captured. A memory that the caller named is known by its ref as well, one that background learning made only by its words, since learning goes on during that talk. What stays has another bullet and no mark. So nothing is stored between the calls, both MCP servers share the code (`agent-memory-cli/src/mcp_forget.rs`), and it survives a restart. The tool takes only the arguments of its schema, so none gets past the first call. AMP v1 stays as it is: `purge`, `dry_run` and the trust rule decide as for every other caller. The text of a dry run now also shows the memories themselves, all quotes in the answer stand in the memory fence (I-13), and a refusal says which memory it is about and why |

Rejected: a fixed word such as `confirm: true` (an agent can send it with the first call, and nobody has seen anything), a list of
pending deletes in the server (state that a restart loses, and stdio and HTTP would each need one), one hash over the whole
answer (it changes when the same sentence is said again, and with how much the models had time to read), and a permission of its
own for `purge` (who may retract may delete today, over every door).

## Round 64 (2026-12-29): the curator loads for a third of the price

| Id | Decision |
| --- | --- |
| AM-ADR-151 | **The curator loads only what it uses, when it uses it.** For an agent with two conversations a day, loading the model was more than half of all processor time ([numbers](plans/v2.2-running-cost.md#the-model-that-learns-loads-for-a-third-of-the-price)). The first 12 layers, which every conversation needs, are read when the model loads, a later one when a pass first needs it, the table for writing when something is written, and the rows of the word table each time. So the model's file stays open while the model is in memory: a replaced file is noticed at the next load, and a file that is changed in place while in use is not supported. The hash and the state after the fixed instructions are kept between loads and count as long as size, time of change and inode of the model's two files stay the same, as for the embedder. |

Rejected: collecting talks before one load (what was said would be known later, and a load now costs less than a short talk), keeping the model loaded (250 MB more for every server, all day), and a second file with the
packed weights (about 0.3 s less by estimate, for another 300 MB on disk that has to fit the processor).

## Round 63 (2026-12-29): keywords that meet a conflict

A query that is only keywords is settled by its words, without the verifier. "Porto office parking" gave the two closing times that disagree and nothing about parking.

| Id | Decision |
| --- | --- |
| AM-ADR-150 | **Keywords show the conflict that they are about, and hide no other memory.** Any known conflict among the memories that match the words used to be the whole reply. It is now `conflict` when no other memory has more of the words than its sides, and the other memories that match follow as related ones. Messages of conversations are left out next to a conflict, as for a question. The rank doesn't decide this, as it does for a question (AM-ADR-138): a memory can owe its place to its tags, and no verifier corrects that for keywords. |

Rejected: to show the conflict when the first memory in rank order is part of it, as for a question. With "staging server postgres", a memory that its tag had put first hid that two versions were saved.

## Round 62 (2026-12-29): a deleted fact is gone from its conversation too

`forget --purge` deleted the memory and left the conversation it came from. Recall then answered from that, and called it
`answerable`, and background learning could make the memory again
([cause, results and limits](plans/v2.2-really-forget.md)).

| Id | Decision |
| --- | --- |
| AM-ADR-149 | **A purge takes the fact out of what was said.** The sentences that say the same as a purged memory are replaced by `[…]` in the stored messages, and what background learning made of them is deleted, or only loses that sentence. The rest of the conversation stays. The same words are found without a model, other words by the embedder and the verifier together. As there is no way back, a model's word is not enough for everything: memories that somebody saved, memories that are another value for the same thing and memories that only come close stay and are named (this holds for memories, not for sentences in conversations), and every sentence that went in other words is quoted in the answer, so that it can be saved again if it was another fact. What another known person said stays too, in the same words as well, and is quoted: "I prefer tea" is a fact about each who says it (AM-ADR-145). For an hour, held in memory only, the fact is also taken out of what is captured, since the turn that asks to forget it arrives last ([ingestion §14.2](agent-memory-ingestion.md#142-what-was-said-about-a-deleted-memory)). |

Rejected: deleting the whole message or conversation (it takes other facts along), hiding the messages from Recall only (the
words stay on disk, and learning would need the same rule), a stored list of deleted facts to filter with (it would keep
what was to be forgotten), letting a retraction do the same (it can be taken back), the same words in any order ("Ben reports
to Ana"), and a second comparison with the sentences already found (4 of 138 more, for more wrong ones).

## Round 61 (2026-12-29): what a server costs while it runs

Agents live for years, most of them quiet, and some with a large memory that many ask at once. 300 quiet agents took one and a half cores, and on a million memories 4 clients
got 89 of 95 answers unchecked ([causes and numbers](plans/v2.2-running-cost.md)).

| Id | Decision |
| --- | --- |
| AM-ADR-146 | **Recall has 250 ms by default, not 80** (`recall.deadline_ms`, replaces the default of RC-72). A late answer that was checked is better than an unchecked one in time. Nothing waits for the deadline, so a server with a free core answers as fast as before, and the goal of 99 ms p95 at 10k and 100k memories stays. It is for calls without a `deadline_ms`: MCP sends 10,000 and the SDK 2,000. A call also waits longer for a verifier that is busy with others, up to 100 ms instead of 25, which matters for those too. |
| AM-ADR-147 | **Background threads don't ask quiet agents.** Each remembers when an agent's next job is due, and asks its store again only after a write to it. All writes go through the agent's lane, which counts them. When the registry's epoch changes (an agent is created, deleted, detached or attached), all are asked again. |
| AM-ADR-148 | **The lengths of all texts stay in memory**, one byte for each row of a full-text index, exact below 128 words and rounded down above. BM25 needs them for every row that matches, and FTS5 keeps them on thousands of pages. A row that changes while the store is open, also only in its status, is marked and read from the table from then on, so no reader with an older snapshot sees a wrong length. After a reindex that is every row, until the store is opened anew: slower, but right. Scores and order stay FTS5's to the last bit. It needs SQLite's update hook (a feature of `rusqlite`, no new crate). |

This changes AM-ADR-135 in one point: a thread that finds no part left repeats another's only when that takes twice as long as its size explains. Before, it did so at once. With that, and with each memory read by one thread, the verifier's pass takes 43 ms of processor time instead of 64.

Rejected: a separate time limit for the check (the vector search gave up too), fewer threads for each model while others run (no gain in the whole server), and more memory for the database file (no gain that repeats).

## Round 60 (2026-12-29): who said it

| Id | Decision |
| --- | --- |
| AM-ADR-145 | **A quoted memory has its speaker as `author`.** "I prefer tea" was kept without saying whose words they are, so nobody found it by name, and what Henrik said about himself closed what Marta had said about herself ([numbers](plans/v2.2-who-said-it.md)). The name that a host sends with a message now stays with it. When the curator keeps something of it, the speaker becomes a person in memory, if nothing else has that name. This changes AM-ADR-85 in one point: the capture of an agent connection still creates nobody, but what is learned from it may, as an `about` of the same agent may. The words are never rewritten. The embedder, the answer check, the comparison and the text that agents read get the name beside them. Two memories are compared with names only when two known people said them. For `context`, only somebody with an identity is another user whose facts stay out of the task section. Whoever is known by name alone, also a person that an agent named, no longer hides a note that mentions them: otherwise the notes about a colleague would disappear once they speak. The section about the user follows the same rule, so "I want Marta to review my changes" stays there. |

Rejected: writing "Marta prefers tea" (a small model would have to write it, and it makes things up), one form of the name for every reader (`Marta: …` lets the answer check answer 4 instead of 1 of 14 questions without an answer, and `[Speaker: Marta] …` misses a change in the comparison), and a person for everybody who ever sent a message (most say nothing worth keeping).

## Round 59 (2026-12-29): a guess from the length settles nothing

Without a question mark the verifier tells whether a query is a question or keywords, and keywords are settled by their words. When it had no time for that, a query of up to eight words
counted as keywords. So on a busy server "where does Marcos live" was `answerable` with any memory that shares two words with it, and `abstain` when only the name was in a memory.
With the real models, 8 clients at once and questions without their marks (1,224 that memory answers, 360 that it doesn't), Recall said `answerable` 211 times without a check and "no memory
matches" 26 times about a memory that was there. Both are 0 now, and as many answers as before are checked (601 before, 644 now, within what varies from run to run).

| Id | Decision |
| --- | --- |
| AM-ADR-144 | **What no verifier read stays open.** When the verifier can tell what a query asks for and didn't (no time, busy, not loaded, failed), Recall returns the closest memories unchecked and says why in `meta.degraded`, as for a question with its mark. Each query gets one try: the verifier isn't asked again in the same call, unless a mark inside the query already says that it is a question. A verifier that is unloaded when idle is loaded by such a query too. Servers without a verifier, or with one that can't tell, still go by marks and length. |

## Round 58 (2026-12-29): the text says whether memory answers

An agent that uses memory over MCP or the command line gets text. It had no word on what Recall found out: not that no memory answers, not that two disagree, not that nothing was
checked. An answer that is a lesson or a preference stood below all facts, also below those that were only related. Programs that read the typed reply had `answer_status` all along.

| Id | Decision |
| --- | --- |
| AM-ADR-143 | **A recall's text ends with its verdict.** One line under the fence names the memories that answer or disagree, or says that none answers, that they only match keywords, that nothing was checked, or that the budget had no room ([wording](agent-memory-interfaces.md#9-rendering-and-token-budgets)). It stands outside the fence because the server says it, not a memory, so it repeats the label of an untrusted, stale or suspect one. It takes the room of memories that are only related or not judged, never that of a judged answer. The typed reply has the same fields and words. As budgets don't depend on `render`, a tight `max_tokens` can hold one or a few related memories less there too (the line takes up to 40 tokens). |

Rejected: a section of its own for what answers (the sections tell a fact from a preference or an outdated note, and that would be lost), sections in the order of their best memory (the order is fixed so that readers can rely on it), and `answer_status=…` as a word (it doesn't say which memories).

## Round 57 (2026-12-29): a name in the question hides nothing

| Id | Decision |
| --- | --- |
| AM-ADR-142 | **Only `about` narrows a Recall.** When a question held exactly one known name, Recall looked only at memories that are linked to it or hold it. The small curator had saved "I", "She" and "user" as names, and a person speaks of themselves without any, so "How does the user want business letters?" missed "No exclamation marks in business letters, please". On our sets the narrowing earned nothing ([numbers](plans/v2.2-small-banks.md#a-name-in-the-question)). Names still start the graph search and bring their rules. |

Rejected: a list of words that are no names (it has no end, and "user" is a name that agents use themselves), and ignoring only names that no current memory is linked to (more code, and what agents save about "user" would still hide the rest).

## Round 56 (2026-12-29): a second reading before Recall answers

Recall answered 51 of 128 questions that memory has no answer to. More training of the small verifier only traded these for known answers. A deeper one that
reads the best memories again makes it 33 ([how, and what it costs](plans/v2.2-deep-verifier.md)). The adapter behind `recall.second_stage_check` came in between and is as accurate at
about seven times the extra time. Both stay until a server has tried the change.

| Id | Decision |
| --- | --- |
| AM-ADR-141 | **What is about to be returned is read twice.** The small verifier reads the candidates as before. A deeper one (`verifier-deep-v1`, 12 layers) then reads the best two of them again, if they have a support of at least 5 %, and its verdict replaces the first one. Messages and pairs of memories are only read again when no memory stays an answer: a message that repeats a memory must not take the place of one that contradicts it. So the cost doesn't grow with the memory. It has the embedder as its base and shares its word vectors and tokenizer, so there is no third vocabulary in memory. It is optional: without it, or when it is busy or the call has less than `recall.second_stage_budget_ms` left, the first verdict counts. It keeps still while `recall.second_stage_check` is on. In the background the small verifier goes on alone. |

Rejected: a deeper verifier for all candidates (up to six per recall, twice the time), and another cutoff for the small one (each wrong answer less costs a known one).

## Round 55 (2026-12-23): recall in a small memory

Agents with 5 to 30 memories got unrelated preferences first, `answerable` for everything, and nothing from `about`
([causes and numbers](plans/v2.2-small-banks.md)). On 33 held-out questions over small banks the right memory now comes first for 31, from 17.

| Id | Decision |
| --- | --- |
| AM-ADR-138 | **Only the question decides what comes first.** The graph starts from what the question, the call or the session names, never from the hits of the other searches, and its share in the fusion is as strong as that start. `R` (use and age) breaks near-ties only, like `I` (AM-ADR-91). A named subject admits memories that name it in their text. A known conflict replaces the answer only when the best memory is part of it. `recall.graph_waits_for_vector` has no use any more: it is ignored with a warning. |
| AM-ADR-139 | **`answerable` needs a check.** When no verifier read the memories, `answer_status` is left out and `meta.warnings` has `answer_unchecked`: with `verify_on_read = false`, when the verifier has no time or isn't ready, for `k` above 50, and for a query that asks nothing. `abstain`, `ambiguous` and `conflict` are unchanged. Clients of protocol v1 know four status words, so there is no fifth one: the field was always optional, and warnings may get new words ([§3.2](agent-memory-interfaces.md#32-response)). |
| AM-ADR-140 | **`about` reads what names the subject, linked or not.** Memories with the name or an alias as whole words join the linked ones. A name that no entity bears answers with those memories and without `entity`, where it was `not_found` (this replaces FX-24 for `about`). |

Rejected: a cutoff on scores that turns an unchecked recall into `abstain`. The closest memory to a question without an answer is about as close as the right one to another question.

## Round 54 (2026-12-23): no cross-encoder any more

The owner wants everything under Apache 2.0, without data for non-commercial use. After the verifiers ([results](plans/v2.2-open-checkers.md)) the
two cross-encoders of round 28 were the last models with such an origin, and every server with default settings downloaded and used them.

| Id | Decision |
| --- | --- |
| AM-ADR-137 | **Recall has no cross-encoder** (replaces AM-ADR-100, which the owner chose on 2026-12-09, and AM-ADR-106). Measured again on today's recall ([numbers](../crates/agent-memory-testkit/external-results/longmemeval/round54/README.md)), they add nothing on short memories (1,805 of 1,936 checks pass without one, 1,802 and 1,804 with) and nothing to a large recall. A default recall over whole chat messages holds all the evidence for 80.7 % of 419 questions without and 83.1 % with the fast one. That is not worth 10 ms per recall, 135 MB of memory, a 110 MB download and a licence question. The `Reranker` port, its loader, the settings `recall.rerank*` and the bench options go too. A configuration file that still has the settings loads with a warning. |

Not built: letting the verifier order the candidates. It does so as well as the fast cross-encoder, but it would have to read 20 memories instead of 6.

## Round 53 (2026-12-23): Recall on a busy server

When other programs keep every core busy, 95 % of Recalls without the answer check should take at most 50 ms. They took
57 ([numbers](plans/v2.2-results.md#after-v22-recall-on-a-busy-cpu)). A model pass was cut into pieces for several threads,
which met again after each piece, dozens of times a pass. When Linux paused one of them, the others waited until it
ran again, which is several milliseconds each time.

| Id | Decision |
| --- | --- |
| AM-ADR-135 | **No thread of a model pass waits for a paused one** (`agent-memory-embed/src/crew.rs`). A pass is a row of steps, and each step has parts that depend only on the step before. Threads take parts. One that finds no part left does an unfinished part again, and the first result counts, which is safe because both are the same to the last bit. So more threads never slow a pass down, and the query model gets one per core up to 4 by default, from 2 (`[embedding] query_threads`). Replaces the rayon pools of the embedder and the verifier. |
| AM-ADR-136 | **A Recall waits for its turn up to 1 s, or up to the call's own `deadline_ms`.** An agent's store runs three Recalls at once. With 8 clients on 1M memories the others were refused as `busy` after 100 ms, 5 or 6 of 95. Now none is ([results](../crates/agent-memory-testkit/external-results/v22-1m-clients/README.md)). Other reads still wait 100 ms. Since round 75 five run at once (AM-ADR-163). |

Rejected: waiting a little before doing a part again (no faster), longer time slices from the Linux scheduler (no
effect), and more than three Recalls at once for an agent, which only share the same cores.

## Round 52 (2026-12-23): an answer brings what is related

The 118-question sample was answered and graded again on main, with the verifier on
([results](../crates/agent-memory-testkit/external-results/longmemeval/round52/README.md)). A recall of 200 gives 113 and 115
right answers in two runs, as in December (114). A default recall (`k` = 20), which had not been measured, gave 69: it
returned at most 3 memories, and 47 of its 49 misses lacked evidence.

| Id | Decision |
| --- | --- |
| AM-ADR-134 | **The verifier decides whether recall answers, not how much it returns** ([interfaces §8.2](agent-memory-interfaces.md)). When it finds an answer, the memories that answer come first and the other candidates in scope follow in rank order, up to `k` and `max_tokens`. When it finds none, recall returns nothing, as before. An unclear name, background context and a match by label bring nothing extra, and if the answer doesn't fit `max_tokens`, neither does what is related. Amends AM-ADR-133, which left a recall of 50 or fewer at 3 memories. Default recall on the sample: 69 → 111 of 118. Older persona sets: 6 and 10 checks fixed, none broken, and as many absent questions answered as before. |

It costs tokens: a default recall now fills more of its `max_tokens` (1,000 unless the caller says otherwise). Rejected: a
cutoff on the verifier's scores for the related memories, since it scores an item of a count as low as an unrelated memory.

## Round 51 (2026-12-22): a large recall is for reading

Round 47's retrieval numbers were measured again on main after v2.1 and v2.2
([results](../crates/agent-memory-testkit/external-results/longmemeval/round51/README.md)). The ranking is as good as
before: 96.4 % of questions with all evidence in a 6k context, 99.5 % at 12k. But the step that v2.1 put after the
ranking picks the memories that answer the question, and with the verifier on (the default) it returned at most 3 of
the 200 asked for: 33.9 % at both sizes, and nothing for 84 of the 470 questions that have an answer. The benchmark
had always run without a verifier; it can now run with one (`--verifier`).

| Id | Decision |
| --- | --- |
| AM-ADR-133 | **A recall of more than 50 memories is material for a reader, not an answer** ([interfaces §8.2](agent-memory-interfaces.md)). It returns every candidate in rank order and does not run the verifier; `answerable` then only says that candidates were found. Memories stay narrowed to the entities in `about`; an ambiguous name still asks, and privacy filters are untouched. 50 is the size above which a recall already reads deeper (AM-ADR-131). A recall of 50 or fewer is unchanged. The MCP recall tools take `k`. LongMemEval-S with the verifier on: 33.9 → 96.4 % at 6k, 33.9 → 99.5 % at 12k. |

Rejected without a measurement: raising the number of memories the verifier may keep. It reads each pair of
question and memory alone, and a turn that holds one of five items to count does not answer the question alone.

## Round 49 (2026-12-12): a dated-event timeline for the reader (no gain)

Every dated mention in the user messages of the context ("on July 17th", "last Thursday", "two
weeks ago") was resolved to a calendar date and listed after the history, oldest first, with no
LLM (`tools/lme_timeline.py`). On the 118-question sample with Haiku 5.5 readers and a Sonnet
grader (the OpenAI account had no credits for the GPT-4o judge), it scored 109 against 109. In
repeat runs of the 10 questions that changed, it was 25 of 40 against 28. It reliably fixes one
question and reliably breaks two: the reader takes the list as the whole record, abstaining when
the answer is not on it and counting only listed items. Nothing ships
([results](../crates/agent-memory-testkit/external-results/longmemeval/round49/README.md)). No
code change, no decision.

## Round 48 (2026-12-12): the full LongMemEval QA with GPT readers

A paid run (owner's approval of 2026-12-12) over all 500 LongMemEval-S questions. The readers got the
round-47 shipped ranking packed densely at 12k, in the official reader template, and the official
GPT-4o judge (`gpt-4o-2024-08-06`, official templates) graded every answer
([results](../crates/agent-memory-testkit/external-results/longmemeval/round48/README.md)). No code
change, no decision.

| reader | correct | reference |
| --- | ---: | --- |
| gpt-5.4-mini, medium effort | 443 / 500 (88.6 %) | Mastra, gpt-5-mini: 94.9 % (gpt-5-mini is now retired at OpenAI) |
| gpt-4o-2024-08-06, official settings | 425 / 500 (85.0 %) | Mastra, gpt-4o: 84.2 %; ours in I2: 85.3 % |

Misses (gpt-5.4-mini / gpt-4o): multi-session 20 / 28, temporal 16 / 23, knowledge-update 12 / 8,
preference 3 / 9, assistant 4 / 5, user 2 / 2. Evidence is in the context for 99.5 % of the scored
questions, so the reader is what is left. Cost about $21.

### Open

- The reader is the gap: date arithmetic and over-abstention account for most of the gpt-5.4-mini
  misses. Computed dates in the session headers (`lme_rel_dates.py`) were tried with gpt-5.4-mini:
  447 / 500 against 443, with 17 fixed and 13 broken and temporal unchanged at 16 misses. That is
  noise, so nothing ships, as with Haiku in round 46. A stronger reader is what moves the score.

## Round 47 (2026-12-11): the evidence fits a 12k context

The owner's bar for retrieval is "not good, GREAT" (2026-12-11): every evidence turn in the reader's
context, at 6k to 12k tokens, without an LLM on the read path and without slowing recall. A study of
the misses over all 419 scored LongMemEval-S questions
([results](../crates/agent-memory-testkit/external-results/longmemeval/round47/README.md)) found
the biggest loss in the packing, not the ranking: each retrieved user turn was shown with the
assistant reply after it, and replies were about 87 % of the context. Of the 28 questions with an
evidence turn past rank 30, 11 count instances of a category the question names ("how many model
kits"), 7 name a relative date the ranking ignored, 4 hide the fact in passing, 3 are preferences, 2
order date ranges and 1 is a label error. No migration, no IDL change.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-131 | **A deep recall reads the vector list 200 deep** ([recall §3.1, §3.2](agent-memory-recall.md#32-fusion-and-multipliers)). A call of more than 50 memories gets min(`k`, 200) from V, out of the same 1,600 code candidates (so no more vector reads); its first 50 fuse as before, a hit past 50 that L and G did not find joins with its own share, and the whole list fuses a second time at 0.67 of `w_V` (`RecallTuning.vector_depth` 200, `vector_extra` 0.67). A call of 50 or fewer is unchanged. With the 50-deep lists a 200-memory call held only their union, about 83 memories. On LongMemEval-S with dense packing and the best cross-encoder: 12k 98.1 → 99.5 %, 6k 95.2 → 96.4 %, all evidence in the top 10 unchanged (87.4 %); with the fast one, the same 96.4 and 99.5 % (was 95.2 and 98.1 %). The 200-deep list put straight into the fusion reordered the top 10 (87.4 → 85.9 %) and cost 6k a point; it was replaced by the tail and second share. |
| AM-ADR-132 | **The time window ranks by default** ([recall §3.6](agent-memory-recall.md#36-optional-levers-from-the-improvement-cycles)): `TemporalTuning.window` 1.0, so a memory dated inside a window the question names ("four weeks ago", "last Saturday", "in May") gets up to twice its fused score before the cross-encoder; the ordering cue stays off. With the shipped fusion and the fast cross-encoder: 6k 96.2 → 96.4 %, 12k 99.3 → 99.5 %, temporal 6k 95.3 → 96.1 %; the top 10 does not lose (85.4 → 85.9 %). |

The bench packs the reader context densely (`tools/lme_i1_pack.py` spec `D3c:CAP`): every retrieved
user turn alone, grouped under one block per session in date order, the top 3 with their reply (the
top 10 when the question asks what the assistant said), a turn that does not fit skipped and the next
one tried, as `recall` itself packs memory lines (recall §10). The same ranking packed this way goes
from 86.6 to 95.2 % at 6k and from 92.6 to 98.1 % at 12k. `tools/test_lme_dense.py` checks it on a
synthetic question. The bench report now prints the run's own `k` and `max_tokens`.

### Tried and dropped

The 200-deep vector list inside the fusion (above). In the offline prototype (Python over the
spike's embeddings, reproducing round 46's ranking exactly): a pseudo-relevance feedback query and a
fast-100 → best-30 cascade, nothing once the deep list and the window were in; sentence keys (one
vector per sentence, a memory scored by its best one) took vector-only all evidence @10 from 72.1 to
83.1 % but the final 12k context only from 99.5 to 99.8 % and 6k not at all, at about 2.4 vectors per
memory. They wait for a run with aside keys on, which cover part of the same ground.

### Open

- Reader check (Sonnet 5.5, Haiku grader, the 118-question sample): the shipped ranking packed densely
  scores **114 of 118 at 12k (96.6 %)**, the best so far (round 46's rounds packing: 113; Haiku: 107),
  and 109 at 6k (110 with the fast cross-encoder). Of the 4 left at 12k one is a label error; the two
  answers it breaks against round 46 over-count with a turn from another user's filler session that
  the fuller context now holds, which for a real user would be right. 12k is the budget to use.
- Still missing at 12k: 2 multi-session questions (evidence ranked 126 and 166). At 6k: 15, mostly
  counts across sessions whose instances do not share the question's category word.
- Recall at 1M with `k = 200` ([r47-1m-budgets](../crates/agent-memory-testkit/external-results/r47-1m-budgets/README.md)):
  a 12k or 30k call costs about 10 ms more than the default at p50 and stays under 100 ms p95 with
  the fast cross-encoder (85-89 ms over two runs; the default call: 74-85 ms).

## Round 46 (2026-12-11): a bigger reader budget

Toward the owner's QA target, now "well past 90 %" (2026-12-11), with free metrics only
([results](../crates/agent-memory-testkit/external-results/longmemeval/round46/README.md)). No
migration, no IDL change (the limits are checked in the core).

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-130 | **`recall` accepts `max_tokens` up to 32,000 and `k` up to 200** (were 8,000 and 100; defaults unchanged). On LongMemEval-S with the best cross-encoder, every evidence turn ranks within the top 100 for 98.1 % of the questions but fits a 12k context for 92.6 %; 20k gives 95.2 % and 30k (4 sessions plus rounds) 96.9 % (multi-session 86.0 → 93.4, temporal 90.6 → 96.1). A host whose reader has the room asks for it. [Interfaces §8.2](agent-memory-interfaces.md#82-recall) |

### Tried and dropped

Question facets: an aggregate's topic ("how many …" without the question words) and each option of a
choice ("…, A or B?") searched again on the lexical generator and fused, optionally with each session's
best memory first. All evidence in the top 20: 93.1 % without, 91.9 % with (multi-session 88.4 → 84.3);
with the session reordering 78.5 %. Nothing shipped.

### Open

- Reader run (owner chose Haiku sub-agents on a fixed 118-question sample, 2026-12-11): 90.7 % at 12k,
  91.5 % at 30k (Haiku grader with the official templates; 4 fixed, 3 broke). Past 12k the budget no
  longer moves the score at Haiku. 6 of the 10 misses at 30k are counting across sessions with the
  evidence in context, 2 are date arithmetic. Next: a deduplicated per-topic list for aggregate questions
  and computed dates in the packed headers (`tools/lme_i4_pack.py` rel/marks), measured on the same sample.
- Same sample, same grader (2026-12-11): relative dates plus a counting note gave Haiku 106/118 (no
  gain); Sonnet 5.5 on the same 12k contexts scored 113/118 (95.8 %), fixing 6 of Haiku's 11 misses and
  breaking none. The reader model, not retrieval or packing, now decides; 3 of the 5 left are date
  arithmetic.

## Round 45 (2026-12-10): P2 C7c, the two open 1M gates

The two gates round 44 left open, closed in code on the same shared VM
([results](../crates/agent-memory-testkit/external-results/p2-c7c/README.md); provisional, D2).
Migration 0009 (store schema 9); no IDL change.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-129 | **The code index loads from a contiguous snapshot file, kept exact by a change log.** When a store closes or checkpoints, each space of at least 50,000 codes is copied in rid order (again once a code in the file was deleted, so a forgotten memory's code leaves it at the next close, or once the changes pass 2 % of its rows) to `codes-<space>.snap` beside the store file, with the `memory_codes_log` sequence number `S` and a BLAKE3 hash; `store_meta` records `S` and the hash in the transaction that prunes the log up to `S`. Only spaces with a snapshot log their code updates and deletions (migration 0009's triggers). A load uses the file when its `S` and hash are the ones in the reader's snapshot, rereads the logged rows and the rows above the file's top rid, and merges them in rid order; more changes than a quarter of the rows, a logged top row (its rid may be reused below the top), a missing, foreign or damaged file read the table instead. The table stays the authority; the file goes with the content (`secure_cleanup`, purge). The resident index keeps no rid-to-slot hash map (rids arrive sorted: a binary search). |

### Measured (1M memories; four runs)

| gate | budget | round 44 | round 45 |
| --- | ---: | ---: | ---: |
| `recall` full p95 | ≤ 100 ms | 83-135 | 74-83: pass |
| cold code index | ≤ 1 s | 0.67-1.55 s | 0.18-0.27 s (table: 0.97-1.34 s): pass |
| other five gates | | pass | pass |

Full recall needed no engine change: round 44's bench ran the "warm" recalls right after dropping
the store from the page cache for the cold-index step, so every rerank read its vectors from disk.
The bench now reads the store's files once first. Ranking candidates from the codes alone to read
fewer vectors was tried and dropped (recall@50 about 0.86).

### What changed

| Where | Change |
| --- | --- |
| SQLite | migration `0009_code_snapshots`; new `code_snapshot.rs`; `ReadTxn::scan_codes` reads the snapshot or scans the table without copying rows; `close` and `checkpoint` write snapshots, `secure_cleanup` and purge remove them |
| Core | `CodeIndex::load` builds from `scan_codes`; the index drops its hash map; the rerank reads its vectors in rid order |
| Bench | `scale` closes the store before the cold step, measures it from the table and from the snapshot, and warms the store before the recall runs |
| Docs | storage §10.3 (snapshots, the 1M results) and the DDL; plan p2 status |
| Tests | `code_snapshot.rs` (exact after updates, deletions, new codes, a reused top rid, a foreign or damaged file, secure cleanup; no file for a small space); fleet and plan tests at schema 9 |

### Open

- The reference runner (D2) can confirm both numbers; the code path no longer depends on its disk.
- A store that never closes or checkpoints keeps its log growing; past a quarter of the rows the load
  reads the table, and the next close or checkpoint writes a new file.
- A deleted memory's 48-byte sign code stays in the file until the next close or checkpoint (or
  `secure_cleanup`, which removes the files).

## Round 44 (2026-12-10): P2 C7b, one million memories

C7 of the [plan](plans/p2.md) (A2-5), its second half: the pinned 1M fixture built with real
embeddings and the engine measured on it
([results](../crates/agent-memory-testkit/external-results/p2-c7b/README.md); provisional, shared
VM, D2). Migration 0008 (store schema 8); no IDL change.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-128 | **Reads that touch a busy entity or a common word cost what their limit costs, not what the store holds.** (1) `rules()` orders in the core, so SQLite uses `mem_rules` instead of walking `memories` (100 ms per recall at 1M). (2) H8/H9 at now over the current statuses walk `mentions_recent` / `mentions_salient` from `current = 1` in the read's own order (migration 0008 adds the tie breaks `memory_rid DESC, role`), stop after `limit` rows that pass the filter, add the rows the filter admits outside `current` (a `valid_to` still ahead, through `mem_valid_to`; the caller's staged rows, through `mem_staged`), and count the fan exactly when no node filled its limit, else from the index, as storage §7.4 allowed since round 15; other reads keep the exact join. (3) On a reader, document counts of at least 5,000 are cached per store (file and `store_id`) for at most 60 s, while the index's rows have moved by at most 2 % of the count. (4) The vector rerank checks the filter on memory rows best first, a chunk at a time. |

### Measured (1M memories, 100k entities, 1.2M mentions; five runs after the fixes)

| gate | budget | before | after |
| --- | ---: | ---: | ---: |
| recall@50, sentences / questions | ≥ 0.95 | 0.977 / 0.969 | same |
| H16 mixed p95 | ≤ 70 ms | 60.6 | 33-35 |
| H16 frequent-only p95 | ≤ 25 ms | 37.5 | 12-15 |
| `recall` lexical + graph p95 | ≤ 80 ms | 237 | 38-43 |
| `recall` full p95 | ≤ 100 ms | 359 | 83-135: open |
| cold code index | ≤ 1 s | 1.38 s | 0.67-1.55 s: open |

### What changed

| Where | Change |
| --- | --- |
| SQLite | migration `0008_mention_order`; new `mentions.rs` (the indexed and exact H8/H9 shapes); `rules()` sorts after the read; `term_docs` caches large counts |
| Core | `rerank` filters best first in chunks; `RecallTrace` gains `spot_us` and `walk_us` |
| Bench | `scale` prints each recall's time per step; corpus manifest pins `wiki/c1m.f32` (optional in `verify`) |
| Docs | storage §7.4 notes, the DDL comment, §10.3 and the H8/H9 rows; plan p2 status |
| Tests | conformance `mentions_indexed_shape_matches_exact` (both backends); plan tests for the rules read, the fan counts, the staged and still-valid reads and the ordered mention reads; fleet and plan tests at schema 8 |

### Open

- Full `recall` at 1M: the rerank reads 1,600 stored vectors (25-50 ms of random reads here). The
  f16 rerank copy (plan C7) or a smaller candidate count for recall, measured on the reference
  runner.
- The cold code index: disk-bound on the VM; to judge on the reference runner's NVMe.
- `--deep` (cold entries) at 1M was not measured.

## Round 43 (2026-12-10): P2 C8, TPM device keys through agent-memory-keys

C8 of the [plan](plans/p2.md) (A2-7): the Linux TPM row of
[access §6.2](agent-memory-access.md#62-device-keys), built as spike S-5 measured it. No migration,
no IDL change (`KeyProtection.TPM` existed).

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-127 | **TPM keys live behind a helper binary, chosen when it works**: the new `agent-memory-keys` binary (tss-esapi 7.7.0 behind its feature `tpm`, so the workspace builds without `libtss2`) creates a non-exportable ECDSA P-256 key (fixedTPM, fixedParent, sensitiveDataOrigin, userWithAuth, sign) under an owner storage primary re-derived with `CreatePrimary` from a fixed template on every call (no persistent handle to provision; spike S-5: about 1 ms more than a persistent SRK), signs stdin and flushes everything. The key file is format version 2 of the keystore file (`AMKEY\x02`: template, wrapped public and private, the public point, SHA-256), with the file key's `0600` checks. The platform crate gains one `Signer` (file key or TPM key) used for every proof: it reads the point itself, spawns the helper to sign, and verifies each signature against the point. The CLI creates a TPM key when the helper (next to the CLI, or `AGENT_MEMORY_KEYS`) answers `probe` (the same `CreatePrimary` that `create` needs) on `/dev/tpmrm0` (or `AGENT_MEMORY_TPM_TCTI`) and takes the key, else the file key; `AGENT_MEMORY_KEYSTORE=file` or `tpm` chooses, and `tpm` fails rather than fall back. A probe that takes over 5 s counts as no TPM, and a create or signature over 15 s fails: a TCTI that never answers does not hang the CLI. The helper flushes every object on error paths too (a direct TCTI has no resource manager). Its `duplicate` check reports a refusal only when `Duplicate` fails and the TPM reports the loaded key fixedTPM and fixedParent. Enrollment reports protection `tpm`, which `whoami` shows. Admin keys stay file keys. **Measured on swtpm**: a fresh-process signature through the helper 10.8-11.4 / 13.7-16.0 ms p50 / p95 (two runs, the VM busy embedding); hardware latency stays open (D3) |

### What changed

| Where | Change |
| --- | --- |
| Helper | `apps/agent-memory-keys` (`probe`, `create`, `sign`, `public`, `duplicate`); budget note for `tss-esapi` in the workspace manifest |
| Platform | `signer.rs`: the version-2 key file, `Signer`, `TpmKey`, `create_tpm`, `tpm_available`, `load` of either kind; `KeyError::Helper` |
| CLI | device keys are `Signer`s; `keys::create_key` picks the keystore; enrollment sends the key's protection |
| Docs | access §6.2 (the TPM row as built, the version-2 file), plan p2 status |
| Tests | `agent-memory-keys/tests/swtpm.rs` (feature `tpm`, skipped without `swtpm`: create, sign through the CLI's `Signer` and verify, `0600`/`0700`, never replaces a key, `Duplicate` refused, the blob fails on a second swtpm, a damaged blob refused); platform format tests (round trip, every flip and truncation caught, the file keystore refuses version 2, `load` tells the kinds apart); CLI keystore choice; the engineering closure tests (the light CLI links neither `tss-esapi` nor `tss-esapi-sys` nor the helper; the helper's `regex` stays out of every shipped closure) |

### Open

- TPM latency on hardware (D3), and whether a persistent SRK is worth provisioning there.
- A negative control for the export check (a key with a duplication policy that does export)
  needs a policy session; the check relies on the TPM-reported attributes instead.
- The CLI's own end-to-end enrollment with a TPM key runs only where the helper and a TPM meet;
  the swtpm test drives the same `Signer` the CLI uses.
- Packaging: the helper must be built with `--features tpm` on a machine with `libtss2-dev` and
  installed next to `agent-memory`.

## Round 42 (2026-12-10): P2 C7a, lexical indexing leaves the acknowledgement

The first part of C7 ([plan](plans/p2.md), decision D1): the 100-agent write capacity left open in
round 24. Migration 0007 (store schema 7) adds `memory_lex_pending` and rewrites the three
`memory_fts` triggers. [Results](../crates/agent-memory-testkit/external-results/p2-c7a/README.md).

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-126 | **New memories queue for the lexical index; recall scores the queue in the core**: inserting a memory no longer writes `memory_fts` in its own commit (one FTS5 segment per acknowledgement) but a row in `memory_lex_pending`; each pipeline round, paused or not, first indexes up to 256 queued memories, oldest first, in one statement and its own short lane operation (`WriteTxn::index_pending`), as they are then (a retired one leaves the queue unindexed); a round that indexed counts as work, so draining loops until the queue is empty. An update or delete of a queued memory leaves `memory_fts` alone. The lexical generator reads up to 1,000 queued memories that pass the read's filter (`ReadTxn::lexical_pending`, newest first), adds those holding a query term to each term's document count (so a word only a queued memory has is not `unmatched`), and scores them with FTS5's formula over the statistics the index will have once it holds them (the frequent-term threshold and the core's scores of indexed hits use the same statistics): a queued memory scores as it will once indexed (tested equal; the statistics count only the queued rows the read may see, so a queue holding rules or filtered rows shifts them slightly). Beyond 1,000 queued, the older ones are found by vector and graph until their round. `rebuild_derived` empties the queue. The memory backend indexes on write and queues nothing. **Measured (provisional, shared VM)**: 100 agents 2,747-3,007 to 3,421-3,602 acks/s, one agent 4,006-4,221 to 5,013-5,115; a full queue costs lexical search about 1 ms. The 10,000 acks/s target stays open for the reference runner (D2) |

### What changed

| Where | Change |
| --- | --- |
| Core | `read/lexical.rs` scores queued memories (`Pending`, `PENDING_SCAN` 1,000); `pipeline::run_round` indexes the queue before the pause check and claiming (`LEX_BATCH` 256); `ReadTxn::lexical_pending`, `WriteTxn::index_pending` (defaults for backends that index on write) |
| SQLite | migration `0007_lexical_pending`; `lexical::index_pending`, `Reads::lexical_pending`; `rebuild_derived` clears the queue |
| Docs | storage §10.3 (the queue), plan p2 status |
| Tests | `c7_lexical_queue` (both backends: queued memories found first by a word only they hold, the same order once indexed, equal scores queued and indexed, a memory retracted while queued never indexed; a paused agent's queue still drains; a drain empties a queue longer than one round's batch); conformance lexical cases run the round's batch; fleet and plan tests at schema 7 |

### Open

- 100 agents at 10,000 acks/s: about 2.8x short on this VM; the rest is the memory row's indexes,
  events, ops log, jobs and one `fsync` per single-writer commit. Measure on the reference runner.
- The pool's periodic sweep wakes agents with ready jobs, not those with only a queue: a queue
  left without jobs (a direct store write) drains at the agent's next write, import or first round
  after a start.
- Details (`detail_fts`) and episode messages (`episode_fts`) still index on write; capture-heavy
  hosts may want the same queue for `episode_fts`.
- C7b (the 1M fixture and its gates) is next.

## Round 41 (2026-12-10): P2 C6b, entity merges

The second half of C6 ([plan](plans/p2.md)): merges of
[ingestion §11](agent-memory-ingestion.md#11-entity-resolution), `entity merge` and the new
`entity unmerge` ([interfaces §8.15](agent-memory-interfaces.md#815-identity-and-review)), and the
A2-4 precision gate. Migration 0006 (store schema 6) adds the `nodes_merged` index (members of a survivor) and `nodes_merged_key` (a merged node's name).

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-125 | **Merges follow at read, undo from lineage**: a merge sets `merged_into` on the duplicate and re-points what was merged into it, so merges stay one level deep; no edge, mention or alias row is rewritten (as ingestion §11 asked). Storage answers for merges: names, aliases, `n-` refs and identities of a merged node resolve to its survivor; `edges`, `mentions_of`, `spans_of` and `query`'s entity filters gather the survivor's merged nodes through the new index, and edges and `mentions_in` name survivors; `nodes` and a memory's claim rids stay as written. `entity merge {from, into, reason}` (admin): both resolve to distinct unmerged nodes, not the agent itself; kinds agree or one is `concept` (which then takes the other's kind); two nodes that each hold identities and share none are refused (`conflict`), counting the identities of the nodes already merged into either; an `entity_merged` event records the survivor, the reason and who merged. **`entity unmerge {entity, reason}`** (new, admin) undoes the merge of the duplicate named by its `n-` ref from store meta `merged_ref:<ref>` (restoring a `concept` survivor's kind), unless a later merge changed it (`conflict`). A write of a merged node's name (`put_nodes`) lands on the survivor. The daily `consolidate_entities` (sleep cycle, 500 nodes per cycle, once a day per store) merges pairs of one kind, not people or agents, within shingle Jaccard 0.82 that identities do not tell apart, the newer node into the older. **Precision gate**: on a hand-written set of 40 name variants and 40 hard near-misses, the fuzzy rule's precision is 0.972 (recall 0.875; the one false positive is `Search_Indexer` / `Search_Index`); the test fails under 0.95 |

### What changed

| Where | Change |
| --- | --- |
| Core | `write/merges.rs` (`merge`, `mergeable`, `merge_handle`, `unmerge_handle`, `consolidate`); the sleep cycle runs `consolidate` before replay; `ReadTxn::merged_into`, `WriteTxn::merge_node`, `unmerge_node`; `nodes_of_kinds(only, except, ...)` |
| Stores | SQLite `merges.rs` (group, survivors, merge, unmerge), the reads above, migration `0006_node_merges`; memory: merges in `kv` `node_merged:<rid>` with the same reads |
| IDL | `EntityUnmerge` (`entity unmerge`); generated code and CLI tables |
| Docs | ingestion §11 merges as built; interfaces §8.1 table and §8.15 `entity merge`, `entity unmerge` |
| Tests | `c6_entities` (both backends: merge of two people, names, refs, mentions and edges follow, `about` works, review drops the pair, no second merge, unmerge restores both and cannot repeat, different identities refused, an agent may not merge; the daily pass merges a service brought within reach by an alias and leaves people alone; the precision gate on `tests/data/name_variants.json`); fleet and plan tests at schema 6 |

### Open

- Name-embedding cosine (≥ 0.88) as a second merge condition, and the `MERGED_INTO` claim.
- The precision set is hand-written (a regression gate, not an external benchmark).
- A failed daily pass is dropped silently (no logger in the core); a pair that cannot merge is
  skipped so the pass moves on.
- Recall's entity focus and `about` show the survivor; the merged node's own name appears only
  through its memories' text.

## Round 40 (2026-12-10): P2 C6a, near names and review

The first half of C6 ([plan](plans/p2.md)): step 3 of entity resolution
([ingestion §11](agent-memory-ingestion.md#11-entity-resolution)) and the `review` operation
([interfaces §8.15](agent-memory-interfaces.md#815-identity-and-review)). No migration: the trigram
index `node_names` has existed since schema 1.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-124 | **Fuzzy resolution and `review`**: after an exact miss the link stage reads up to 50 trigram candidates and takes the best node whose name or alias key is within shingle Jaccard 0.82 of the name's key, whose kind agrees with the wanted one (or either is `concept`), never a `person`, an `agent` or the self node, and never when the wanted kind is `person` or `agent`; keys under 6 characters match exactly only, and two keys whose digit runs differ never match (version-numbered names are the classic false positive). The spelling becomes the node's alias (a name over 128 characters, longer than an alias may be, is not fuzzed); only an explicit hint, not a predicate's implied kind, upgrades a matched `concept`. `review` (admin, store-scoped) lists the proposed rules on its first page, then the pairs of `person` or `agent` nodes of one kind within 0.82 that identities do not tell apart (both hold identities and share none), searched by each node's name and aliases, each pair once, scanning 200 nodes per page with a cursor (`total` only on the last page). Storage gains `nodes_fuzzy` (kinds filtered in the query, so other kinds never crowd out the 50 candidates; the self node and merged nodes left out) and `nodes_of_kinds` |

### What changed

| Where | Change |
| --- | --- |
| Core | `text::fuzzy` (shingles, `name_similarity`, `node_similarity`); the link stage's `Resolver::fuzzy`; `read/review.rs`; `Review` routed; `ReadTxn::nodes_fuzzy`, `nodes_of_kinds` |
| Stores | SQLite: an FTS5 trigram query over `node_names` (each shingle a phrase, OR'd, bm25 order, merged nodes left out); memory: a scan by shared shingles |
| Docs | ingestion §11 as built; interfaces §8.15 `review` as built |
| Tests | `c6_entities` (both backends: a near spelling resolves to the node and becomes its alias, different numbers, short keys and disagreeing kinds do not; people are never fuzzed, `review` lists the near pair, different identities remove it, an agent may not review); `text::fuzzy` unit test |

### Open

- C6b: done in [round 41](#round-41-2026-12-10-p2-c6b-entity-merges).
- The extraction worker's entity `match` and `about` read paths resolve exactly; only the link
  stage fuzzes.

## Round 39 (2026-12-10): P2 C5b, replay

The second half of C5 ([plan](plans/p2.md)): the sleep cycle's `replay` job of
[ingestion §12](agent-memory-ingestion.md#12-maintenance-and-sleep-cycles) and
[model §5](agent-memory-model.md#5-consolidation-sleep). No model call, no migration, no new job kind:
like the decay sweep, replay runs in the sleep cycle's slot (kind 6 stays reserved).

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-123 | **Replay**: each sleep cycle (before the reflection check) takes the top `model.replay_batch` (20; 0 = off) memories by `S × recency` (recency halves weekly) among the current, linked memories recorded in the last 30 days (at most the newest 1,000): consolidated, salience above 0, not a rule, a reflection or an outcome event, not replayed before, with at least one later memory. Each is compared with the memories recorded after it: an outcome event of the same trajectory (else, when either has none, the same session) is linked `FOLLOWED_BY` (at most 4; F1: no signal, the agent judges), and an outcome arriving after the replay is linked back to the replayed memories of its run by the next cycle (store meta `replay_outcomes`); a later memory with the same claim from another session `SUPPORTS` it and it gains support (reflections and outcome events are not witnesses); a later current value of the same single-valued predicate with another object (left current because trust or `supersede_extracted` kept it) `CONTRADICTS` it, with one surprise signal and a re-appraisal for the later memory; later memories within cosine 0.85 of its vector in the engine's space are `RELATED` (at most 8, weighted by the cosine). A pair already linked either way is left alone. Replay adds no use event (model §6.1). Replayed rids are kept in store meta `replayed` until they are 30 days old, so each memory is replayed once; a failed replay never fails the cycle |

### What changed

| Where | Change |
| --- | --- |
| Core | `pipeline/replay.rs` (`step`, `score`, `Replay`); `pipeline::decay::replay_agent`, called by `sleep_cycle` before the reflection check; `EngineConfig.replay_batch` |
| Server | `model.replay_batch` (0-200, applied) |
| Docs | ingestion §12 as built; model §5 as built; architecture §12 sample |
| Tests | `c5_replay` (both backends, a word-hash embedder: a late outcome of the trajectory is `FOLLOWED_BY` with no signal, the same claim from another session `SUPPORTS` with support + 1, a near restatement is `RELATED`, an unrelated memory is not linked, a second cycle links only an outcome of the run that arrived since (not one of another trajectory); a zero batch turns replay off and the sleep cycle runs it); `extraction` (with `supersede_extracted` off, replay links the newer place of residence `CONTRADICTS` the older) |

### Open

- The link stage's own `RELATED` links (model §5: cosine ≥ 0.85 at link time) are still not built;
  replay adds them only for the memories it replays.
- Replay's `S × recency` picks one batch per cycle; on a store busier than 20 salient memories per
  cycle, the less salient ones age out of the 30-day window unreplayed (by design: replay is
  prioritized).
- A failed replay is dropped silently, like the reflection check: the core has no logger yet.

## Round 38 (2026-12-10): P2 C5a, reflection

The first half of C5 ([plan](plans/p2.md)): reflection as the agent's own prompt and as a
background job ([ingestion §8](agent-memory-ingestion.md#8-reflection-synthesis)). Replay is C5b.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-121 | **`reflect` prompt mode** ([interfaces §8.5](agent-memory-interfaces.md#85-reflect)): `reflect` with nothing to record returns up to 8 of the session's memories (else the trajectory's, else the last day's), most salient first, that nothing cites as evidence yet (no outbound `EXEMPLIFIES`), and the agent's own lessons and reflections left out, and the two questions. A read: no write budget (the rate limit skips a `reflect` that records nothing), no idempotency record |
| AM-ADR-122 | **Background reflection and V18**: with extraction jobs on, the sleep cycle queues one `reflect` job (kind 7, `r:*`) once the summed salience of consolidated, unreflected memories recorded after the store's reflection watermark passes `model.reflection_threshold` (5.0, now applied); the claim moves the watermark to the newest memory it takes, so nothing is reflected on twice and an empty answer is not repeated; a failed check never fails the sleep cycle. The worker gets `reflection/1` (up to 30 memories as local ids, 20 lessons; the new prompt and JSON Schema, also served by `schema`). V18 keeps at most 5 insights, each citing two or more of the job's current (not retired) memories, none personal or external, none repeating one memory; they are `agent` memories with origin `reflection`, `DERIVED_FROM` their evidence, which `EXEMPLIFIES` them and so leaves the next reflection's input |

### What changed

| Where | Change |
| --- | --- |
| Core | `write/reflect.rs` prompt mode; `ingest/reflection.rs` (candidates, the threshold, input, V18, apply); `JobKind::Reflect` (7, already allowed by the jobs table); `extract claim --kinds reflect`; `EngineConfig.reflection_threshold`; the sleep cycle's reflection check; `REFLECTION_1_SCHEMA` |
| Extract | `REFLECTION_1_SYSTEM`; the worker also claims `reflect` jobs |
| Server | `model.reflection_threshold` applied |
| Tests | `reflect` (prompt mode: session memories, reflected ones drop out); `c5_reflection` (both backends: threshold, claim, V18 rejections of one-memory and invented evidence, links, origin and trust, no second job once reflected; an empty reflection is not repeated, new memories queue a new one) |

### Open

- C5b: replay ([round 39](#round-39-2026-12-10-p2-c5b-replay)).
- V18's one-memory-with-an-objective-outcome case, and `core_candidate`/`facet` (P3b).

## Round 37 (2026-12-10): dogfooding, the recall log, the scoreboard and replay

The owner wants the team's agents on agent-memory every day, with a number that says how well
recall serves them. Paid judge runs have no budget, so everything here is offline: a log the
server writes, a scoreboard computed from it, and a replay of real Claude Code conversations.
[Runbook §7](runbooks/dogfood.md#7-daily-dogfooding-with-claude-code-and-the-scoreboard-round-37).

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-119 | **The dogfood log**: `[dogfood] log = true` makes the server append one JSON line to `<data root>/dogfood.jsonl` (0600) per `recall` (query, returned refs, marked count, degraded, server time), `feedback` (verdict, refs, query, scope), `reflect` (helped, misled, irrelevant), `remember` (text, written refs) that answers with an agent store, and one `prompt` line per message a person typed in a hook-captured turn (injected summaries left out). Off by default. It holds query and prompt text because it is the owner's record of their own server; `[dogfood] text = false` keeps content-term hashes (blake3, 8 bytes) instead, which every number of the report still works from. A write failure costs the line, never the call |
| AM-ADR-120 | **The scoreboard and the replay**: `agent-memoryd dogfood report` scores a log with no model: hit rate (returned something, not marked not relevant, not learned after), misses (empty, or a `remember` within 30 minutes covering half of the query's terms), helpful and not-relevant marks (credited to the latest recall within an hour that returned the memory, per agent), re-asks (a prompt repeating one of an earlier session: content-term Jaccard ≥ 0.5 with ≥ 3 shared terms), recall latency p50/p95/p99 (nearest rank). `dogfood replay --transcripts <dir>` replays every person prompt of Claude Code transcripts, oldest first on a virtual clock, through a fresh engine on the memory backend (recall with the prompt, then remember it, then settle) and writes the same log, so the report adds re-ask recall@k. The ground truth is lexical: a regression check, not a quality claim |

### What changed

| Where | Change |
| --- | --- |
| Server | `dogfood/` (`Log`, `report`, `replay`, `cli`); `Gateway::with_dogfood` times and logs the four operations around the whole call; the hook capture logs typed prompts; `[dogfood] log`, `text` (applied); `agent-memoryd dogfood report` and `dogfood replay` |
| Tools | `tools/dogfood/claude-extract.py`: the built-in worker's `command` extractor through `claude -p --bare --json-schema` with the server user's Claude Code login (no API key); exit 75 retries. Not yet run against a signed-in Claude Code |
| Docs | runbook §7 (supervisor units for macOS and Linux, hooks, the agent's instructions, the report, the replay); architecture §12 sample and the server-and-CLI settings table |
| Tests | report counting (hits, misses, marks, windows, agents, failed calls, bad lines); re-asks across sessions and replay recall@k; a redacted log scores the same and is 0600; the gateway logs remember, recall and feedback and not admin calls; replay of transcripts finds a re-ask lexically; transcript prompt filtering |

### Open

- Where the always-on server runs (the owner's machine, or a host for cloud sessions) is the
  owner's choice; then a week of use and the first scoreboard.
- Live Claude Code sessions recall only when the agent decides to. If the hit rate is good but
  recalls are rare, a `UserPromptSubmit` hook that recalls for the agent is the next step.
- The replay does not load the cross-encoders yet.

## Round 36 (2026-12-10): P2 C4c, the built-in worker reads workspace documents

The last part of C4: `source read` and the server's own worker read `file:` and `repo:`
documents without a host, so an agent's repository docs become memory with no external worker.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-117 | **The workspace port and its one path validator** ([ingestion §9.1](agent-memory-ingestion.md#91-two-ways-to-read)): `[workspace] roots` names directories; `repo:<dir name>/<path>` and `file:///<path>` resolve under them only, after `..` (also percent-encoded) is refused and links are resolved; directories, files over 4 MiB and non-UTF-8 text are refused, and two roots with one name are a start error. Nothing else in the server reads workspace files for documents |
| AM-ADR-118 | **`source read` without a manifest, and the worker's fetch**: for a workspace URI with no `content_hash` and no `chunks`, the server hashes the file and registers Markdown sections by heading slug (`#top` before the first heading; other files only `#`). Their jobs have kind 16 `project_workspace` (migration 0005, store schema 5): the built-in worker claims only those (`extract claim --kinds workspace`), so a host's `projection` jobs stay with the host's worker, and a worker asking for `projection` gets both. The worker verifies each section's hash (a changed file or a gone section fails the job for good; a read error is retried), sends the model at most 24 KiB with the new `projection/1` prompt and JSON Schema (also served by `schema`), and submits the whole verified text |

### What changed

| Where | Change |
| --- | --- |
| Storage | Migration `0005_project_workspace` (store schema 5): the jobs table rebuilt with kind 16 allowed |
| Core | `workspace.rs` (`Workspace`, `Roots`, `sections`, `hash`); `Engine::with_workspace`; `source read` fills the manifest; job kind `ProjectWorkspace`; `ingest/schema.rs` `PROJECTION_1_SCHEMA`; the rule-key helpers move to `write/source_rules.rs` so the core builds without the `extraction` feature again |
| Extract | `PROJECTION_1_SYSTEM`; `Worker.workspace`, the projection fetch and hash check |
| Server | `[workspace] roots` (validated at start); the built-in worker gets the workspace; the settings table lists `[worker]` as applied (since C1) |
| Tests | core unit tests (sections with clashing slugs, fences and long headings; path escapes, encoded `..`, links, duplicate roots); `c4c_workspace` (both backends: a `repo:` Markdown document registered and projected by the worker with a `system` quote and the whole-document memory; a file changed after the read fails its jobs; `..` refused) |

### Open

- C5: reflection (round 38) and replay. Projection input still lacks the agent's purpose, goals and known
  entities, and `importance` is ignored.

## Round 35 (2026-12-10): P2 C4b, rules from documents and changed documents

The rest of [ingestion §9](agent-memory-ingestion.md#9-document-projections) except the built-in
worker's workspace fetch: a document an admin asserts as `admin` yields rules per its rule policy,
only from a verbatim quote of hash-verified text, and the host tells every store that read a
document when it changed.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-114 | **Rules from documents** ([ingestion §9.4](agent-memory-ingestion.md#94-trust-rules-and-the-verbatim-quote-check)): a projection's `rules` (`{text, polarity, target, applies_to?, quote, anchor?}`) are kept only from a source with authority `admin` and policy `propose` (status `proposed`) or `adopt` (active, trust `admin`), only for the job's anchor, and only when the quote (12 bytes to 4 KiB) is inside chunk text whose blake3 is the registered hash. The rule is `on_match`, origin `projection`, anchored to the chunk, `created_by` `source:<s-ref>`, keyed `src:<uri 16>#<anchor 8>:<quote 12>` over the quote normalized (case, whitespace, trailing punctuation). A rule the chunk already holds (same key, or same text and polarity) is kept, and a suggestion turns active when the policy is now `adopt`; a key an admin retracted stays retracted. A re-read retracts (reason `deprecated`) only the chunk's rules it no longer yields, and only when the text was verified, differs from the text the rule was read from, and the payload listed `rules`. A removed section ends its rules, suggestions included; lowering the policy to `ignore` (or the authority below `admin`) ends every rule of the source; raising it re-queues the sections and `#` without a text change. The registry indexes a projection's quoted keys before the write |
| AM-ADR-115 | **`source changed` fans out** ([interfaces §8.13](agent-memory-interfaces.md#813-sources-document-projections)): an admin call applies the `source read` diff in every active store that holds the URI, each in its own lane, one `AgentResult` per store (`reread` or `marked`) and the total `stale_memories`. With `reread: true` the stores take the new version and queue `project` jobs; without it only the stale marks and ended sections change: the source keeps its last read hash with state `changed`, new and changed chunks keep state `changed`, and the next `source read` projects them. Event `source_stale` per store. The scan over active stores stands in for the registry's `source_index` until it is measured |
| AM-ADR-116 | **`rule confirm` and `rule add --source`**: `rule confirm <ref>` (admin) turns a `proposed` rule active (event `rule_changed` `confirmed`; anything else is a conflict). `rule add --source uri#anchor` registers the source like `remember --source` (asserter trust `admin`) and anchors the rule; `rule apply` across agents still refuses a source |

### What changed

| Where | Change |
| --- | --- |
| Core | `ingest/projection_rules.rs` (V17 for rules, keys, apply and retraction); the projection input carries `rule_policy` and the chunk's current rules; `write/source_read.rs` shares `manifest` and `apply_manifest` (a chunk in state `changed` counts as changed again); `write/source_changed.rs` (`SourceChanged`); `rules::confirm` (`RuleConfirm`); `rule add` takes `rule.source`; the registry's `rule_index` learns the keys a projection adds or retracts |
| Tests | `c4b_rules` (both backends: adopt and propose, confirm and a second confirm's conflict; a `system` source, policy `ignore` and an unverified quote yield nothing; a raised policy re-queues once; idempotent re-read and retraction of a gone quote; the rule lifecycle (adopt after propose, a quote without its full stop, no retraction without `rules`, an admin's retraction sticks, a lowered policy and a removed section end rules); `rule add --source`; `source changed` with and without `reread` across two stores) |

### Open

- The built-in worker reading `repo:` and `file:` URIs through the path-validated workspace port
  (C4c, done in round 36).
- A registry `source_index` for `source changed` when a fleet's store count makes the scan show.
- The projection input still lacks the agent's purpose, goals and known entities; `importance` is
  ignored; no `projection/1` JSON Schema behind `schema` yet.

## Round 34 (2026-12-10): P2 C4a2, documents read for the agent

The assisted path of [ingestion §9](agent-memory-ingestion.md#9-document-projections): the host
registers what a document holds, section by section, and a worker reads the changed sections for
the agent. agent-memory keeps hashes, never the text.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-111 | **`source read` and `project` jobs** ([ingestion §9.2](agent-memory-ingestion.md#92-registration-and-diff)): an admin call on one agent's store upserts the source (asserted authority and rule policy, `asserted_by` = the credential) and its entity, diffs the manifest (at most 2,000 chunks, anchors normalised with `#`, `#` itself reserved for the whole document) against `source_chunks`: new and changed anchors queue a `project` job (kind 13, target `p:<source rid><anchor>`), a changed one marks its current memories `stale`, a removed one ends them (`valid_to = now`, `stale`) and keeps its chunk row as `removed`; a first read also queues `#`. Event `source_read` |
| AM-ADR-112 | **`projection/1` through the worker protocol, with V17** ([ingestion §9.4](agent-memory-ingestion.md#94-trust-rules-and-the-verbatim-quote-check)): `extract claim` hands projection jobs only to a worker that asks for `kinds: ["projection"]`; the submit carries the chunk text, never stored. Memories must name the job's anchor (at most 8 per section, plus the document memory on `#`), kinds fact, event, lesson or preference; they are written with origin `projection`, the anchor and the chunk hash, a `source` mention, trust `agent`, or `system` only when their `quote` is a substring of text whose blake3 matches the registered hash and the source is `system` or `admin`. An unverified quote keeps the memory at `agent` and is reported. `supersedes` resolves only the claim's local ids (`cN`, stored with the lease), within the writer's trust, and ends the old memory. `rules` are rejected until C4b |
| AM-ADR-113 | **A `source` export record** (completes AM-ADR-110): each source with its authority, policy, state, reads and manifest, after the nodes; import keeps a source it holds unless the policy overwrites |

### What changed

| Where | Change |
| --- | --- |
| Storage | No migration (schema v1 has `source_chunks`). Ports `source_chunks`, `put_source_chunks`; `ExportTable::Source`; memory backend `srcch:` kv entries (cleared by a purge with the other source keys) |
| Core | Recall ranks a stale memory at 0.7 (`rank::row_factor`, also after the cross-encoder) and renders it under STALE (already); `write/source_read.rs` (`SourceRead`); `ingest/projection.rs` (job input, V17, apply); `extract claim`/`submit` route `project` jobs; the `Sources` export section and `source` record; `JobKind::Project` |
| Server | JSON export codec for `source` records |
| Tests | `c4_projection` (both backends: first read queues sections and `#`, admin only; trust caps, rejected quote, stray anchor and rules; whole-document memory; a changed manifest marks stale and ends removed sections; re-reading supersedes through `c1`; export round trip with authority and manifest) |

### Open

- C4b: rules from documents (`propose`, `adopt` with the quote and hash check, rule keys from the
  quote), `source changed` across stores (`source_index`), `rule add --source`, the built-in
  worker reading `repo:` and `file:` URIs through the workspace port.
- The projection input lacks the agent's purpose, goals and known entities; `importance` is
  ignored; no `projection/1` JSON Schema behind `schema` yet.

## Round 33 (2026-12-09): P2 C4a1, reading a document consciously

The first part of P2's C4 ([plan](plans/p2.md)): the conscious path of
[ingestion §9.1](agent-memory-ingestion.md#91-two-ways-to-read). The agent reads a document with
its own tools and remembers each takeaway with `--source <uri>#<section>`; agent-memory keeps the
reference and the anchors, never the text.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-109 | **The conscious reading path** ([interfaces §8.13](agent-memory-interfaces.md#813-sources-document-projections)): `remember --source {uri, anchor?, hash?, version?}` finds the source by URI or registers it with authority `none`, rule policy `ignore` and a `document` entity (`file` for `file:` and `repo:` URIs) of its own, named after the URI's last path segment (a taken name gets the disambiguator `src:<blake3(uri), 12 hex>`; an entity that only shares the name is never reused); anchors are stored with a leading `#` (`deploy` is `#deploy`); every call counts a read; the memory keeps `source_rid`, `source_anchor` (default `#`, the whole document) and `source_hash`, and gets a `source` mention of the entity. `list --source X` takes a URI, `s-` ref or the entity's name, `--anchor` an exact anchor (only with `--source`); `group_by source` groups by URI; `about <document>` fills its sources section (one header per source, its memories by anchor; not repeated under facts or episodes); `forget --source X` retracts or purges the anchored memories within the writer's trust (pulled forward from C4b). The CLI shorthand is `--source <uri>#<anchor>`, `--source-hash`, `--source-version` |
| AM-ADR-110 | **Anchors travel inside the memory record** ([storage §3.6](agent-memory-storage.md#36-sources-and-anchors)): an exported memory carries `source: {id, node, uri, kind, version, anchor, hash}`, and import recreates a missing source from it (authority `none`, one read). A record of its own for sources (authority, policy, chunk manifest) comes with `source read` in C4a2, when a source can hold more than its memories say |

### What changed

| Where | Change |
| --- | --- |
| Storage | No migration (schema v1 has `sources` and `memories.source_*`). Ports `source_by_uri`, `sources`, `source_by_ref`, `sources_of_node`, `put_source` (upsert by URI) on both backends (memory: `src:`, `srcuri:`, `srcseq` kv entries); memory rows read their anchor (`Memory.source`); query filters `source`, `anchor`. The SQLite vector reads moved to `read_vectors.rs` (file ratchet) |
| Core | `model/source.rs`; `write/sources.rs` (check, register, resolve, import); intake anchors memories (also `revise --replacement.source`); `list`, `forget`, `about` (`read/about_sources.rs`); the wire `Memory.source` is filled |
| Server | The JSON export writes and reads a memory's `source` object (only when set) |
| CLI | `--source <uri>#<anchor>`, `--source-hash`, `--source-version` on `remember` (`source_flag.rs`) |
| Tests | `c4_sources` (both backends: registration, reads and anchors on the wire; list by URI, ref and name, anchor, group by source, refusals; `about <document>`; `forget --source`; export round trip memory to SQLite and back); CLI and JSON codec unit tests |

### Open

- C4a2: `source read` (manifest, diff, `project` jobs), `projection/1` and V17, trust caps and the
  quote check, a source export record. C4b: `source changed`, stale marks, re-reading that
  supersedes within the given refs, `rule add --source`.
- The primer (1,016 of 1,024 bytes) still lacks the line about remembering a document's takeaways
  (round 30); it needs a shorter wording of another line first.
- `list --anchor` matches exactly; sub-sections (`#deploy/canary` under `#deploy`) may want a
  prefix match once hosts send section paths.

## Round 32 (2026-12-09): P2 C3, epochs and quarantine

P2's C3 ([plan](plans/p2.md)): a lesson learned with one model or stack may not hold for the next,
so a bump quarantines the older lessons until they prove themselves again.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-108 | **Epochs as specified** ([recall §12](agent-memory-recall.md#12-epochs-and-quarantine)): `epoch bump {label, stack?}` (admin) makes every `active` or `probation` lesson of an older epoch `suspect` (only those whose `stack` starts with `stack`, when given), in one transaction; rules, facts, events, observations, preferences and core memory records are untouched, and core memories whose lesson became suspect are named in the `epoch_bumped` event (`review`). The current epoch is the `epoch` meta value (exported); every write and extraction stamps it. A suspect lesson returns to `active` in the current epoch on one full-weight helpful rating (feedback, `reflect --helped`, a `used` ref of a successful trajectory) or on `revise restore`; a harmful rating or a 0.25-weight one keeps it suspect and still updates its utility. The `epochs` table stays unused: each bump's label and stack live in its event |

### What changed

| Where | Change |
| --- | --- |
| Storage | `MemoryChange.epoch` (re-stamp) on both backends; no migration. The memory backend's `claim` moved to `jobs.rs` (file ratchet) |
| Core | `write/epochs.rs` (`EpochBump`, `current`); intake and extraction stamp the epoch; `write/utility.rs` rates suspect lessons and restores them; `revise restore` takes suspect lessons; recall applies the status factor `S` again after the cross-encoder (`rated::status`), which otherwise gave a suspect, probation or staged memory back its full score |
| Tests | `c3_epochs` (both backends: only older lessons in the stack become suspect, later writes carry the new epoch, admin only; the 0.7 rank and SUSPECT section; harm keeps suspect, 0.25 is not proof, full help and restore re-stamp; suspect still ranks lower after the cross-encoder) |

### Open

- Agentic Org bumps an agent's epoch when its model or provider changes (P3a adapter).
- The counterfactual auditor (P4) is the other way out of quarantine.

## Round 31 (2026-12-09): the best cross-encoder reads 30 deep; aside keys

Free retrieval work toward the owner's 90 % LongMemEval QA target
([results](../crates/agent-memory-testkit/external-results/longmemeval/round31/README.md)). The
recall top 50 holds every evidence turn for 95 % of questions, so what the reader misses is mostly
ordering and depth; the rest are facts said in passing.

| Id | Decision |
| --- | --- |
| AM-ADR-106 | **The best cross-encoder reorders 30 candidates** (`recall.rerank_best_top`, 30; the fast one keeps `recall.rerank_top`, 20; `recall.rerank_best_budget_ms` 400 to 500 for the deeper list). Every evidence turn in an 11.8k-token reader context: 88.3 % at 20 to 92.6 % at 30 (50: 93.3 % at 1.7 times the cost), turn NDCG@10 0.828. **Recency needs no gate under rerank:** knowledge-update is 0.897 with and without `R`, and removing `R` loses 0.5 points of coverage, so round 25's open item closes [recall §3.7](agent-memory-recall.md#37-cross-encoder-rerank-round-28) |
| AM-ADR-107 | **Aside keys.** A gist of two sentences or more is also embedded as the text after its first sentence, in the aside space `<space>#aside` (no schema change: a second space of the same model); V scores a memory by the better of its two cosines (`Codes::search_keys`). Without rerank turn NDCG@10 0.736 to 0.753 (fit 0.762 to 0.774, confirm 0.710 to 0.733) and evidence in context 87.6 % to 89.5 %; with the best model 92.6 % to 93.1 %. Cost: about 0.7 extra vectors per memory on LongMemEval. On by default (`EngineConfig.aside_keys`) [recall §3.1](agent-memory-recall.md#31-candidate-generators) |

Not built: fact keys from extraction (the LongMemEval paper's key expansion) need a paid
extraction run; the recorded I2 outputs are no longer available.

## Round 30 (2026-12-09): P2 C2 and C1, utility, trajectories and the job queue

P2's first package ([plan](plans/p2.md), owner's go 2026-12-08 with the plan's recommended
defaults): preferences and lessons are rated by how they work out, and what an agent learns during
a task waits for the task's outcome (C2); the job queue is proven against A2-1 and the server runs
its own extraction worker with any program as the model (C1).

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-102 | **The utility model ships as specified** ([recall §11](agent-memory-recall.md#11-utility-model)): `γ = 0.97`, `κ = 1.5`, prior `(2, 1)`, probation below `μ = 0.45` after 2 ratings and back after 2 helpful ratings in a row, eviction below `μ + 0.8416σ = 0.40` after 3 (never for `admin` trust), `U` normalised to the prior and clamped to [0.10, 1.35]. Ratings: `feedback helpful|harmful` at `weight`, `reflect --helped|--misled`, `trajectory resolve`'s `used` on `success` or `failure`. `irrelevant` stays a mark only (F1). `revise restore` returns an evicted memory to `active` at the prior. Calibration waits for dogfooding data (no memory is rated in LongMemEval) |
| AM-ADR-103 | **Staging and `trajectory resolve`** ([ingestion §13](agent-memory-ingestion.md#13-trajectories-staging)): lessons and preferences written or extracted under an open trajectory are `staged` (V8); `success`/`partial` activate them, other verdicts retire them `aborted`; the verdict is kept in `store_meta` (`trajectory:<id>`) so a second resolve answers `conflict` and later writes are active at once; the outcome reaches the trajectory's live memories as a half-intensity `task` outcome signal; the hourly purge aborts staged items of trajectories idle 24 h |
| AM-ADR-104 | **Agents are told to rate** (plan D5): the primer (CLI and `context`, 1,016 bytes) asks the agent to mark recalled memories `--helped` or `--misled` after a task. It lost the line about re-reading documents, which returns with documents (C4) |
| AM-ADR-105 | **The built-in worker runs a `command` extractor** ([ingestion §7.1](agent-memory-ingestion.md#71-who-runs-it)): `[worker] extractor = "command"` turns extraction jobs on and runs one worker thread in the server; the program gets a JSON envelope on stdin and prints the payload; timeout and exit 75 are retryable. The server links no HTTP client (`http` is refused); plan D2's default |

### What changed

| Where | Change |
| --- | --- |
| Storage | No migration (schema v1 has the columns and `mem_staged`). Ports `utilities`, `put_utility`, `staged` on both backends (memory: `ut:<rid>` kv entries) |
| Core | `model/utility.rs`; `write/utility.rs` (rating, transitions, `N`); `write/trajectory.rs` (`TrajectoryResolve`, initial status, idle abort); `U` in recall, applied again after the cross-encoder (round 28) like the F1 demotion; `utility` export records and `utility_events` in the exported meta keys |
| Tests | `c2_utility` (both backends: worked example, facts untouched, restore, reflect and partial weight, `U` exact in recall, staging visibility, success, failure, idle purge, conflict); `p1b_export` round-trips a rated lesson |
| C1 | A2-1 tests in `extraction_refs` (claim exclusion, lease expiry and reclaim with the stale submit refused, dead-job requeue; the wrong lease, at-most-once submit and V19 were already covered); `CommandExtractor` in the extract crate with unit tests; `extract_worker` in the server and `c1_worker` (a captured episode extracted end to end through a shell script) |

### Open

- Calibrate `γ`, `κ` and the thresholds on dogfooding ratings.
- `trajectory resolve`'s `note` is accepted and not stored; `staging_ttl` is not configurable.
- The trajectory window scan (`trajectory_window`) has no index on `trajectory_id` for non-staged
  rows; fine at today's sizes, to revisit with C7's 1M run.

## Round 29 (2026-12-09): recall names the source thread

T1-A6, after round 25's ranking change landed ([plan](plans/t1-threads.md)). A recalled memory
learned in another thread now says so, so the agent knows where to look and `get --trace` takes it
there. No schema change.

| Id | Decision |
| --- | --- |
| AM-ADR-101 | **Recall names a memory's source thread.** After ranking and the cross-encoder (round 28), a returned memory written in another session than the caller's, whose session has a `title`, a `kind` other than `main` or a `fork_of`, gets `(from thread 'Title')` after its gist (title cut at 48 bytes; `(from a subagent)` without a title), before any feedback note, costed against the budget. One lookup of the distinct sessions of the top `k`, at most 32. Ranking is unchanged and sessions without thread fields add nothing, so LongMemEval and the other bench corpora render byte-identical text (no QA cost by construction). `recall.source_tag = true` by default. [Recall §3](agent-memory-recall.md#3-recall-pipeline) |

## Round 28 (2026-12-08): a cross-encoder reorders recall's top 20

The owner's target is at least 90 % LongMemEval QA (85.3 % in I2) without a paid run for now, so the
round is measured on free retrieval metrics. Gating `R` (recency) to near-ties, as round 25 did for
`I`, lowered them and is not shipped. A cross-encoder over the fused top 20 is the largest gain found
so far ([results](../crates/agent-memory-testkit/external-results/longmemeval/round28/README.md)).

| Id | Decision |
| --- | --- |
| AM-ADR-100 | **Cross-encoders reorder recall's top 20, the model chosen per call** ([recall §3.7](agent-memory-recall.md#37-cross-encoder-rerank-round-28)). A `Reranker` port in core; BERT classifiers on candle in `agent-memory-embed` (parity with onnxruntime within 0.001). Two pinned models, downloaded and verified by the model manager: the fast ms-marco-TinyBERT-L2-v2 (NDCG@10 0.736 to 0.786, about 25 ms) when the call's deadline (default: the later of the server's and 99 ms) leaves `recall.rerank_budget_ms` (30), and the best ms-marco-MiniLM-L6-v2 (0.736 to 0.825, about 250 ms) when it leaves `recall.rerank_best_budget_ms` (400), which a caller asks for with a longer `deadline_ms`; otherwise `rerank_late`. Scores stay the fused ones in the new order; feedback demotion is applied again after it. On by default (`recall.rerank = "auto"`); the owner chose "both, chosen per call" (2026-12-09) |

Open: single-session-assistant (5 questions) drops from 0.886 to 0.686, since MS MARCO cross-encoders
favour passages that answer the question over the assistant turn it quotes; bge-reranker-base
(multilingual, MIT) matched MiniLM-L6 on English at about 15 times the cost, so a multilingual
default needs a smaller model.

## Round 27 (2026-12-08): T1, threads and provenance

The owner's direction: one persistent agent, talked to for years in a main conversation and in
threads forked from it, with one memory bank; each memory records the thread it came from and a
reference to go back for more context. The engine already kept one store per agent and each
memory's session; T1 adds what was missing ([plan](plans/t1-threads.md)): thread fields on
sessions, a way back from a memory to its messages and thread, capture that does not take a fork's
copied context twice, and text the host injected that is never extracted. Schema version 4
(migration 0004, additive). The source tag in recall came in round 29 (AM-ADR-101).

| Id | Decision |
| --- | --- |
| AM-ADR-96 | **Threads are sessions of one agent; their fields are provenance.** `meta.session` gains `kind` (`main`, `thread`, `subagent`, `task`), `title`, `link` (the host's locator, opaque) and `fork_of {session, episode?, seq?}`, stored on the session. Memories reach them by join (no per-memory copy). A later call that leaves a field out keeps it; the fork point is set once. No per-thread memory or scope: a thread's memories are the agent's at once |
| AM-ADR-97 | **A fork's copied context is not captured twice.** In a session whose fork lineage (itself and the sessions it was forked from, at most 32) has two or more sessions, capture leaves out the episode's leading messages whose hash of role and normalized text is already in an episode of the lineage, renumbers the rest and returns the count as `inherited`. Only a prefix is left out (a later repeated message is kept), sessions that are not forks are unchanged, and an episode left empty is not stored |
| AM-ADR-98 | **Injected text is never extracted.** A captured message marked `injected` (a carry-over document, a compaction summary) is stored and searchable but never in the extraction input or evidence; an episode of only injected text queues no extraction; the Claude Code adapter marks `isCompactSummary` entries injected and never opens a turn with one |
| AM-ADR-99 | **The way back.** `get e-…` reads an episode (`around`, `window` ≤ 50, `total_messages`); `get --trace` adds a memory's evidence, the cited messages with 2 on each side and the thread; `get --sessions` describes sessions; `list --session` and `group_by: session`. `context.thread` names the thread outside the pinned text (the etag is the same in every session); a fork's first write copies the parent's committed session notes |

## Round 26 (2026-12-08): feedback that changes recall (F1)

The owner's direction after the P1b exit ([plan](plans/f1-feedback.md)): a memory the agent marks
not relevant should stop coming back the same way, for that question or for any question, without
disappearing for good, and the agent should be told it was marked before. And importance is the
agent's call: harness hooks record what happened, they do not judge it.

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-94 | **Feedback marks.** A harmful or irrelevant verdict (`feedback`, `reflect`'s `misled` and `irrelevant`) leaves a mark on the memory, `query`-scoped (the question's content-term hashes, never its text) or `any`. Recall multiplies the score by `D`, the smallest `d = 1 − 0.5 · 2^(−age / 30 days)` of the marks that apply (Jaccard ≥ 0.5 between term sets for a `query` mark): demoted, never hidden, fading with age. A helpful verdict deletes the memory's marks. While `d < 0.95` recall names the mark (`Memory.feedback` and a `[marked not relevant on <day> for a similar question]` note). Forgetting a person deletes the marks holding a hash of their names; export and import carry marks. Recall §3.2, interfaces §8.14, storage §7.4 and §14, ingestion §14.1 |
| AM-ADR-95 | **Hooks record outcomes, the agent judges them.** A capture `outcome` on an agent connection (a harness hook) writes its `event` memory with its tags and no signals (none on the event, its refs or its trajectory). Importance comes from the agent (`reflect {outcome, from}`, `remember`'s self-report) and from feedback; a host's outcome on an admin connection keeps its objective signals. Model §4.2 |

### What changed

| Where | Change |
| --- | --- |
| IDL (additive; the I-4 gate holds) | `FeedbackInput.query = 4`, `FeedbackInput.scope = 5`; `enum FeedbackScope`; `message FeedbackMark`; `Memory.feedback = 37` (recall only) |
| Storage | Migration `0003_feedback_marks` (store schema version 3); ports `feedback_marks`, `put_feedback_marks`, `clear_feedback_marks`, `drop_feedback_terms` on both backends; conformance case `f1_feedback_marks` |
| Core | `feedback` and `reflect` write and clear marks; recall applies `D` and annotates; the forget-person erase step drops name-bearing marks; `feedback_mark` export records |
| Tests | `f1_feedback` (both backends: question scope and rewordings, fading, helpful lifts, `as_of`, any scope, reflect, invalid input, hook versus host outcomes); `p1b_export` round-trips marks and checks the name-bearing one is gone after forgetting |

### Open

- Measure on dogfooding data: replay the questions agents asked, with marks on and off, scored by
  what they later marked helpful.
- The agents have to use it: their instructions (the session `context` block or a snippet) should say
  when to call `feedback --irrelevant --query` and `reflect`.

## Round 25 (2026-12-08): importance ranks again

The owner asked for answer quality of at least 90 % (from 85.3 % with GPT-4o on the I2 confirm half)
and for importance and emotion to raise scores rather than cost them. Where the points go (I2's GPT-4o run):
the evidence was in the reader's context for 96.7 % of questions and 37 of 252 answers were wrong, so most
of the gap is reading (temporal 14 wrong, multi-session 10, preference 6, knowledge-update 5 with all
evidence present). The reader template is already the paper's chain-of-note. No paid run in this round:
every number below is a free metric on the bench's traces, without the vector model (the cloud
environment could not download it).

### Decisions

| Id | Decision |
| --- | --- |
| AM-ADR-91 | **`I` is boost-only, evidence-backed and gated to near-ties, and on by default** (`recall.salience_factor = true`; supersedes AM-ADR-90). `I = 1 + g · e · (0.2 + 0.1 · |v|)`: `e = max(0, S − 0.55) / 0.45` reads only salience above the cap of the engine-computed channels (feedback, outcomes, stakes, surprise and tags lift it; novelty never does), `|v|` lets a strong success or failure lift more, and `g` (closeness of the memory's BM25 score or cosine to the best of its list, 0.6 to 0.9) keeps `I` from lifting a memory past a clearly better match, which weighted RRF alone cannot see. [Recall §3.2.1](agent-memory-recall.md#321-importance-i-as-of-round-25) |
| AM-ADR-92 | (Relative dates replaced by AM-ADR-166.) **Recall lines carry relative dates and newest marks** ([interfaces §9](agent-memory-interfaces.md#9-rendering-and-token-budgets)): an event `<day>, N days ago`, a claim `(since <day>, N days ago)`, and candidates stating the same claim `newest of N` / `older`. The LongMemEval packer gains the same as condition flags (`tools/lme_i4_pack.py`; `--cond ...:items+rel+marks` in `lme_i3_batches.py`), with dry-run checks that every annotation is the right one (`tools/test_lme_i4.py`); the official template is unchanged. To be confirmed by the paid QA run (temporal and knowledge-update questions) |
| AM-ADR-93 | **The advice weight is on by default** (vector ×2 for questions asking for suggestions; [recall §3.6](agent-memory-recall.md#36-optional-levers-from-the-improvement-cycles)): I1 measured it on both halves of LongMemEval (preference turn NDCG@10 0.505 to 0.569 on the confirm half) with no other type changed. The bench's `--tune` now starts from the engine's defaults; `av=1` gives the I1-I3 baseline |

### Measured

| Trace (memory and SQLite alike) | Without `I` | Round-24 `I` | Round-25 `I` |
| --- | ---: | ---: | ---: |
| `s03_retrieval_p1a` NDCG@10 (no evidence) | 0.668 | 0.660 | **0.668** |
| `s03_importance_p1b` near-ties (event is the answer) | 0.641 | 1.000 | **1.000** |
| `s03_importance_p1b` guard (a plain note is the answer) | 1.000 | 0.587 | **1.000** |
| `s03_retrieval_p1b` | 1.000 | 1.000 | 1.000 |

`s03_importance_p1b` is new (generated by `tools/gen_importance.py`). It is synthetic and written to
test this change, so it shows the mechanism, not a QA gain. The same measure with the vector model,
and the A1b-2 gate on the full S3 with the model, are open.

### Open for the owner

- Allow `huggingface.co` in the cloud environment so the vector model and LongMemEval can be fetched;
  then LongMemEval's retrieval metrics (free) can rank the levers of the quality plan.
- A paid GPT-4o QA run when paid runs are back on: the I3 batches and the reader-side levers.

## Round 24 (2026-12-08): P1b exit

P1 (P1a and P1b) is done: every package of [p1a.md](plans/p1a.md) and [p1b.md](plans/p1b.md) is
merged with its closeout, its gaps (round 23), the P0 leftovers and the capacity fixes, and the full
workspace passes (105 test binaries, fmt, clippy `-D warnings`, the codegen and I-4 gates, the
fixtures, the doc links, `cargo deny`). Dogfooding starts now ([runbook](runbooks/dogfood.md)).

### Decisions

| Id | Decision |
| --- | --- |
| D2 (owner) | No reference runner for now: P1b exits on the shared 4-core VM's numbers, every fsync- or CPU-bound one labelled provisional; the block-level `dm-log-writes` test is deferred until a machine with device-mapper exists (the harness is built; `bench blocklevel check` names what is missing) |
| AM-ADR-90 | **`I` (salience) does not rank by default** (`recall.salience_factor = false`). F17 measured S3 with `R` and `I` at 1.7 NDCG points below without (A1b-2 allows 1.0), all of it from `I` reading novelty-only salience on a corpus with no outcomes or feedback (LongMemEval: about 0.5); `R` alone passes (0.750 against 0.750). Appraisal still sets the decay rate, `list --order salience`, `about` and `context`; the switch turns `I` back on once outcomes and feedback, or a QA run (D8), show it helps. Recall §3.2 and architecture §12 carry the key |

### Exit status (A1a and A1b ids in the plans)

| Gate | Result |
| --- | --- |
| A1a-9 recall end to end from a sandbox | p95 37-74 ms against 99, `vector_late` at most 0.4 % (A13) |
| A1a-4 write budgets | `remember` e2e p95 5.0-6.1 ms over the Unix socket and loopback TLS (provisional disk) |
| A1a-6 crash loop | 50 kill -9 cycles, 53,567 acknowledged writes, none lost or doubled |
| A1b-1 to A1b-4 | Pass (S6, S8, S7, S10, S9, S11, S2, S5 P1b; FP-1 to FP-10; I-10 to I-12, I-15, I-17) |
| A1b-2 S3 with `R` and `I` | Passes with `R` on and `I` off by default (AM-ADR-90) |
| A1b-5 fleet | 2,000 stores x 10,000 memories within budget; warm and cold opens pass (provisional) |
| A1b-5 capacity, one agent | 3,508 acks/s against 2,000 after the three capacity fixes (was 352; provisional) |
| A1b-5 capacity, 100 agents | **3,026 acks/s against 10,000: not met** (provisional). After the fixes CPU per ack is 0.95 ms (was 6.6); the next cost is write amplification, about 38 WAL frames (150 KB) per ack from the row, its FTS and trigram pages, the outbox, the ops log and the jobs. Deferring lexical indexing from intake to the pipeline is the candidate fix, a schema and read-your-writes trade-off for P2 ([results](../crates/agent-memory-testkit/external-results/p1b-b9/after-fixes.md)) |
| A1b-5 block-level power loss | Deferred (D2) |

### Open for the owner

- Paid QA of P1b's ranking (D8, about $25 with GPT-4o), when paid runs are back on; it is also the
  evidence to turn `I` back on.
- The 100-agent capacity gap: decide in P2 whether to defer lexical indexing (above), after a run on
  real hardware.
- Dogfooding: confirm the Claude Code hook payloads and the 1.0.38 and 2.0.0 version thresholds.

## Round 23 (2026-12-08): P1b gaps closed

The last functional gaps of P1b, F10 to F18 of [round 21](#round-21-follow-ups-for-the-code), one
commit each (`P1b gaps: ...`), all done. Two additive IDL changes: `EVENT_KIND_ENTITY_UPDATED = 30`
and `AgentExportInput.events = 5`.

| # | Done | Where |
| --- | --- | --- |
| F12 | A capture's `refs` signals queue the memories' re-appraisal. An outcome with `meta.trajectory` gives the trajectory's other live memories (at most 200, not rules, not named by a ref) an `outcome` signal of its valence at **half its intensity, no tags** (`SPEC:` below). A merged duplicate's survivor gets `support_count + 1` (new port `support_counts`, `MemoryChange.support_add`), a re-encounter use event and a re-appraisal | model §4.4, §6.1 |
| F11 | Every use event that adds activation (helpful `feedback`, `reflect --helped`, `get`'s `opened`, a duplicate's `reencounter`) writes a `used` event (`ref`, `weight`, `use`). `entity link` and an adopted captured identity write `entity_updated` (`name`, `kind`, `identity`, `aliases`) | interfaces §8.16, §10, §14.7 |
| F13 | `entity_stats.interactions`, `feedback_pos` and `feedback_neg` from captured feedback and from the authors of an episode's messages; `about`'s `last_feedback` is the latest feedback memory the entity authored | ingestion §4; storage §7.4 |
| F16 | `about` leaves exposures and a `recalled` event for the facts and episodes it shows, and `opened` use events when the call is a drill-down (a section or a cursor asked for) | ingestion §3.8 |
| F14 | A hook capture's reply keeps the engine's response metadata (`revision`, `pending`, `status`, warnings) | interfaces §8.12 |
| F15 | An admin connection's `meta.session.model` labels its self-reports (a `model:<label>` tag); calibration statistics are kept per `(model, dimension)`; an agent's is not honoured | model §4.3 |
| F10 | `AgentExportInput.events`; the core's event export is wired, `includes.events` reflects it, `agent move` exports with it | interfaces §8.16; storage §14 |
| SessionEnd | `setup --harness claude-code` installs `SessionEnd` with `Stop` (same threshold, backup and only-own-file rules) | server-and-cli §8.1 |
| F17 | S3 with and without `R` and `I` on the S3 corpus: **the gate fails**, `s03_retrieval_p1a` NDCG@k 0.733 with, 0.750 without (-1.7 points; recall@k -0.5, the P1b trace equal); the loss is `I`. Defaults unchanged | evaluation §4.1; [results](../crates/agent-memory-testkit/external-results/p1b-f17/README.md) |
| F18 | The stale weak-seed `SPEC:` comment in `read/recall/mod.rs` removed | |

Also: the flaky `a11_admin` move test waited on the memory pipeline, which does not count the forget
job; it now waits for the forget log rows to be `Completed` (the job itself commits `Completed` in
its last transaction).

`SPEC:` model §4.4 names no signal for a trajectory's memories on a late outcome; the conservative
reading is built and written into §4.4: the outcome's valence at half its intensity (the hook and
external caps apply through the signal's source kind and trust), without tags, so the first-success
row and the emotion labels read only the event's own signals.

For the owner: F17's gate (A1b-2) fails by 0.7 point of NDCG@k on the P1a corpus; decide whether to
keep `I` on (its evidence is the S3 and S8 P1b traces and real outcomes), retune its range, or accept
the 1.7 points.

## Round 22 (2026-12-08): P1b closeout

The gaps the P1b builders reported, closed in code: six commits, one per item, in the order of
the brief. No store migration; the only IDL change is additive (`StatusOutput.side_effects_dropped`).
The round 21 docs pass is the architect's and is not touched here.

- **Export carries the P1b tables** ([storage §14](agent-memory-storage.md#14-export-and-import)).
  New records `core`, `identity_log` (each row followed by its `identity_lineage` rows),
  `entity_stats`, `forget_log` and `meta` (`forgotten_seq`, `privacy_epoch`), plus `activation`,
  staged `note_delta`s, `event`s (the page writer supports them; the request has no flag, so the
  wire stays `includes.events: false` until an IDL addition) and the author of an episode message.
  Sections come after what they name, in row-id order; import restores them exactly and refuses
  a log that is not the next one. Still not exported, with the reason: sources and chunks and
  `epochs` (nothing writes them until P2), the uncertainty columns, episode message spans (no port
  handle for a message row), `exposures` (a 30-day log of reads), the detail archive state and the
  engine's own tables (`pipeline_jobs`, `ops_log`). `agent move` keeps `identity show` byte
  identical with the same etag, the lineage, the revert and the forget log (`a11_admin.rs`).
- **`status.side_effects_dropped`** ([interfaces §3.2, §14](agent-memory-interfaces.md#32-response)):
  the named agent's dropped read side effects; `core_suppressed` is in the §3.2 warnings table.
- **Captured authors**: an episode message's `author` is recorded (the x1.5 boost applies), a
  feedback's author is linked with the role `author`, an unknown identity creates its node (admin
  connections only; a hook never does).
- **`reflect` record mode**: the lesson, its evidence links, the use events of `helped`.
  `SPEC:` prompt mode and `core`/`facet` stay `unsupported` (P2, P3b); the lesson's origin is
  `remember`.
- **Traces**: `s03_retrieval_p1b` (`R`, `I` and the `said` subset), gated in `ranking_traces.rs`;
  the fixtures README lists every P1b file. `SPEC:` `expect_identity` and `expect_residue` are not
  schema keys: evaluation §4 does not define them.
- **LazyFS lock**: the power-loss test and `agent-memory-bench powerloss` hold an exclusive
  `flock` on `<lazyfs>/mnt.lock` for the whole run (`InstanceLock::acquire_waiting`, no new
  `unsafe`), wait up to five minutes, then skip with a `SKIPPED` line naming the holder's pid.

## Current decisions

### Design at a glance

| Topic | Decision | Owner |
| --- | --- | --- |
| Unit of memory | One store per named agent (`agent_id`, opaque). Instances and sub-agents share it and act as one individual; sessions separate only working memory and provenance. Repositories, projects, teams, people and other agents are entities in the agent's graph, not scopes | AM-ADR-25, [architecture §10](agent-memory-architecture.md#10-tenancy-one-store-per-agent) |
| Agent identity | A committed file `.agents/agent-memory/<handle>/agent-memory.json` per agent in a repository (several per repository), with no secrets; agent and server ids are `[A-Za-z0-9_-]`, 1 to 128 bytes, on the client and the server (AM-ADR-79); the same file anywhere means the same agent and memory. Resolution: explicit choice → "you are X" → the only file → `ambiguous_agent` (the agent asks the user). `init`, `whoami`, `login`, `logout` | AM-ADR-40, [access §3-§5](agent-memory-access.md#3-agent-identity-files) |
| Access | Exactly two roles: `agent` (its own memory only) and `admin` (everything), **decided by the credential alone**: the memory cares only what a credential may do to it, not who the OS user is (owner, round 18). No managers, teams, viewers or grants; "principal" means the admin. Hosts are admin clients; isolating agents from one another on a machine is the host sandbox's job | AM-ADR-37, AM-ADR-77, [access §2](agent-memory-access.md#2-roles), [§8](agent-memory-access.md#8-threat-model) |
| Credentials | Usable, non-exportable where hardware allows, scoped, short-lived, revocable, audited: device keys per (machine, agent), challenge-response bound to the TLS session, short-lived tokens on every connection (the Unix socket included; its peer uid is a hygiene check, never an access right), device-code enrollment approved by an admin credential (on the owner's machine the CLI approves its own request with the owner admin key). **Admin is whoever holds an admin credential** (round 18): the owner admin key, a `0600` key file created by `agent-memoryd init`, or a host's service admin key; a 5-minute admin token from the key's proof, never cached; every admin action in `auth_log` with the credential id and kind; no polkit or other presence check; FIDO2 admin keys an optional later hardening. Linux device keys in the `0600` file (the keystore; no Secret Service), a TPM through the `agent-memory-keys` helper (P2); tokens cached in the kernel `@u` keyring (a cache), with a runtime-file fallback. **No signed or notarized binary, entitlements or Apple Developer ID in the current scope** (OQ-5): on macOS, keys live in the login Keychain (file fallback); Secure Enclave and Touch ID wait for a later signed-builds milestone. Whoever can read a key file can use it; real isolation comes from a host sandbox with a broker or injected per-agent tokens. Key proofs sign length-prefixed canonical bytes behind a label per proof kind, with a fixed 64-byte signature | AM-ADR-40, AM-ADR-51, AM-ADR-59, AM-ADR-60, AM-ADR-77, [access §6-§8](agent-memory-access.md#6-credentials) |
| Sharing between agents | None. Documents are the shared medium; each agent keeps its own projection (at `agent` trust; `system` only for verbatim quotes of hash-verified text; never enough for core memories alone). What others said is the agent's own episodic memory. Rules are per agent; the admin applies one rule to many agents by stable key | AM-ADR-26 |
| Binaries | `agent-memory`: light CLI for agents and people (no database, no model, no async runtime; AMP frame over the Unix socket and TLS with `rustls` + `ring`; ≤ 3 MB, measured 1.18 MB). `agent-memoryd`: server (storage, model, pipeline, admin) | AM-ADR-13, AM-ADR-44, [server and CLI](agent-memory-server-and-cli.md) |
| Contract | Protobuf service `agentmemory.v1.AgentMemory` is the single source of truth; AMP-JSON (generated) for agents; JSON Schemas, CLI grammar, help, MCP tools, HTTP routes, an OpenAPI 3.1 document and TypeScript types generated; every operation carries its role, and admin operations bound to one agent store carry `store_scoped` (round 13) | AM-ADR-14, AM-ADR-49, [interfaces §1-§4](agent-memory-interfaces.md#1-decision) |
| Transports | **Network first**: the light CLI speaks the AMP frame over the Unix socket (trusted local) and over TCP + TLS 1.3 (`rustls` + `ring`, blocking, server key pinned in the committed `agent-memory.json`, a token on every connection) for sandboxed or remote agents; no TLS resumption or 0-RTT now (a later option for read-only calls at RTT ≥ 5 ms). **An HTTP/JSON API** on the same TLS port, chosen by ALPN (P3b), for the browser UI, scripts and `curl`, clients in languages other than Rust and hosts that prefer HTTP: `POST /v1/<operation>` with AMP-JSON, business errors as 200 with `ok: false`, HTTP statuses for transport and auth failures, Server-Sent Events for streams, bearer tokens, a same-origin cookie session for the browser UI; **no gRPC** (owner decision, round 6). Rust hosts, Agentic Org's adapter included, stay on the AMP frame; a host may choose either door. Frame rules: exactly one `Result` per call (`cancelled`, `deadline_exceeded`), strictly increasing call ids, `GoAway.last_call_id`, idle close after 5 minutes ([protocol](agent-memory-protocol.md)); MCP bridge | AM-ADR-44, AM-ADR-49, AM-ADR-51, AM-ADR-39, AM-ADR-15 |
| Async runtime | None in the core or the light CLI; `tokio` only in the optional HTTP edge crate `agent-memory-http` | AM-ADR-16 as amended by AM-ADR-49 |
| Server lifecycle | `agent-memoryd serve` in the foreground, or supervision by a host or an operator; no socket activation and no shipped launchd or systemd units; the CLI never starts a server; offline only on a missing or refused connection (once connected, the CLI waits ≤ 2 s); offline writes spooled and replayed by the client with its own credential | AM-ADR-42, AM-ADR-17 |
| Embedding model | `granite-embedding-97m-multilingual-r2` (Apache-2.0, 97M parameters, 384 dimensions, multilingual and code) on `candle` f32 with **our own ModernBERT port** (min cosine 1.000000), safe `pread` loader (RSS 172 MB), 2 query threads and 1 background thread; downloaded on demand (220.2 MB at revision `835ad140…`, pinned by hash, our own `LICENSE`/`NOTICE`), configurable mirror, `model install --from <file>` offline; lexical + graph (degraded) until ready. Query embedding p95 ≤ 45 ms (≤ 16 tokens) and ≤ 80 ms (≤ 64 tokens); queries embedded from their first 32 tokens (round 18); ≥ 1,000 tokens/s per background thread (owner re-budget). `ort` is the owner-selectable alternative (spike S-2), which would let the query cap rise to 64 | AM-ADR-45, AM-ADR-35, AM-ADR-78, [server and CLI §9](agent-memory-server-and-cli.md#9-embedding-model) |
| Write path | Ack at intake: durable and lexically searchable, ≤ 5 ms server side on Linux (≤ 15 ms on macOS), ≤ 10 / 20 ms end to end, ≤ 10 ms with 100 agents writing at once; the durable commit runs **off the CPU writer threads, many in flight** (by default `FULL` commits on a commit pool of up to 64; a `NORMAL` + WAL-sync stage only if the reference bench shows a clear gain) before acknowledgements are released (S-7; power loss verified with LazyFS, 0 of 36,944 acknowledged operations lost); background transactions ≤ 5 ms while foreground work waits; then `received → encoded (≤ 1 s) → appraised (≤ 1 s) → linked (≤ 5 s) → consolidated (≤ 10 s)` p95 at nominal load; back-pressure, rate limits per agent and session, idempotency keys. Read side effects are fire-and-forget, droppable lane writes | AM-ADR-19, AM-ADR-33, AM-ADR-61, AM-ADR-64, [ingestion §3](agent-memory-ingestion.md#3-live-write-path) |
| Recall latency | **`recall` p95 ≤ 99 ms end to end** from the light CLI in a sandbox over `tls://` to a server on the same host, at 10k and 100k, any query ≤ 512 tokens (owner, round 18): recall plans to a deadline (80 ms, or the call's `deadline_ms`), fuses at the cut-off what is done and leaves out a late vector branch (`vector_late`, ≤ 5 % of calls); rules, lexical and graph are never cut; at 1M ≤ 100 ms server side (the deadline rule). Remote links add 3 round trips per fresh CLI process; sandboxes use a same-host server. Gate A1a-9 | AM-ADR-78, [recall §3.5](agent-memory-recall.md#35-deadline-driven-recall) |
| Memory layers | Intake, working memory, short-term store (hot tier), consolidation ("sleep"), long-term episodic, semantic and procedural, rules, core identity, archive | [model §2](agent-memory-model.md#2-layers) |
| Salience | Appraisal channels (feedback, outcome, stakes, surprise, tag, goal, repetition, social, novelty, self-report) combined by noisy-OR; objective outcomes and people's feedback outweigh harness-hook observations, which outweigh self-report (calibrated per agent); caps against inflation (gated against a typical reporter, AM-ADR-84); valence-symmetric; derived labels joy, sadness, fear, anger, disgust, surprise (the last scoring `w · s`, AM-ADR-83); hosts capture at the trust they assert, hooks at `agent` (AM-ADR-85) | AM-ADR-20, [model §4](agent-memory-model.md#4-appraisal-and-salience) |
| Forgetting | ACT-R base-level activation with salience-modulated decay `d = 0.5 · (1 − 0.6 · S)`; only real use strengthens; hot, warm, cold tiers; content immutable. **Memories are kept until the agent is told to forget**; forgetting is per agent (the admin can fan out); forgetting a person pseudonymises them and keeps everything learned | AM-ADR-21, AM-ADR-38, [model §6](agent-memory-model.md#6-forgetting-as-accessibility) |
| Identity | Core memories in six facets, **emerging from the agent's memories with no approval**; every change (form, activate, evolve, demote, revert, edit) carries its lineage (memory ids and weights, triggers); automatic gates: evidence thresholds, no external content in the lineage, rules, rate, probation, a weekly drift budget ≤ max(2, ⌊0.2 × core set size⌋) non-admin changes; the admin views, edits (an `admin`-sourced memory in the lineage) and reverts, and follows a change feed | AM-ADR-36, AM-ADR-22, [model §8](agent-memory-model.md#8-identity-and-core-memories) |
| Agent verbs | `remember`, `recall`, `about`, `reflect`, `forget`, plus `check`, `context`, `relations`, `note`, `watch`, `whoami`; a primer of 1,005 bytes that tells the agent how to find out who it is and to ask the user rather than guess; capture by admin clients and by Claude Code and Codex hooks with the agent's credential | AM-ADR-23, [interfaces §7-§8](agent-memory-interfaces.md#7-operation-catalogue) |
| Rendering | Every retrieved memory text except rules is inside one `<<<MEMORY … MEMORY>>>` fence marked as data, not instructions, in every render | AM-ADR-34, [interfaces §9](agent-memory-interfaces.md#9-rendering-and-token-budgets) |
| Typed results | Every read returns its result typed as well as rendered, within the same budget: `recall` gives ranked `memories` with scores, delivered `rules`, `conflicts` and `evidence`; `about` and `context` give their rules typed; the primer is outside the pinned text, so the etag is stable from a session's first call | AM-ADR-52, [interfaces §8.2](agent-memory-interfaces.md#82-recall) |
| Rule delivery | `context` delivers always-rules every time; `recall` and `about` deliver any rule matched by an explicit, spotted or touched seed or by the conflict walk from them, never by weak or vector-seeded entities; rules are never dropped. The conflict walk keeps a clean and an any-trust path per node, gives one conflict per rule and treats `max_depth` as the question, not a bound | AM-ADR-56, AM-ADR-55, [recall §7-§8](agent-memory-recall.md#8-rules-delivery) |
| Contract completeness | The full IDL is in [interfaces §14](agent-memory-interfaces.md#14-full-idl-agentmemoryv1): 79 methods (`ui login` added in round 6), each with a role; a closed set of 17 error codes with retry rules and HTTP statuses; one `Outcome` enum; explicit 2,000-byte gist threshold; every operation with `XInput`/`XOutput` | AM-ADR-14 |
| Admin management API | One API for any host: create or register agents (with their identity file), list, show, delete; enrollment approval; devices; tokens for hosts to inject; admin keys; export, upload, import and move; TLS rotation; browser UI login codes (P3b); status | AM-ADR-42, [interfaces §8.16](agent-memory-interfaces.md#816-admin-management-api) |
| Graph | A property graph inside each agent store: entity nodes (16 kinds), claim edges (memories with triples), mention edges with spans, memory links, source anchors; a predicate registry; traversal in the core over covering indexes; no graph database. `check` walks have no per-node cap; a truncated walk answers `unknown`, never `clear`. People and agents merge only on a shared identity or by the admin | AM-ADR-29, [storage §3](agent-memory-storage.md#3-the-graph) |
| Entity retrieval | `about <entity>` (profile, rules, facts, relations, relationship, salient episodes, sources, timeline; ambiguity returns candidates; as-of; paginated) and `relations` (direction, predicates, depth ≤ 2). People are first-class, linked to host identities, with pseudonymisation when forgotten. Writes hint entity kinds from P1a (`entity_kinds`); predicates that allow one kind imply it | AM-ADR-29, AM-ADR-54, [recall §5](agent-memory-recall.md#5-about-an-entity) |
| Embedded layout | **SQLite**: one file per agent plus `registry.db`; LRU of open stores (readers `max_open / 2`, measured descriptor and memory budgets, warm and cold open costs budgeted separately); one writer lane per agent with group commit and the durability stage; lazy per-agent migrations in a cheap style (no `ADD COLUMN` on large tables; stores served on their old schema where a step allows). **Turso later** behind the storage port, the owner's preference, deferred until it meets the entry criteria (spike S-3). Backend history: sqlite-vec dropped (S-3); libSQL, Turso's C fork, measured and not adopted (S-8: parity at best, an older SQLite without recent WAL and FTS5 fixes, a vector index that loses on recall at equal latency) | AM-ADR-27, AM-ADR-46, AM-ADR-61, AM-ADR-62, AM-ADR-65, AM-ADR-69, [storage §7](agent-memory-storage.md#7-sqlite-backend-default) |
| Postgres layout | `schema_per_agent` by default, **at most 1,000 agents per database** (S-PG: 202 relations, 0.68 MiB of catalog and 202 files per agent; hot requests flat at 2.2-2.7 ms), with agent-affinity pooling, recycling after 200 distinct schemas, the lock-table setting and export-stream per-agent backups mandatory; `shared` (`agent_rid`, forced RLS for a non-owner role, optional hash partitions) above 1,000 and when agents are created often (240 ms per schema against 0.7 ms); one writer per agent across servers by advisory lock; database-per-agent rejected; online migration per agent through the export stream | AM-ADR-28, AM-ADR-63, [storage §8](agent-memory-storage.md#8-postgres-backend) |
| Scale | ≥ 1M memories and ≥ 100k entities per agent; thousands of agents per server; every hot query (H1-H32) has a named index checked by plan tests. Lexical: a term in more than max(2 % of an agent's memories, 500) is left out of the FTS5 `MATCH` but scored in the core on its candidates (FTS5's BM25 and an FTS5-compatible tokenizer with a parity test), so small stores run plain BM25; terms that occur in no memory are dropped and returned as `unmatched_terms`; frequent-only queries take the newest 2,000 matches without `bm25()`; H16 at 1M ≤ 70 ms p95 for questions with non-frequent terms (owner re-budget; S-6 65.7 ms mixed, 68.8 ms rare-only with 300 questions) and ≤ 25 ms for frequent-only; `recall` at 1M lexical + graph ≤ 80 ms, full ≤ 100 ms; a pruning lexical engine is a later option with that measured trigger. Vectors: **centred binary codes** (the sign of `v − μ`, `μ` a fixed per-model centre shipped in the model manifest; centring is required) resident in the core, about 57 MB per 1M-memory agent, the hardware popcount picked at run time (the core's one documented `unsafe`, AM-ADR-74), 32 candidates per result (64 as the fallback) and a primary-key rerank; recall@50 **measured at 1M: 0.977, and 0.969 for questions**, 22.7 ms p95; the codes live in their own table (`memory_codes`), so the index builds within ≤ 1 s after a cold open at 1M; f16 rerank vectors are a gated candidate | AM-ADR-47, AM-ADR-48, AM-ADR-66 to 68, AM-ADR-70 to 72, AM-ADR-74, [storage §10](agent-memory-storage.md#10-hot-queries-and-indexes) |
| v2 UI | Not built in v1. v1 exposes stable ids, appraisal fields, stage and tier, an event outbox covering every state change (subscription in P3b), identity lineage and graph queries; the UI is an admin client over the HTTP/JSON API, with a same-origin `HttpOnly` cookie session started by `agent-memory ui login` when `agent-memoryd` serves it | AM-ADR-24, AM-ADR-49, AM-ADR-50, [UI vision](agent-memory-ui-v2.md) |
| Agentic Org | An admin client like any other host: the office creates an agent at hire through the admin API, holds a service admin key in its private directory, supervises `agent-memoryd serve`, and either brokers its agents' calls (`agent-os memory`, `act_as = agent`) or injects short-lived per-agent tokens for TLS; its sandbox denies the private directory and the data root | AM-ADR-42, AM-ADR-30, [interfaces §12](agent-memory-interfaces.md#12-agentic-org-integration) |
| Repository and licence | `agenticorghq/agent-memory`, Apache-2.0 | Q1, AM-ADR-11 |
| MVP and phase order | **E0 + E1 + E2 + P0 + P1a + P1b, in that order (eval-first, owner decision, round 12)**: the engine and the evaluation harness first, measured in process on the fixtures (E0, E1) and on LongMemEval (E2), then the server, CLI and access layers; the same content as before: live agent memory, reachable over TLS with credentials, on one machine (dogfooding from the P1a exit); every suite has a subset per phase, the P1a subsets gated at the E1 exit (engine) and the P1a exit (server). **E0, E1 and E2 (retrieval) are done** (E1 merged to `main`, every engine-level P1a gate met; LongMemEval-S through the engine at turn / session `recall_all@10` 0.821 / 0.881, the fusion defaults calibrated); QA waits for the owner's approval; **P0 is done** (merged into `eval-first-build`, `a12743b`); **P1a is done** (A13 merged, closed out in round 20; the specs brought in line with it in round 19); **P1b is done** (round 24: merged with its closeout, gaps and capacity fixes; the 100-agent capacity gate is not met on the shared VM and the block-level power-loss test is deferred, D2; `I` ranks only when switched on, AM-ADR-90); P1b was planned in work packages ([p0](plans/p0.md), [p1a](plans/p1a.md), [p1b](plans/p1b.md), round 17; re-split in round 18) | AM-ADR-73, [implementation plan §4](agent-memory-implementation-plan.md#4-phases) |
| Evaluation fixtures | The P1a traces are written ([fixtures](../crates/agent-memory-testkit/fixtures/README.md)), validated against the IDL and these documents; the bench settles or pauses the pipeline through `PipelineControl`, a testkit control, never a protocol field; link-stage supersession ends the old value at the new `valid_from` | AM-ADR-53, AM-ADR-57, [evaluation §2](agent-memory-evaluation.md#2-harness) |

### Owner questions Q1-Q12: decided

The owner asked for the recommended practice on each; Q5 was overridden, and Q2 and Q10 were updated
by the round-4 decisions.

| # | Question | Decision |
| --- | --- | --- |
| Q1 | Repository and licence | Separate repository, done: `agenticorghq/agent-memory`; licence Apache-2.0 (the repository's `LICENSE`) |
| Q2 | Ship in Agentic Org release packages? | Yes: `agent-memoryd` as an optional plugin package located by configuration; the model is downloaded on demand like the office's tools (or pre-seeded with `model install --from`), not packaged. Agentic Org agents use `agent-os memory` (or the light CLI with injected tokens). Recording the decision under Agentic Org's doc-7 is that repository's task |
| Q3 | RC-3 (agents write facts with `agent` trust) | Accepted |
| Q4 | RC-14 (extracted rules need confirmation), `auto_confirm_from_principal = false` | Accepted; the admin confirms rule suggestions; rules from a document an admin client marks authoritative are adopted only with a verbatim quote of hash-verified text and the source's `adopt` policy |
| Q5 | Embeddings in the default build | **Overridden by the owner**: a local embedding model is required (AM-ADR-18), downloaded on demand (AM-ADR-35) |
| Q6 | Store location, backup, replication | `<office durable dir>/private/agent-memory/` (one file per agent); included in office backups; no replication between offices in v1 (an agent moves by `agent move`, export and import) |
| Q7 | `memory.required` default | `false` while dogfooding, `true` once stable |
| Q8 | Extraction provider and budget | A small, inexpensive model chosen by the office, with its own budget line; it also runs projection and reflection jobs |
| Q9 | Processes vs memory rules | Kept separate: processes and standards stay documents (agents form projections); rules are atomic constraints applied per agent |
| Q10 | Retention and privacy | **Updated in round 4 (OQ-4)**: memories are kept until the agent is told to forget; no transcript retention by default; forgetting is per agent (the admin fans out) and forgetting a person pseudonymises them; pseudonymised data may still be re-identifiable from context |
| Q11 | Postgres priority | P4 unless a shared deployment is scheduled |
| Q12 | External benchmarks | Run internally first; publish after baselines |

### Requirement changes: status

| RC | Status |
| --- | --- |
| RC-1 Memory system only | Accepted |
| RC-2 Trust from the transport | Accepted; extended to roles and credentials (RC-38, RC-45) |
| RC-3 Authority and trust independent | Accepted |
| RC-4 Delivery and checks, not obedience | Accepted |
| RC-5 Measured budgets | Accepted; re-cut per agent store and fleet (RC-29) |
| RC-6 Durable, immediately searchable intake | Accepted; amended by RC-22 (acknowledge, then consolidate in the background) |
| RC-7 Structured queries | Accepted; extended by RC-30 |
| RC-8 Embeddings optional | **Changed by RC-19, RC-36 and RC-48**: a local model is required, downloaded on demand; space identity and atomic re-embedding kept |
| RC-9 Storage port, SQLite, memory, Postgres | Accepted; amended by RC-29 (per-agent layouts), RC-41 (engine pending S-3) and RC-49 (SQLite now, Turso later behind the port) |
| RC-10 JSON catalogue and transports | **Changed by RC-17, RC-18 and RC-42**: two binaries, protobuf IDL, network-first transports |
| RC-11 Per-bank epochs | Accepted as per-agent epochs |
| RC-12 Banks and views, approved promotion | **Replaced by RC-27 and RC-28**: no banks, no views, no promotion between scopes |
| RC-13 24 h staging TTL | Accepted |
| RC-14 Extracted rules are proposals | Accepted (see Q4); the admin confirms |
| RC-15 Deterministic suites | Accepted; extended by RC-31 |
| RC-16 Scene clustering deferred | Accepted |
| RC-17 to RC-31 | Accepted (round 2, below); RC-19 amended by RC-36, RC-20 by RC-40, RC-25 by RC-37 |
| RC-32 to RC-35 | Round 3: RC-33 and RC-34 accepted; **RC-32 superseded by RC-42 and RC-45**; **RC-35 superseded by RC-44** |
| RC-36 to RC-46 | Accepted (round 4, below); RC-41 settled by RC-49, and the pending transport choice of RC-42 by RC-47 |
| RC-47 to RC-50 | Accepted (round 5, below); RC-47's gRPC clause replaced by RC-51; RC-50 amended by RC-65 and RC-66 |
| RC-51 and RC-52 | Accepted (round 6, below) |
| RC-53 to RC-56 | Accepted (round 7, below) |
| RC-57 to RC-59 | Accepted (round 8, below); **RC-57 superseded by RC-71**, RC-58 and RC-59's Secret Service part superseded by RC-71 (round 18) |
| RC-60 to RC-64 | Accepted (round 9, below) |
| RC-65 and RC-66 | Accepted (round 10, below); RC-66 amended by RC-68 (floor, absent terms) and RC-69 (70 ms at 1M) |
| RC-67 to RC-69 | Accepted (round 11, below) |
| RC-70 | Accepted (round 12, below): owner decision |
| RC-71 and RC-72 | Accepted (round 18, below): owner decisions; RC-71 supersedes RC-57, RC-58 (FIDO2 optional, later) and RC-59's Secret Service part; RC-72 amends RC-5 for `recall` (end to end) |

### Decision index (AM-ADR)

| ADR | Title | Status |
| --- | --- | --- |
| 01 | Memory system, not agent runtime | Accepted |
| 02 | One operation catalogue; transports wrap it | Amended by 14 (protobuf replaces JSON Schema as the source) |
| 03 | Agentic Org over `serve --stdio` per office | Superseded by 30, then 42 |
| 04 | Storage port with primitives; fusion in the core | Amended by 25 and 27 (one agent store per call instead of bank sets) |
| 05 | Trust from the caller; named enums | Accepted; access part replaced by 37 (two roles) and 40 (credentials) |
| 06 | Bi-temporal supersede vs retract | Accepted; amended by 57 (link-stage supersession at the new `valid_from`) |
| 07 | Embeddings optional, installed explicitly | Superseded by 18 and 35 |
| 08 | Extraction outside the engine (claim and submit) | Accepted; generalized to projection and reflection jobs |
| 09 | No async runtime in the core; one writer thread per process | Amended by 16 (`tokio` at one edge only: gRPC until round 6, now the HTTP edge crate) and 27 (one writer lane per agent store replaces the single writer thread) |
| 10 | Episodes durable and searchable on commit (the removed `retain` verb; episodes now arrive through `capture`) | Amended by 19 and 33 |
| 11 | Separate repository | Accepted; the nested-workspace interim option is dropped |
| 12 | Structured queries over intent routing | Accepted |
| 13-30 | Round 2 | Accepted ([below](#new-decisions-am-adr-13-to-30)); 15, 17, 18, 20, 22 and 25-30 amended in round 3 (notes inline); in round 4: 15 amended by 39, 17 by 42, 18 by 35, 22 by 36, 25 by 40, 26 by 37, 27 by 41, 29 by 38, 30 by 42; in round 6: the gRPC parts of 15, 16 and 24 superseded by 49 (16 now reads "`tokio` only in the optional HTTP edge crate"), 14 amended by 49; in round 7: 29 amended by 54 (entity kind hints) |
| 31-34 | Round 3 | Accepted ([below](#new-decisions-am-adr-31-to-34)); **31 superseded by 40**, **32 superseded by 39** |
| 35-43 | Round 4 | Accepted ([below](#new-decisions-am-adr-35-to-43)); 39 decided by 44 (transport) and 41 by 46 (SQLite now, Turso later); 18 and 35 amended by 45; 43 defers signed builds; the gRPC part of 39 superseded by 49; 40 amended by 58, 59 and 60 (round 8: the polkit claim corrected), then by 77 (round 18: admin by credential only, no presence check, no automatic enrollment by the OS user) |
| 44-48 | Round 5 | Accepted ([below](#new-decisions-am-adr-44-to-48)): light CLI transport, embedding runtime and budgets, SQLite now and Turso later, frequent-term lexical shape, core-resident binary codes; the gRPC clause of 44 superseded by 49; in round 10: 47 amended by 67, 48 by 66 |
| 49-51 | Round 6 | Accepted ([below](#new-decisions-am-adr-49-to-51)): HTTP/JSON API instead of gRPC, browser sessions for the UI, frame rules and canonical proofs |
| 52-57 | Round 7 | Accepted ([below](#new-decisions-am-adr-52-to-57)): typed read results, settle as an engine control, entity kind hints from P1a (amends 29), the conflict-walk path rule, deterministic rule delivery, link-stage supersession time (amends 06) |
| 58-60 | Round 8 | ([below](#new-decisions-am-adr-58-to-60)): the polkit password check, FIDO2 strong presence and the `agent-memory-keys` helper, Linux keystores and the token cache (all amend 40). Round 18: **58 superseded by 77**; 59 amended by 77 (FIDO2 an optional later hardening, never mandatory presence; the helper holds TPM); 60 amended by 77 (no Secret Service; the `0600` file is the Linux keystore) |
| 61-65 | Round 9 | Accepted ([below](#new-decisions-am-adr-61-to-65)): durable commits off the CPU threads (amends 19 and 27), cheap migration steps (amends 27), `schema_per_agent` conditions (amends 28), the power-loss test policy, store manager corrections and a cold-open budget (amends 27) |
| 66-69 | Round 10 | Accepted ([below](#new-decisions-am-adr-66-to-69)): centred binary codes and 32 candidates per result (amends 48), frequent terms scored in the core and H16 re-budgeted at 1M (amends 47), the pruning lexical engine as a later option, libSQL not adopted (confirms 46); in round 11: 66 amended by 70, 67 by 71 and 72, 68 given its measured trigger |
| 70-72 | Round 11 | Accepted ([below](#new-decisions-am-adr-70-to-72)): binary codes in their own table with a cold-open budget (amends 48 and 66), a floor for frequent terms and absent terms dropped (amends 67), lexical search at 1M budgeted at 70 ms (amends 67) |
| 73 | Round 12 | Accepted ([below](#new-decision-am-adr-73)): eval-first phase order (owner decision; amends the phase plan of R3-06) |
| 74 | Round 14 | Accepted ([below](#round-14-2026-12-02-what-e1a-found)): documented `unsafe` for the runtime POPCNT scan (owner decision; amends the plan §3 rule and AM-ADR-48's "no `unsafe`") |
| 75-76 | Round 15 | Accepted ([below](#round-15-2026-12-03-e1-done-and-what-e1b-found)): frequent-only H16 ≤ 10 ms at 10k and 100k; the fusion-weight calibration procedure (evaluation §4.2), applied in round 16 (new fusion defaults) |
| 77-78 | Round 18 | Accepted ([below](#new-decisions-am-adr-77-and-78)): the memory cares only what a credential may do to it (owner decision; supersedes 58, amends 40, 59 and 60); deadline-driven recall and the 32-token query cap (amends 45's query budgets and the round-11 recall rows at 1M) |
| 79-82 | Round 19 | Accepted ([below](#new-decisions-am-adr-79-to-82)): one grammar for agent and server ids (amends 25 and 40); the extraction prompt profiles `agent` and `conversation`; no `vector_wait_ms` (amends 35); the lexical candidate limit stays at 50 or more (constrains 67) |
| 83-89 | Round 21 | Accepted ([below](#new-decisions-am-adr-83-to-89)): the `surprise` label scores `w · s`; the inflation gate compares an inflating reporter with a typical one; capture trust follows the connection and only admin connections create author nodes; `identity revert` undoes every later change; forgetting a person in one final transaction with exhaustive scans, replay responses dropped; the configuration file as a TOML subset without a dependency; the entity dictionary and the archived-detail split wait for a measurement |
| 96-99 | Round 27 | Accepted ([below](#round-27-2026-12-08-t1-threads-and-provenance)): threads are sessions of one agent with kind, title, link and fork point; a fork's copied context is not captured twice; injected text is never extracted; `get --trace`, `get e-… --around`, `get --sessions`, `list --session` and the THREAD line of `context` |
| 100 | Round 28 | Accepted ([below](#round-28-2026-12-08-a-cross-encoder-reorders-recalls-top-20)): cross-encoders reorder recall's top 20, the fast or the best model chosen per call by the time its deadline leaves |
| 101 | Round 29 | Accepted ([below](#round-29-2026-12-09-recall-names-the-source-thread)): a recalled memory from another thread names it, after ranking and the cross-encoder |
| 102-105 | Round 30 | Accepted ([below](#round-30-2026-12-09-p2-c2-and-c1-utility-trajectories-and-the-job-queue)): the utility model and factor `U` as specified, ratings from feedback, reflect and resolved trajectories; staging and `trajectory resolve`; the primer asks agents to rate what they recalled; the built-in `command` extraction worker |
| 106-107 | Round 31 | Accepted ([below](#round-31-2026-12-09-the-best-cross-encoder-reads-30-deep-aside-keys)): the best cross-encoder reorders 30 candidates and recency needs no gate under rerank; aside keys (a second vector of a gist's later sentences) |
| 108 | Round 32 | Accepted ([below](#round-32-2026-12-09-p2-c3-epochs-and-quarantine)): `epoch bump` quarantines older lessons as suspect; they return in the current epoch on a full-weight helpful use or `revise restore` |

### Spikes and questions that still need the owner

| Item | When | What the owner decides |
| --- | --- | --- |
| S-1 light CLI transport, S-2 embedding runtime, S-3 embedded engine | **Closed** in round 5 ([S-1](../spikes/cli-transport/RESULTS.md), [S-2](../spikes/embed-candle/RESULTS.md), [S-3](../spikes/turso/RESULTS.md)) | Nothing further; the S-2 re-budget is applied, `ort` remains the owner's option, Turso the owner's deferred preference |
| S-5 credentials and keystores with unsigned binaries (folds in the round-3 OS-authentication spike) | **Linux half closed** in round 8 ([results](../spikes/credentials-linux/RESULTS.md)); **macOS half paused by the owner** | When to resume the macOS half (the FIDO2-mandatory question is gone: round 18 has no presence check) |
| Turso backend (deferred) | When Turso meets the entry criteria of [storage §7.0](agent-memory-storage.md#70-turso-the-owners-choice-deferred-behind-the-port-spike-s-3) | Whether to schedule it |
| S-7 fleet, power loss, write concurrency; S-PG Postgres `schema_per_agent` threshold | **Closed** in round 9 ([results](../spikes/fleet-durability/RESULTS.md)) | Nothing further; fsync-bound budgets are re-measured on the reference runner |
| S-6 search at scale on real data; S-8 libSQL | **Closed** in round 10 ([S-6](../spikes/search-scale/RESULTS.md), [S-8](../spikes/libsql/RESULTS.md)); the 1M vector recall, first estimated, was **measured** by the follow-up run in round 11 (0.977; 0.969 for questions) | Optional: whether to fund the pruning lexical engine before its entry criteria are met ([plan §4](agent-memory-implementation-plan.md#4-phases)) |
| OQ-1 to OQ-4 | Closed in round 4 | Model download on demand; identity without approval; two roles; kept until forgotten, pseudonymisation ([round 4](#round-4-2026-12-02-owner-decisions)) |
| LongMemEval-S retrieval baseline | **Retrieval done** in round 11 ([results](../spikes/lme-baseline/RESULTS.md), [evaluation §6.1](agent-memory-evaluation.md#61-first-external-result-longmemeval-s-retrieval-baseline)); retrieval through the engine done in E2 (round 16, [evaluation §6.2](agent-memory-evaluation.md#62-longmemeval-s-through-the-engine-e2)); QA ready (dry run passes, about $2.84) and gated on the owner's approval: E2-2 | When to run QA on the real engine (official runner, API key, E2-2); verifying the ShareGPT and UltraChat filler sessions' terms before any number is published |
| Open questions for the owner | | One optional: the timing of the pruning lexical engine (rounds 10 and 11) |
| P1 implementation decisions (round 17) | All answered: D1, D3, D4, D6, D8 accepted (D6 built in P1b's B2); D2 deferred until after P1, **now needed for the P1b exit** (round 21); **D5 and D7 resolved in round 18** (no polkit check; no Secret Service) | When the reference runner is provided ([round 21](#owner-items-from-round-21)); nothing else open ([round 17](#round-17-2026-12-08-p1-implementation-plans), [round 18](#round-18-2026-12-08-access-by-credential-only-and-recall-within-99-ms-from-a-sandbox)) |
| Round 21 follow-ups and owner items | F10 to F18 done in round 23 (F17's gate fails: see round 23); the owner items stay open | For the coordinator: `AgentExportInput.events` (F10, IDL), the outbox's `used` events and an entity-update event kind (F11, IDL), re-appraisal of late evidence (F12), `entity_stats` interactions and feedback (F13), hook replies' meta (F14), the self-report model label (F15), `about`'s side effects (F16), S3 with and without `R` and `I` (F17), a stale comment (F18). For the owner: the reference runner, now needed for the P1b exit; where re-embedding after a model change lands; `R` and `I` on LongMemEval; confirming the Claude Code hooks in dogfooding ([round 21](#owner-items-from-round-21)) |
| Round 19 follow-ups | Open: F7 and F9. F1, F5 and F6 done in round 20; F2, F3 and F8 with P1b; F4 in round 22 | For the coordinator: the dispatch wait in recall's deadline (F7), incremental export (F9). For the owner: Agentic Org's member agent ids under AM-ADR-79 ([round 19](#follow-ups-for-the-code-for-the-coordinator)) |
| Round 18 follow-ups | Open | The compatibility-gate snapshot (re-cut the pre-release v1.0 snapshot, recommended); recall at 1M within 99 ms end to end (needs lexical + graph ≤ 65 ms p95 at 1M); the query cap (32 on `candle`, 64 with `ort`) ([round 18](#open-items-for-the-owner)) |
| OQ-5 Apple signing identity for macOS builds | Closed in round 4 | **Deferred by the owner: no signing in current scope** (RC-46, AM-ADR-43); a later signed-builds milestone, not scheduled |

## Round 21 (2026-12-08): specs in line with P1b as built

A docs round, no code. P1b's features are merged into `main` (`a02e646`: B2 to B7, B10, B11, B9's
harness and round 19's F2, the configuration file) with their closeout (round 22, `14fb077`);
B9's bench runs are in flight. The P1b builders reported 30 `SPEC:` notes, places where the code
took a reading the specs do not state or where the specs had become wrong; the closeout's report
added eight (C1 to C8 below); and a sweep of the code's `// SPEC:` comments (`grep -rn "SPEC:"
crates apps`) found one P1b reading the lists miss and one comment the build made stale. Each note
was checked against the code on `14fb077` before its spec was changed, and the check found a few
gaps of its own. The IDL (interfaces §14) is unchanged: what would need it is a follow-up. No
requirement change. The round number was reserved before the closeout landed as round 22, so this
entry sits below it.

### Where each P1b note went

Track 1 (B2 appraisal, B3 activation, B10 calibration, B11 episodes and relationships):

| # | Note, as verified | Where |
| --- | --- | --- |
| 1 | The inflation gate (A1b-1): the self-report of a typical reporter still adds `0.3 · 0.5 · 0.7 ≈ 0.105` inside the noisy-OR, so a silent agent differs by 0.083 on a novelty-only memory; the gate compares an always-maximal reporter with a typical (always 0.5) one: **AM-ADR-84** | model §4.3; evaluation §3, §4; implementation plan §4 |
| 2 | The `surprise` label scores the channel's contribution `w · s`, not `s`, or model §4.5's worked example (a revert: sadness, secondary fear) does not hold: **AM-ADR-83** | model §4.5 |
| 3 | Valence is the mean over the channels that carry one; the denominator counts only those | model §4.4 |
| 4 | Emotion storage: the column is 0 to 6 (0 neutral), the wire enum 1 to 7 (0 unspecified), stored as wire − 1; neutral and "no label" are one stored value and read back with no label; `list --emotion neutral` matches both | model §4.5; storage §7.4 (DDL comment and notes) |
| 5 | Spotting at encode uses indexed name and alias lookups (existing nodes, not `concept` nodes or the self node, unambiguous names only); no in-memory dictionary, so no `alias_delta`: **AM-ADR-89** | ingestion §6; recall §2.1, §15; storage §5, §11; p1b B2 |
| 6 | The self-report model label is not plumbed: every agent calibrates against one unlabelled set of statistics per dimension; a report is calibrated once and kept as a `calibrated` signal | model §4.3; follow-up F15 |
| 7 | Detail archiving is bookkeeping only (`archive_at`, `archived`): archived details stay searchable and `--deep` does nothing for lexical detail search: **AM-ADR-89** | model §4.6; recall §3.1 |
| 8 | New generic port methods `meta_value` and `set_meta_value` (`store_meta`); the key they hold is the backfill's cursor `appraisal_backfill` | storage §5 (the port as P1b built it), §7.4 |
| 9 | **Corrected while verifying.** A node seeded more than once keeps its largest weight among explicit, spotted, touched, workspace and focus, never the sum; but vector-seeding (0.3) adds only nodes not seeded yet, so a weak seed that is also vector-seeded keeps its own weight, not the larger one. Folded with the rest of the weak seeds as built (round 19's F8: the workspace from `meta.workspace`, the focus fed by `recall` only, decaying ×0.8 per call, ≤ 20 entities, ≤ 4,096 sessions, in memory) | recall §2.2, §2.3; storage §11 |
| 10 | `R` and `I` rank flat (1.0) with no evidence: `I` before an appraisal or the D6 backfill, `R` before a recorded use | recall §3.2; model §4.6, §6.1 |
| 11 | Read side effects are buffered by the read and written in the lane about once a second at a new lowest priority, never in `ops_log` or a read's revision; dropped and counted past 1,024 buffered (all agents together) or a lane queue past 1,024. Verified further: the count is the agent's own `status.side_effects_dropped` (round 22), not an event, and only `recall` (exposures, `recalled`) and `get` (`opened`) leave effects | ingestion §3.8; recall §1; interfaces §10 |
| 12 | B10 (LongMemEval-S, 419 questions, no paid calls): with `I` and `R` on, turn R_all@5 0.680 against 0.692, turn NDCG@10 0.735 against 0.740, session NDCG@10 0.745 against 0.750; the grid keeps `w_L` 1.0, `w_V` 0.75, `w_G` 0.75, `k` 20 (fit 0.751, confirm 0.752). **Corrected**: `R` is not flat there; with no use events it reads the recency of each turn's creation | evaluation §4.2, §6.2; recall §3.2 |
| 13 | D6 backfill: a `reappraise` pass per store at the lowest priority; until it reaches a memory, `I = 1`. As built: each sleep cycle, before the decay sweep, 200 memories per batch, the cursor in `store_meta`; it also starts the activation of older consolidated memories | model §4.4; storage §7.4; ingestion §12; p1b §7 |
| 14 | The outcome row "first success after two or more failures" (0.6 / +0.8 / surprise 0.5) is applied at (re)appraisal; capture writes the plain success default (0.3 / +0.5) | model §4.2 |

Track 2 (B5 rules by key and entity links, B6 identity admin, B7 forgetting a person):

| # | Note, as verified | Where |
| --- | --- | --- |
| 15 | `Registry::stores_with_rule` and `stores_knowing` return agent ids, not store ids | storage §5 |
| 16 | `EventKind` has no kind for linking an identity or renaming; `entity link` writes `entity_created` only when it creates the node (as does a captured author, `via: capture`) | interfaces §8.16, §10; follow-up F11 (IDL) |
| 17 | `core_suppressed`: a core memory left out of the self-model because its claim conflicts with an active rule; only core memories whose memory has a resolved claim the rule walk blocks, never the admin's free-text statements (emergent formation is P3b) | model §8.5; recall §9; interfaces §8.15 (the word was added to §3.2 in round 22) |
| 18 | `identity revert N` undoes every effective change from the newest down to N, one `revert` row each, and refuses unless the final etag equals N's `etag_before`; a revert row cancels the nearest older uncancelled change; only admin edits are revertible in P1b: **AM-ADR-86** | model §8.5; interfaces §5, §8.15 |
| 19 | `identity edit --remove` needs a non-empty reason (≤ 200 bytes), which becomes the admin's statement in the lineage | model §8.5; interfaces §8.15 |
| 20 | Forgetting a person: the late-writes pass and the node erasure are one transaction and the pass rescans every text; `texts_containing` is an exhaustive separator-insensitive scan, word boundaries verified in the core; stored idempotent responses are scanned too and a match drops the response and its key (a replay is refused); `RegistryChange::Compact` vacuums the registry and truncates its WAL; merged nodes are skipped (merges are P2); `forget_log` does not list earlier exports: **AM-ADR-87** | ingestion §14.1; interfaces §8.6; storage §5 |
| 21 | `entity_stats.interactions` and the feedback counts stay 0 and `last_feedback` null. **Verified still so after the closeout**: authors are now recorded, but the link stage's fold counts mentions, instants, valence, salience and labels only | ingestion §4; follow-up F13 |
| 22 | Admin fan-out: an admin may call any `fan_out` operation without `meta.agent`; agent credentials always bind their own agent | access §2.1; interfaces §4 |

Track 3 (B4 capture and hooks, F2 configuration file, B9 harness):

| # | Note, as verified | Where |
| --- | --- | --- |
| 23 | A host's capture trust is the `content_trust` it asserts; an agent connection (a hook) is `agent`, signal source kind `hook`; outcome and feedback captures skip the low-capture back-pressure refusal; `refs` get evidence signals: **AM-ADR-85**. **Corrected**: an agent connection may set no `content_trust` at all (any value is `forbidden`, not only a higher one); the skip applies to a call whose events are all outcomes or feedback; and the `refs` signals are written without queueing a re-appraisal (follow-up F12) | model §4.2; ingestion §3.5, §4; interfaces §4, §8.12; access §2.1 |
| 24 | `SignalWrite` has no `evidence` field (the column exists): the outcome's evidence goes in the memory's detail. "Re-appraisal of the trajectory's memories has no port": **corrected**, `ReadTxn::trajectory_window` exists since B2 (tagging uses it); what is missing is the step itself | model §4.2, §4.4; storage §5; interfaces §8.12; follow-up F12 |
| 25 | An agent credential's feedback event is accepted at trust and source `agent` | model §4.2; ingestion §4; interfaces §8.12 |
| 26 | Hook adapters capture only the matched test or build segment of a command, never tool output, from a built-in pattern list (no configuration key); Claude Code payload shapes are from the documented formats, unverified on a real install; `setup` assumes 1.0.38 for hooks and 2.0.0 for `PostToolUseFailure`. Verified further: `setup` installs `PostToolUse`, `PostToolUseFailure` and `Stop` (the adapter also reads `SessionEnd`), backs the file up once, refuses a path outside the repository or the home | interfaces §8.12; ingestion §4; server and CLI §8.1 (new); owner item |
| 27 | Hook captures through the server layer lose `meta.pending` and the idempotent-replay markers | interfaces §8.12; ingestion §4; follow-up F14 |
| 28 | The configuration file (F2): `serve --config`, else `$AGENT_MEMORY_CONFIG`, else `<config dir>/config.toml`; a hand-written TOML subset reader (no dependency); flag > environment > file > default; unknown keys warn (`vector_wait_ms` named); bad values name the key and line; the applied and read-but-not-applied lists; `[server] tls_rotate_window_s`; the light CLI does not read `[client]`: **AM-ADR-88** | server and CLI §4.3, §10; architecture §12 |
| 29 | The block-level power-loss test (`dm-log-writes`) is blocked on this VM (no `dmsetup`, no device mapper in the Firecracker kernel, no spare block device); harness built, the log reader unit-tested on synthetic logs only; needs the reference runner (D2) | evaluation §5; implementation plan §4; p1b status; owner item |
| 30 | Provisional capacity numbers on the loaded VM, not a verdict: one agent with 16 clients 708 acks/s (target 2,000), 100 agents 428 acks/s (target 10,000); B9 re-runs on a quiet VM | architecture §8; evaluation §5; implementation plan §4 |

The closeout's notes (round 22's report; numbered here C1 to C8):

| # | Note, as verified | Where |
| --- | --- | --- |
| C1 | Export records `core`, `identity_log` (each followed by its `identity_lineage` rows), `entity_stats`, `forget_log`, `meta`, `activation`, `note_delta`, `event` and message authors | storage §14 (written in round 22; checked) |
| C2 | Not exported, and why: sources, chunks and epochs (nothing writes them before P2); the uncertainty columns and message spans (no port handle or model); exposures, the detail archive state, pipeline jobs and `ops_log` (engine-internal) | storage §14 (round 22; checked) |
| C3 | The core exports events, but `AgentExportInput` has no flag, so `includes.events` is false on the wire | storage §14 (round 22); interfaces §8.16; follow-up F10 (IDL) |
| C4 | `status` needs a named agent even for an admin, so `side_effects_dropped` is per agent | interfaces §3.2 (round 22), §4 |
| C5 | Only admin connections create nodes from author identities; hooks resolve authors only to existing nodes: **AM-ADR-85** | ingestion §4; interfaces §4, §8.12; access §2.1 |
| C6 | `reflect` record mode: the lesson's origin is `remember`; prompt mode and `core`/`facet` answer `unsupported` (P2, P3b) | interfaces §8.5; model §4.4 (a self-report without a lesson) |
| C7 | `expect_identity` and `expect_residue` are not trace schema keys (evaluation §4 does not define them; only the plan's B1 named them) | evaluation §4.1; p1b B1 |
| C8 | An entity-stats import keeps the target's existing stats rather than overwriting them (verified: under `overwrite` too) | storage §14 (round 22; checked) |

From the sweep of the code's `SPEC:` comments, and found while verifying:

| From | Note | Where |
| --- | --- | --- |
| B6 (`storage.rs`) | The change feed reads `identity_log` and `identity_change`, besides the `identity_lineage` that storage §5 named | storage §5 |
| B2, stale comment | `read/recall/mod.rs` still says recall ranks without weak seeds; the code below the comment builds them | recall §2.3; follow-up F18 (a comment) |
| Found while verifying | A capture's `refs` signals and a merged duplicate's repetition signal are appended without queueing a re-appraisal; the merge's survivor gets no re-encounter use event, and `support_count` is never maintained | model §4.4, §6.1; interfaces §8.12; follow-up F12 |
| Found while verifying | No `used` event is written for a use event (interfaces §10 lists it), so I-12's outbox half has two gaps with note 16 | interfaces §10; follow-up F11 |
| Found while verifying | `about` leaves no read side effects (no `recalled` event, no drill-down `opened` use events) | recall §1; ingestion §3.8; interfaces §10; follow-up F16 |
| Found while verifying | A1b-2's "S3 with `R` and `I` ≥ without − 1 point" is measured on LongMemEval only; the bench's levers (`ni=1`, `nr=1`) exist for LongMemEval, and the S3 P1b trace's meta claims a bench gate that nothing runs | evaluation §4.1; implementation plan §4; follow-up F17 |
| Found while verifying | Re-embedding after a model change (server and CLI §9.4) was "P1b's `reembed`" in round 19, but no P1b package carried it | server and CLI §9.4; ingestion §12; owner item |
| Found while verifying | The sleep cycle as built: every 30 minutes for stores used in the last day, daily for every store, no idle trigger; it runs the backfill and the decay sweep; `replay`, `identity` and `consolidate_entities` are not built (P2, P3b) | ingestion §12; model §6.2 |
| Found while verifying | Round 19's F3 (the IDL comment words `status_unavailable`, `dead_jobs`) was done in the F2 commit (`bbc702f`) | current decisions (round 19 follow-ups) |

The other `SPEC:` comments in the code were folded in rounds 13 to 19 and need nothing more. None
of the notes was rejected; five were corrected while verifying (9, 12, 21, 23, 24), and five gaps
the notes did not name were found (above).

### New decisions AM-ADR-83 to 89

**AM-ADR-83 The `surprise` label scores the channel's contribution** (note 2; amends model §4.5's
table). *Context*: model §4.5 scored the `surprise` label as `s`, but its own worked example (a
revert on production data: outcome 0.64, stakes 0.42, surprise 0.42) reads "sadness (secondary
fear)" only when the label scores `w · s` (0.42 below fear's 0.56); with `s` (0.7) the secondary
label would be surprise. *Decision*: the `surprise` label scores `w_surprise · s` (0.6 · `s`); the
other labels are unchanged. *Alternatives*: keep `s` and change the example (an unweighted `s`
competes with labels that are products of two values of at most 1, so surprise would take the first
or second label in nearly every outcome with a surprise signal). *Consequences*: a surprise label
needs `s ≥ 0.5`; S6's labels follow the table.

**AM-ADR-84 The inflation gate compares an inflating reporter with a typical one** (note 1; reads
evaluation §3's "neutral agent"). *Context*: calibration turns an always-maximal reporter's
reports into `x_self ≈ 0.5`, the value of a typical report, but a report still enters the noisy-OR
with `w · x_self · τ ≈ 0.105`: against an agent that reports nothing the difference is 0.083 on a
novelty-only memory, above the 0.05 gate, and no calibration can remove it, since it is the channel
itself. *Decision*: the neutral agent of the inflation delta reports its typical value (always 0.5)
on the identical events; a silent agent is not the baseline. *Alternatives*: drop the self-report
channel when its calibrated value is typical (a report that says nothing new adds nothing; but a
typical report is still evidence the agent cared, and the gate would then test a special case);
raise the gate to 0.1 (hides real inflation). *Consequences*: the S6 trace and the appraisal test
already measure it this way; model §4.3 and evaluation §3 say so.

**AM-ADR-85 Capture trust follows the connection; only admin connections create author nodes**
(notes 23 and 25, the closeout's C5; amends ingestion §4's "an unknown identity creates a node").
*Context*: a hook runs with the agent's own credential, so anything it asserts is the agent's own
claim; an author identity that creates a person node also writes the registry's `identity_index`,
which forgetting a person fans out by. *Decision*: a host's capture is at the `content_trust` its
admin client asserts, with the event's own source kind; an agent connection's capture is `agent`
(outcome signals with source kind `hook`, feedback with source `agent`) and may set no
`content_trust`; an admin connection may not relay a hook payload; only an admin connection creates
a person or agent node for an unknown author identity, and a hook resolves authors only to nodes
that exist; outcome and feedback captures skip the low-capture back-pressure refusal. *Alternatives*:
let hooks create nodes at `agent` trust (an agent could plant identities and widen a forget's
fan-out, and two hooks' guesses would create duplicates); refuse unknown authors from hooks
(loses the episode). *Consequences*: authors a hook names before the host has linked them stay
names until `entity link` or a host capture creates the node.

**AM-ADR-86 `identity revert N` undoes every later change** (notes 18 and 19; makes model §8.5's
"restores the exact earlier self-model" precise). *Context*: an edit's inverse is derived from its
log row alone, but later changes to other entries also changed the self-model; restoring only
change N's entry would not restore N's etag. *Decision*: reverting N undoes every still-effective
change from the newest down to N, each with a `revert` row of its own (so the change feed shows
every step), and the whole call answers `conflict` and writes nothing unless the final etag is N's
`etag_before`; a `revert` row cancels the nearest older change no revert cancelled yet (no schema
column); a revert is never reverted (`invalid_input`), a change already reverted answers `conflict`,
and in P1b only admin edits can be reverted (`unsupported` otherwise); a removal by `identity edit
--remove` needs a non-empty reason, which is the admin's statement in the lineage. *Alternatives*:
revert only N's entry (the etag would not match and the "exact" promise fails); a `reverted_by`
column (a migration for what the log's order already says). *Consequences*: S9's revert steps
restore a byte-identical pinned text; P3b's emergent changes will need their own inverses before
they can be reverted.

**AM-ADR-87 Forgetting a person: one final transaction, exhaustive scans, replay responses
dropped** (note 20; amends ingestion §14.1 steps 1, 5, 7, 8 and "outside the store"). *Context*: a
memory written while the job runs must be redacted, and nothing may need the person's names after
the node is gone; FP-1's byte scan also reaches `ops_log`, whose stored responses can hold text.
*Decision*: the late-writes pass and the node's erasure are one transaction: the pass re-points
what refers to the node once more and rescans every text, not only rows written since the start
revision; `texts_containing` is an exhaustive scan per text kind, case- and separator-insensitive,
the core verifying word boundaries, over memories, details, messages, notes and note deltas,
watchpoints, identity-log and forget-log reasons and the stored idempotent responses; a stored
response that holds a surface form is dropped with its key, so a replay of that call is refused
rather than answered with the name; the registry is compacted after the erasure (`VACUUM`, a
truncated WAL); only the resolved node is forgotten until merges exist (P2); the `forget_log` row
does not list the store's earlier exports. *Alternatives*: lexical-index candidates (cheaper, but
a form split by punctuation or inside a token is missed); rewriting stored responses (they are
typed data in several shapes; dropping is simpler and the caller can still read the current state).
*Consequences*: the final step's transaction grows with the store (one scan of every text, once
per forgotten person), which evaluation §5's forgetting bench (100k memories) is to measure;
keeping track of exports is the admin's, outside the store.

**AM-ADR-88 The configuration file: a TOML subset read without a dependency** (note 28, round 19's
F2; amends architecture §12's "as built"). *Context*: architecture §12 specifies a TOML file; the
server had no TOML crate, and the light CLI's dependency budget excludes one. *Decision*: the
server reads `serve --config`, else `$AGENT_MEMORY_CONFIG`, else `<config dir>/config.toml`, with a
reader of its own for the subset the file uses (tables, strings, numbers, booleans, arrays, inline
tables, comments); precedence flag > environment variable > file > default, so P1a's variables stay
overrides; an unknown key or table is a warning (a newer file must not stop an older server), a
bad value or a repeated key an error naming the key and the line; keys that configure what is not
built are read, validated and noted at start; `[server] tls_rotate_window_s` joins the file; the
light CLI does not read the file. *Alternatives*: the `toml` crate (a dependency and its tree for
a small, fixed grammar); refusing unknown keys (a downgrade would refuse to start). *Consequences*:
`[client]` has no effect until a client reads it (or until the keystores need it); a key added to
§12 must be added to the reader's schema.

**AM-ADR-89 Two optimisations wait for a measurement: the entity dictionary and archived details**
(notes 5 and 7; amends storage §11's dictionary, recall §2.1 step 2 and §3.1, model §4.6).
*Context*: storage §11 planned an in-memory entity dictionary refreshed by `alias_delta`, and model
§4.6 and recall §3.1 kept archived details out of lexical search unless `--deep`. Query spotting
has run the indexed H1/H2 lookup (one `IN` query) since E1, and recall met its budgets at 10k and
100k with it (A13); details are at most 64 KiB each. *Decision*: neither is built: spotting, in a
query and at encode, runs the indexed lookup and `alias_delta` is withdrawn from the port; detail
archiving is bookkeeping
(`archive_at`, `archived`, set at consolidation and applied by the decay sweep), an archived detail
stays in the lexical index, and `--deep` changes nothing for it. Either is built when a bench shows
spotting or lexical detail search over its budget at 100k or 1M. *Alternatives*: build them as
planned (a cache to invalidate and a second detail index for no measured gain). *Consequences*:
recall can rank a memory by an old archived detail; the archive flags are kept so a later split
needs no backfill.

### Round 21 follow-ups for the code

For the coordinator, numbered after round 19's F1 to F9:

| # | Follow-up | From |
| --- | --- | --- |
| F10 | **Done (round 23).** **IDL, additive**: `AgentExportInput.events` (`bool`), so a request can ask for the event outbox the core already exports and `includes.events` can be true on the wire | C3 |
| F11 | **Done (round 23).** The outbox half of I-12: write the `used` event for each use event (feedback, `reflect --helped`, `get`'s `opened`); **IDL, additive**: an `EventKind` for linking an identity to, or renaming, an existing node (`entity link`, an author's identity), written in the same transaction | note 16; found while verifying |
| F12 | **Done (round 23).** Re-appraisal of late evidence: queue `reappraise` for the memories a capture's `refs` name; re-appraise a trajectory's memories on a captured outcome with `meta.trajectory` (model §4.4; `trajectory_window` exists; which signal each memory gets is for the architect to state in model §4.4 first); after a dedupe merge, queue the survivor's re-appraisal, record its re-encounter use event and maintain `support_count` | notes 23, 24; found while verifying |
| F13 | **Done (round 23).** `entity_stats.interactions`, `feedback_pos` and `feedback_neg` from authored episode messages and captured feedback (by author), and `about`'s `last_feedback` | note 21 |
| F14 | **Done (round 23).** Hook captures through the server keep the engine's `meta.pending` and idempotent-replay markers | note 27 |
| F15 | **Done (round 23).** The self-report model label: an admin connection's `meta.session.model` splits the calibration statistics (model §4.3) | note 6 |
| F16 | **Done (round 23).** `about`'s read side effects: the `recalled` event and drill-down `opened` use events (ingestion §3.8) | found while verifying |
| F17 | **Measured in round 23: the gate fails by 0.7 point, defaults unchanged.** Measure A1b-2's "S3 with `R` and `I` ≥ without − 1 point" on the S3 corpus (the bench's `ni=1`, `nr=1` levers for the S3 run), and record it in evaluation §4.1 before the P1b exit | found while verifying |
| F18 | **Done (round 23).** Remove the stale weak-seed `SPEC:` comment in `read/recall/mod.rs` | the sweep |

Round 19's follow-ups after P1b: F2 (`bbc702f`), F3 (in the same commit) and F8 (`f5ad319`) are
done, and F4 in round 22 (what stays unexported is listed with its reason in storage §14); F7 and F9
stay open.

### Owner items from round 21

| Item | Recommendation |
| --- | --- |
| The reference runner (P1a's D2, deferred until after P1) | Needed now: A1b-5's block-level power-loss test cannot run on the shared VM (no device mapper), and the fleet, capacity and fsync-bound budgets are judged there. The P1b exit waits for it |
| Re-embedding after a model change (server and CLI §9.4) was never placed in a P1b package | P2: the default model does not change within the MVP; until then `model use` switches the model without re-embedding and says so (`agents_queued: 0`) |
| `R` and `I` on LongMemEval: -1.2 points of turn R_all@5 and -0.5 of NDCG@10, where neither has its evidence (no use events, no outcomes) | Keep both on as designed (within A1b-2's 1 point of NDCG@10); confirm on the S3 corpus (F17) before the P1b exit. D8's paid QA check stays off |
| Claude Code's hook payloads and versions (1.0.38, 2.0.0 for `PostToolUseFailure`) are from the documentation, not a real install | Confirm in dogfooding on a developer machine with `setup --harness claude-code`; adjust the adapter and the version gates in a patch if they differ |

### Document changes (round 21)

| File | Change |
| --- | --- |
| [agent-memory-model.md](agent-memory-model.md) | Status; §4.2 sources by connection, the first-success row, evidence in the detail; §4.3 the inflation baseline (AM-ADR-84), calibration as built; §4.4 the valence sums, re-appraisal and the D6 backfill as built; §4.5 the `surprise` label (AM-ADR-83), emotion storage; §4.6 archiving as built (AM-ADR-89), `I` without evidence; §6.1 use events as built; §6.2 the decay sweep; §8.5 revert (AM-ADR-86), removal reasons, suppression |
| [agent-memory-recall.md](agent-memory-recall.md) | Status; §1 the side effects built; §2.1 no dictionary cache; §2.2 `.` built; §2.3 weak seeds as built; §3.1 archived details, the episode generator's authors; §3.2 `R` and `I` as built, B10; §9 SELF as built; §10 RELATIONSHIP and EVIDENCE as built; §15 spotting |
| [agent-memory-ingestion.md](agent-memory-ingestion.md) | Status; §3.5 always-accepted captures; §3.8 side effects as built; §4 authors (AM-ADR-85), capture trust, hook source kind `hook`, the adapter's segment and patterns, the lost replay markers; §6 spotting; §12 the sleep cycle as built; §14.1 forgetting a person as built (AM-ADR-87) |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | Status; §4 fan-out and hook trust; §5 `conflict` for revert; §8.5 `reflect` as built; §8.6 forgetting a person; §8.12 capture as built; §8.14 `feedback`; §8.15 identity as built; §8.16 `agent export`'s events, `entity link`'s event; §10 the outbox gaps. §14 unchanged |
| [agent-memory-storage.md](agent-memory-storage.md) | Status; §5 the registry's agent ids and changes, the port as P1b built it; §7.4 the emotion columns, `appraisal_backfill`; §11 the entity dictionary and session focus |
| [agent-memory-access.md](agent-memory-access.md) | Status; §2.1 admin fan-out and hook trust as built |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | Status; §4.3 `tls_rotate_window_s`; §8.1 harness hooks and `setup --harness` as built (new); §9.4 re-embedding still not built; §10 the configuration file as built (AM-ADR-88) with the applied and not-applied keys |
| [agent-memory-architecture.md](agent-memory-architecture.md) | Status; §8 B9's provisional capacity readings; §12 `tls_rotate_window_s` and the file as built |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | Status; §3 and §4 the inflation baseline; §4.1 the P1b subsets as built; §4.2 the second calibration; §5 the block-level, fleet and capacity benches; §6.2 B10's LongMemEval results with `R` and `I` |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md) | Status; §4 the phase table (P1a done, P1b features complete), P1a and P1b status |
| [plans/p1b.md](plans/p1b.md), [plans/p1a.md](plans/p1a.md) | P1b status per package, B1 and B2 as built, D6 built; P1a done |
| [README.md](README.md), this file | Status, document rows, current decisions, round 21 |

## Round 20 (2026-12-08): P1a closeout

Small fixes found by the P1a exit bench (A13), the dogfood runbook and the round 19 follow-ups. Code
changes, one commit each, no IDL change.

- **Readers per store 2 to 4** (storage §7.2). Four sandboxes recalling on one agent got `busy` in
  about 6.5 % of calls with 2 readers, none with 4 (A13). The process-wide pool stays `max_open / 2`,
  so the descriptor formula `5 × max_open + 2 × (max_open / 2) ≤ RLIMIT_NOFILE − reserve` is
  unchanged. A reader timeout now answers "no read connection free within 100 ms; retry" (it was
  mapped to "the agent's writer lane is full").
- **Fusion reserve** (architecture §8 and §12, recall §3.5): 15 to 4 ms as A13 set it, so the cut-off
  is 76 ms; fuse + pack measured p99.9 2.2 ms.
- **F1, AM-ADR-79 enforced on the server**: agent ids are `[A-Za-z0-9_-]`, 1 to 128 bytes in
  `agent create`, enroll start with an agent id, the admin calls (`check_agent`: export, detach,
  import's header and `as_agent`, attach's `agent_id`) and attach (the store's own `agent_id`, refused
  before anything moves, new `StoreErrorKind::Invalid`). Answer `invalid_input` naming `agent_id`.
  Enroll `create` takes a handle (`[a-z0-9-]`) and generates the id (`agt_<ulid>`), so it already
  complied. `agent delete` keeps its length-free lookup, so an agent created before the grammar
  can still be deleted.
- **`login` with a revoked device**: it asks the server with the device's own key; the revocation
  answer on `Hello` ("the credential has been revoked", or an unknown credential) clears the stale
  key, device id and cached tokens and enrolls again. An unreachable server, or a proof refused for
  another reason (clock outside the window), leaves the files alone.
- **Service admin key without `AGENT_MEMORY_SERVER_ID`**: the id is learned from an anonymous
  `whoami` on the pinned connection, as `agent move` does; the variable stays an override.
- **F5, F6**: the housekeeping thread sweeps the data root hourly and at start: `uploads/*.part` and
  `*.export` and `imports/` files older than 24 hours, `trash/` archives older than 30 days (an
  archive's age is its directory's mtime, set when `agent delete` moves it). `agent delete --purge`
  removes the `trash/<location>.<created_at>` archive too. The registry row of a swept archive stays
  `archived`.
- **`tls rotate` twice**: refused within 24 hours (`AGENT_MEMORY_TLS_ROTATE_WINDOW_S`) with
  `conflict`, "clients pinned to the previous key will fail; update identity-file pins first", unless
  `--force`, an additive IDL field `TlsRotateInput.force = 1` (a first build sent the flag as a
  reserved idempotency key; replaced before merge, since a replayed key could return the earlier
  answer without rotating); the last rotation's time is `server/tls-rotated-at`. Runbook and server
  and CLI §4.3 updated.

## Round 19 (2026-12-08): specs in line with P1a as built

A docs round, no code. P1a is merged into `eval-first-build` except A13 (A1-A12 and A14; A11 in two
parts, `agent delete` at `83da412` and the rest at `0764b02`), together with the fixes of
[audit 1](plans/audit-1.md). The builders and the audit fixer reported 35 `SPEC:` notes, places
where the code took a reading the specs do not state or where the specs had become wrong; the
coordinator added A11's notes; and a sweep of the code's `// SPEC:` comments (`grep -rn "SPEC:"
crates apps`) found the readings of P0 and of the improvement cycles I1-I3 that no round had folded
yet (round 17 deferred the I1-I3 ones until I3 merged). Each note was checked against the code on
`1470dbb` (A11 against `0764b02`, read only) before its spec was changed. The IDL (interfaces §14) is
unchanged: what would need it is a follow-up. No requirement change.

### Where each note went

P1a builders' and audit fixer's notes (the coordinator's list, numbered as reported):

| # | Note, as verified | Where |
| --- | --- | --- |
| 1 | Connection limits: 1,024 live connections, 64 per TLS peer IP (`serve --max-connections`, `--max-connections-per-ip`, 0 = no cap), closed at accept; one 10 s deadline from accept through the TLS handshake to the first `Hello` (a handshake not done is dropped silently; a connection without `Hello` gets `GoAway{"hello_timeout"}`); `deadline_ms` clamped to 1 h; calls held before `Auth` count against the 64 in flight, beyond which they get `busy` | architecture §12 `[server]`; server and CLI §4.2, §10; protocol §4, §6 (diagram), §7.4, §9, §10, §11; interfaces §3.1 |
| 2 | `ReadTxn::job_payload`, `WriteTxn::set_job_payload`: an extraction claim's ref mapping in `store_meta` under `job_payload:<job rid>`, with the lease; cleared on finish, re-claim, release, requeue and the purges | storage §5, §7.4; ingestion §5 |
| 3 | `extract submit` answers `conflict` `stale_refs: …` (field `job`, hint "claim the job again") when the local ids no longer resolve; the job is released in the same transaction, as a failed attempt | interfaces §5, §8.17; ingestion §5, §10 V7 |
| 4 | Spool replay: only `invalid_input`, `forbidden`, `conflict` reject a record; others keep it; `busy`, `unavailable` (and `unauthenticated`, a transport failure) end the pass | server and CLI §7 |
| 5 | A service key's id comes from `<keyfile>.id`, written by `init --service-admin`; `AGENT_MEMORY_ADMIN_KEY` names the key file (the id from `<path>.id`, else the file's `adm_…` name) | access §6.5; server and CLI §10 |
| 6 | Registry v2 also adds `enrollments.admin_key`, `credential_id`, `agent_result` and `auth_log_at`; a v1 `polkit` or `unprotected` row fails the copy's CHECK and the migration is refused | storage §7.5 |
| 7 | Self-approval is told apart by the connection: an owner key approving an enrollment started on the same connection is `enroll_auto`; any other approval is `enroll_approved` | access §6.3 |
| 8 | Unix-challenge proofs sign `agent-memory-auth-unix/1`; TLS-exporter proofs keep `agent-memory-auth/1`; the server picks the label by transport | access §6.4 (canonical-bytes table); protocol §7.3 (label row), §7.4, §7.6 (diagram), §11 |
| 9 | Before writing anything the CLI requires the socket's peer uid to be its euid and the socket's directory its own and `0700` (`wrong_server` otherwise); identity files name only `unix:default` or `unix:/absolute/path`; without `XDG_RUNTIME_DIR` on Linux the default socket is `$TMPDIR/agent-memory-<uid>/agent-memoryd.sock` (the note left the hyphen out of the program's name; the code's name is `agent-memoryd.sock`) | access §3.1, §6.4, AC-1, AC-7; server and CLI §4.1; protocol §7.4 |
| 10 | An archived agent's credentials are revoked first, so its tokens answer `unauthenticated`; an admin call naming it answers `not_found` | storage §12; interfaces §8.16 |
| 11 | One id grammar for agent and server ids, `[A-Za-z0-9_-]`, 1-128 bytes, the server enforcing it too: **AM-ADR-79** (decision); the server still accepts any id without whitespace: code follow-up | access §3.1, AC-1; storage §2.3, §7.5; interfaces §8.16, §12.3; architecture §2 |
| 12 | Archive moves the store to `trash/<location>`, or `trash/<location>.<created_at>` when that name is taken; attach reads the store's own `store_meta`, so either name restores | storage §2.2, §12 |
| 13 | Admin tokens are never returned in `HelloOk.grant`: an admin key's proof authenticates only the connection that proved it | access §6.4, §6.5, AC-10; protocol §4, §7.6 (diagram) |
| 14 | Five wrong user codes lock approvals for 5 minutes (`busy`, audited `enroll_wrong_code` and `enroll_locked`; in memory). Token cache: `@u` keyring with a timeout of the token's remaining life, a `0600` file under `$XDG_RUNTIME_DIR/agent-memory/tokens/` otherwise, none without it; `AGENT_MEMORY_KEYRING=off`; admin tokens are never cached (there is none on the client) | access §6.3, §6.4; server and CLI §10 |
| 15 | `tls rotate` swaps the running listener's certificate, promotes next, mints a new next, returns the pins, audits `tls_rotated` | server and CLI §4.3; access §9 |
| 16 | Back-pressure counts memories still in the pipeline (`meta.pending`), not jobs | ingestion §3.5; interfaces §3.2 (`pipeline_backlog`) |
| 17 | The recall deadline counts on the monotonic clock from the engine dispatcher's receipt (`Ctx.started`), not the virtual clock. Verified more precisely than the note: it starts at dispatch, after any wait for a worker, which is not counted | recall §3.5 |
| 18 | `recall.graph_waits_for_vector` (default false); the harnesses set it true with `deadline_ms = 10000` | recall §3.5; architecture §12 `[recall]`; evaluation §2 |
| 19 | `Embedder::query_cut`: words by default, tokenizer tokens for Granite, the cache keyed by blake3 of the cut token ids; the per-agent query cache keeps 1,000 vectors with LRU eviction | recall §3.5; storage §11; implementation plan §2.2 |
| 20 | `note set\|clear` with `if_etag` is checked against the etag committed when the commit starts; appends merge; a stale one is skipped and reported as `<scope>:<section>` in `conflicts` | interfaces §8.10 |
| 21 | A note call without `meta.session` is the session `cred:<credential>` | interfaces §8.10 |
| 22 | An idempotency key reused after 24 h is cleared (`clear_idempotency`) before the new row | ingestion §3.7; storage §5 |
| 23 | The memory backend's dead-job purge reads `next_attempt_at` for `created_at` | storage §9 |
| 24 | A post-commit read failure is a warning (`status_unavailable`), never an error | interfaces §3.2 (the word added; the IDL comment is a follow-up) |
| 25 | Pipeline work is queued only for the agent the engine authorized | server and CLI §3 |
| 26 | `forget --agent-wide` (`purge_all_content`) deletes all content and the resident index entries; the self node, sessions, `ops_log` and events remain; tombstones for memories, episodes, watchpoints | interfaces §8.6; storage §5 |
| 27 | Recall timing on the loaded 4-core VM (provisional): the query embedding's forward pass misses the 65 ms cut-off; lexical, the query pool, the code scan and fusion are not the cause; experiment flags `embed_first`, `lexical_max_terms`, off | recall §15; evaluation §5; architecture §12 `[recall]` |
| 28 | `FleetPlan`: the largest `max_open` with `5 × max_open + 2 × (max_open / 2)` within the budget (the written formula was circular) | storage §7.2; architecture §12 `[stores]` |
| 29 | Idle clock from the first sweep for an untouched handle; mmap on a store's second use; prefetch through a server hook | storage §7.2 |
| 30 | Design B `files` mode on macOS uses `sync_data` (`F_FULLFSYNC`) per file, the rounds mode not built; `syncfs` refused unless the data root is its own file system; A stays the default (provisional, D2) | storage §7.3; evaluation §5 |
| 31 | Download: `https://` mirrors only (loopback `http://` for tests); `--from` a directory or an uncompressed tar; the cache directory named by the weights' blake3; `model use` queues no re-embedding (P1b); `model gc` keeps only the active model; `vector_wait_ms` not built (**AM-ADR-81** withdraws it); embedder states `Missing`, `Downloading` | server and CLI §6.2, §9.3, §9.4; interfaces §3.2 (`vector_unavailable`); implementation plan §2.2 |
| 32 | Settings not in a settings file: `AGENT_MEMORY_DURABILITY_MODE`, `--download` / `AGENT_MEMORY_MODEL_DOWNLOAD`, `AGENT_MEMORY_MODEL_MIRROR`. Verified wider: the server reads no configuration file at all, only `server/settings.json` (listeners), flags and these variables | architecture §12 (as built); server and CLI §10 (table); storage §7.3 |
| 33 | Background migrator and idle close on a housekeeping thread every 30 s | storage §7.2; server and CLI §3 (the remark that a second call from the scheduler is harmless is an implementation note, not folded) |
| 34 | The frequent-term shape passes at the lexical limit of 50 (-0.38) and fails at 10 (-1.60): the limit must not drop below 50, **AM-ADR-82** | recall §3.1; storage §10.3; evaluation §5 |
| 35 | A12 corpora: 17 empty NQ passages stored as their title; passages over 2,000 characters clipped | evaluation §5 (with A12's results: recall@50 0.989 / 0.985 at 100k, A1a-8 and A1a-3's NQ part met) |

A11's notes (sent by the coordinator; numbered here A11-a to A11-j):

| # | Note, as verified on `0764b02` | Where |
| --- | --- | --- |
| A11-a | The `link` record's link type is `"link": "SUPPORTS"`, `type` is the record type (the example had two `type` keys); new record types `supersede`, `evidence`, `space`, `vector` | storage §14 (example rewritten to the records as built) |
| A11-b | Records go out in row-id order; `supersede` pointers in a links section after all memories; signals in their own section | storage §14 |
| A11-c | Not exported (the port's model lacks them): sources and chunks, core memories, the identity log and lineage, the forget log, epochs, activation and uncertainty columns, events, `entity_stats`, episode message authors and spans, note deltas: a known gap, follow-up | storage §14 |
| A11-d | `agent export --since` answers `unsupported`; no gzip | storage §14; interfaces §8.16 |
| A11-e | `Backend::attach` returns `StoreRecord` | storage §5 |
| A11-f | Attach never re-embeds; after an import a `reembed` job is queued for memories past `encoded` without a vector in the active space | storage §12, §14; interfaces §8.16 |
| A11-g | Vectors are imported only for the server embedder's space, a space the store has, or (no embedder) the stream's own, which is adopted | storage §14 |
| A11-h | Upload chunks 1 MiB, export chunks 256 KiB, upload ids `up_<32 hex>`, `<root>/uploads/`, `<root>/imports/`; stale `.part` files never swept (follow-up) | storage §2.2, §14; interfaces §8.16 |
| A11-i | `agent move --to` takes `--to-pin` and `--to-server-id`; the id is learned from an anonymous `whoami` | access §7 |
| A11-j | An import into a missing agent creates the store with no self node (the stream's becomes it, or one is added at the end); an existing self node takes the stream's | storage §14 |

Notes from earlier phases and from the sweep of the code's `SPEC:` comments:

| From | Note | Where |
| --- | --- | --- |
| P0 | The device id in `<agent id>.device` next to the key; new keys under `keys/pending/` | access §6.2 |
| P0 | The last-used hint keyed by the first 16 bytes of SHA-256 of the repository root (the CLI has no blake3), at most 200 entries | access §4 |
| P0 | `[profile.cli]` (`cargo build --profile cli -p agent-memory`) and P0's measured CLI: 1.49 MB, 19 linked crates, `recall` 1.33 / 1.72 ms (Unix socket) and 2.20 / 2.67 ms (TLS) | server and CLI §11 |
| I2, I3 | The `conversation` extraction prompt beside §7.3's `agent` prompt: **AM-ADR-80** | ingestion §7.3; architecture §12 `[worker]` |
| I3 | V10 dates an event left on the episode's day by the one earlier day its text names (`date_events`, on) | ingestion §10 |
| I2, I3 | V12 drops a bad structural triple and keeps the memory; synonyms read as registered predicates | ingestion §10 |
| I3 | `LIVES_IN`, `WORKS_AT`, `WORKS_AS` registered with cardinality `one`, and their synonyms; `NAMED`, `HAS_BIRTHDAY` left out | storage §3.3 |
| I1, I3 | `RecallTuning`: session diversity, time-aware ranking, advice requests, neighbours, the facts generator, all off by default; `supersede_extracted` on | recall §3.6 (new) |
| E1b (`recall/mod.rs`, `entities.rs`) | Weak seeds (workspace, session focus) and `.` still wait for the workspace root: no P1a package built them, though recall §2.2-§2.3 said P1a | recall §2.2, §2.3; follow-up |
| Found while verifying | `meta.warnings` words in the code but not in the closed list: `status_unavailable` (24) and `dead_jobs` (`status`) | interfaces §3.2; IDL comment follow-up |
| Found while verifying | `auth_log` events beyond the documented list (`enroll_wrong_code`, `enroll_locked`, `admin_key_added`, `admin_key_revoked`, `tls_rotated`, `agent_archived`, ...) | storage §7.5; access §6.7 |
| Found while verifying | The trash is not swept after 30 days, and `agent delete --purge` removes `trash/<location>` but not a suffixed archive | storage §12; follow-up |

The other `SPEC:` comments in the code were folded in rounds 13 to 16 (E0, E1a, E1b, E2) and need
nothing more. None of the notes was rejected; two were corrected while verifying (9's socket name,
17's starting point) and one remark was not spec material (33's double call).

### New decisions AM-ADR-79 to 82

**AM-ADR-79 One grammar for agent and server ids** (the recommended reading of note 11; amends
AM-ADR-25's "opaque" and AM-ADR-40's identity file). *Context*: an id names key and device files on
every client (`keys/<server id>/<agent id>.key`), and a committed identity file is shared input, so
the CLI restricts ids to `[A-Za-z0-9_-]`, 1 to 128 bytes (audit finding 14), while the server's
`agent create` accepts any id without whitespace: an agent the server creates could be one no CLI can
use. *Decision*: one grammar, `[A-Za-z0-9_-]{1,128}`, for agent ids everywhere the server takes one
(`agent create`, `enroll start` with `create`, `agent import`'s header and `as_agent`, `agent attach`)
and for server ids; still opaque to the engine. Generated ids (`agt_`, `srv_`, `dev_`, `adm_` with a
ulid) already fit. *Alternatives*: keep the server permissive and escape ids into file names on the
client (two spellings of one id, and every other client must escape the same way); a stricter
grammar (lower case only) that `agt_<ulid>` would have to change for. *Consequences*: Agentic Org
derives member agent ids such as `agentic-org-member-<uuid>` instead of `agentic-org:member/<uuid>`
(interfaces §12.3; the identity `agentic-org:member/<uuid>` stays an entity identity); the server's
check is a code follow-up; nothing is released, so no store holds an id outside the grammar.

**AM-ADR-80 Extraction prompt profiles** (the open choice of round 17, as recommended). *Context*:
ingestion §7.3 has one prompt, written for an agent that works on a project; on conversations between
a person and an assistant it extracted generic assistant knowledge, missed what the person said about
themselves, left entities empty and never dated events (I2). *Decision*: two named profiles of
`episode-extraction/1` with one schema: `agent` (§7.3, the default) and `conversation` (I3's text,
ingestion §7.3); the worker chooses (`[worker] prompt_profile`); `conversation-i2` is a bench-only
replay profile. *Alternatives*: replace §7.3 for personal agents (loses what works for project
agents); one prompt with both sets of rules (longer, and each kind of agent pays for the other's
rules). *Consequences*: choosing the profile per agent rather than per worker waits until the server
hosts the worker (owner decision D3; P2); prompt changes are recorded with their profile, since the
extraction cache keys hash the prompt text.

**AM-ADR-81 No `vector_wait_ms`: recall degrades at once until the model is ready** (amends
AM-ADR-35's degraded mode and server and CLI §6.2). *Context*: §6.2 let recall wait up to 1,000 ms
for a loading model; round 18 bounds recall at 80 ms (AM-ADR-78), and A5 built no wait. *Decision*:
while the model is missing, downloading or loading, recall runs lexical + graph at once and says so
in `meta.degraded`; `embedding.vector_wait_ms` is withdrawn. *Alternatives*: a wait capped at the
cut-off (65 ms; it would make every call during a download slower for a branch that will not be
ready); keeping 1,000 ms (breaks the deadline). *Consequences*: none for the build; the
configuration loses the key.

**AM-ADR-82 The lexical candidate limit stays at 50 or more** (from note 34; constrains AM-ADR-67's
frequent-term shape). *Context*: the frequent terms are scored on the candidates the rarer terms
bring; A12 measured the shape against the unwindowed one on the pinned NQ subset at -0.38 points of
NDCG@10 with 50 candidates and -1.60 with 10. *Decision*: recall asks the lexical generator for at
least 50 candidates whatever its own `limit`; a smaller answer is cut from the fused list.
Experiments that cut lexical work (`lexical_max_terms`, a pruning engine) keep the 50.
*Alternatives*: a limit scaled to the request (fails the gate for small `limit`s). *Consequences*:
recall §3.1 and storage §10.3 state the floor; A1a-3's NQ gate is read at 50.

### Follow-ups for the code (for the coordinator)

| # | Follow-up | From |
| --- | --- | --- |
| F1 | **Done in round 20.** Enforce the id grammar on the server: `core/src/write/agents.rs::check_agent_id`, `server/src/admin_export.rs::check_agent`, `enroll start` with `create`, `agent import` (header and `as_agent`), `agent attach` (the store's `store_meta.agent_id`) | AM-ADR-79 |
| F2 | Read the configuration file of architecture §12 (keeping the P1a variables as overrides) instead of only `server/settings.json`, flags and variables; drop `vector_wait_ms` from any parser | note 32, AM-ADR-81 |
| F3 | Next IDL round (comments only): `ResponseMeta.warnings` gains `status_unavailable` and `dead_jobs`; `degraded`'s comment can say that a missing model is `vector_unavailable`. Interfaces §14 was left alone in this round | note 24 |
| F4 | Export the tables of storage §14's known gap (sources and chunks, core memories, the identity log and lineage, the forget log, epochs, activation and uncertainty, events, `entity_stats`, message authors and spans, note deltas), with port additions, as their features land and before A1a-5 is claimed for stores that hold them | A11-c |
| F5 | **Done in round 20** (hourly sweep after 24 hours, not 7 days). Sweep stale upload `.part` files and abandoned import checkpoints (for example in the hourly purge, after 7 days) | A11-h |
| F6 | **Done in round 20.** Sweep `trash/` after 30 days; make `agent delete --purge` remove a suffixed `trash/<location>.<created_at>` too | found while verifying |
| F7 | Measure, in A13, the time a call waits for a worker before dispatch; if it matters, start recall's deadline at the frame read rather than at dispatch | note 17 |
| F8 | Recall's weak seeds (workspace, session focus) and `.`: place them in a package (recommended: P1b's B2) | recall §2.2-§2.3 |
| F9 | `agent export --since` (incremental export), with the Postgres layouts (P4) | A11-d |

### Owner items from round 19

| Item | Recommendation |
| --- | --- |
| Agentic Org's member agent ids must change grammar (AM-ADR-79) | Use `agentic-org-member-<uuid>`; the member's identity stays `agentic-org:member/<uuid>` in the graph. Relay to the Agentic Org repository with P3a |
| Where the weak seeds land (F8) | P1b, with B2's mention spotting |

### Document changes (round 19)

| File | Change |
| --- | --- |
| [agent-memory-access.md](agent-memory-access.md) | Status; §3.1 the id grammar and socket URLs; §4 the SHA-256 last-used hint; §6.2 the device id file; §6.3 the lockout and how self-approval is recognised; §6.4 the Unix-socket client rules, the Unix proof label, the token cache as built; §6.5 admin tokens never returned, `AGENT_MEMORY_ADMIN_KEY` and `<keyfile>.id`; §6.7 the audit events; §7 `agent move`'s flags; §9 `tls rotate`; AC-1, AC-7, AC-10 |
| [agent-memory-protocol.md](agent-memory-protocol.md) | Status; §4 `HelloOk.grant` and `GoAway hello_timeout`; §6 the lifecycle diagram (caps, the `Hello` deadline); §7.3 the label row; §7.4; §7.6 the admin-key diagram (no grant); §9 connections, the `Hello` deadline, the deadline clamp; §10; §11 |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | Status; §3.1 the deadline clamp; §3.2 `vector_unavailable`, `pipeline_backlog`, `status_unavailable`, `dead_jobs`; §5 `stale_refs`; §8.6 agent-wide purge; §8.10 notes; §8.16 the id grammar, archived agents, export, upload, import, attach; §8.17 `extract submit`; §12.3 Agentic Org's agent ids. §14 unchanged |
| [agent-memory-storage.md](agent-memory-storage.md) | Status; §2.2 trash names, uploads, imports; §2.3 the id grammar; §3.3 `LIVES_IN`, `WORKS_AT`, `WORKS_AS` and synonyms; §5 the port as built (`attach` → `StoreRecord`, job payloads, A10's and A11's methods); §7.2 `FleetPlan`, mmap, idle clock, prefetch hook, housekeeping; §7.3 design B as built and the bench; §7.4 `job_payload` keys; §7.5 registry v2 columns, `auth_log` events and index; §9; §10.3 A12's results and the lexical floor; §11 the query cache; §12 archived agents, trash, attach; §14 export and import rewritten as built |
| [agent-memory-recall.md](agent-memory-recall.md) | Status; §2.2-§2.3 weak seeds not built; §3.1 the lexical floor; §3.5 the deadline's clock, `graph_waits_for_vector`, `query_cut`, the LRU cache; §3.6 the improvement cycles' levers (new); §15 the timing finding |
| [agent-memory-ingestion.md](agent-memory-ingestion.md) | Status; §3.5 memories, not jobs; §3.7 key reuse; §5 job payloads and `stale_refs`; §7.3 prompt profiles; §10 V7, V10, V12 |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | Status; §3 the worker pool, housekeeping, authorized queuing; §4.1 the default socket; §4.2 connection limits; §4.3 `tls rotate`; §6.2 no `vector_wait_ms`, the model states; §7 spool replay; §9.3 mirrors, `--from`, states; §9.4 `model use` and `gc` as built; §10 the CLI variables and the server settings as built; §11 `[profile.cli]` and P0's measurements |
| [agent-memory-architecture.md](agent-memory-architecture.md) | Status; §2 the id grammar; §12 the connection keys, `max_open`, no `vector_wait_ms`, the `[recall]` flags, `prompt_profile`, and what P1a reads instead of the file |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | Status; §2 deterministic recall; §5 the timing harness, the pinned corpora and A12's results, the durable-commit bench's first run |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md) | Status; §2.2 the `Embedder` port; §4 the phase table (P0 done, P1a in progress), E1's pending gates met, P1a status |
| [plans/p1a.md](plans/p1a.md), [plans/p0.md](plans/p0.md) | P1a status per package (all merged but A13); P0 done |
| [plans/audit-1.md](plans/audit-1.md) | A status column: every finding fixed, with its package; 15's pipeline thread replaced by A2's pool |
| [fixtures README](../crates/agent-memory-testkit/fixtures/README.md) | The S10 paragraph without polkit (round 18's open item) |
| [README.md](README.md), this file | Status, document rows, current decisions, round 19 |

## Round 18 (2026-12-08): access by credential only, and recall within 99 ms from a sandbox

Two owner messages, one round. P0 has merged into `eval-first-build` (`a12743b`); the IDL change
below was regenerated into `proto/` and the generated code, and the three P0 crates were brought in
line (no commit by the architect; the coordinator commits after review).

### Owner decision: the memory cares only what a credential may do to it

> "the memory does not care about the agent access, just the agent access in relation to it"

agent-memoryd has no concept of OS users, sessions or passwords. It enforces one thing: what the
credential on a connection may do to memory (an agent credential: its own agent's memory; an admin
credential: everything), and records it. Keeping agents apart on a machine is the host sandbox's
job, or the owner's (a server and its key under another OS user). Decisions:

| # | Decision | Replaces |
| --- | --- | --- |
| D5 | **Resolved: no polkit check.** Admin is whoever holds an admin credential: the **owner admin key**, a P-256 key file (`0600`, the S-5 format) created by `agent-memoryd init` at `$XDG_CONFIG_HOME/agent-memory/keys/<server id>/<adm id>.key`, or a host's **service admin key** in its private directory. An admin token comes from the key's proof (5 minutes, this connection, never cached). Every admin action is in `auth_log` with the credential id and kind. FIDO2 admin keys stay a later, optional hardening (P2 or later), one line in access §6.5 | The polkit password check and its hardening (subject, graphical-session rule, action defaults, `PR_SET_DUMPABLE`, self-checks, `packaging/polkit`), `auth.admin_presence` with its `none` opt-in, the `polkit` and `unprotected` admin kinds, the four `admin_*` warnings of `status` |
| D7 | **Resolved: no Secret Service keystore.** On Linux the `0600` key file is the device keystore. The kernel `@u` keyring stays as the token **cache** (not a keystore). TPM unchanged (P2, in the helper) | The Secret Service in P1b after a soak test; P1b's B8 and A1b-6 |
| Peer uid | **Hygiene only.** The Unix socket still refuses a peer of another OS user, but the peer uid is never an access right: a token or key proof is required on every connection, the Unix socket included | Automatic enrollment by the peer uid with `single_user`: the CLI now approves its own request with the owner admin key (`enroll start`, `enrollment approve`, `enroll poll` on one connection, audited `enroll_auto`); without a readable admin key the request waits for an admin |
| Threat model | Access §8 opens with the principle: what the server enforces, what it does not, and who isolates agents (the host sandbox: it hides the key files, the data root and the Unix socket) | The polkit and presence rows |

### Owner requirement: recall within double-digit milliseconds from a sandbox

`recall` p95 ≤ 99 ms end to end, from the light CLI in a sandbox over `tls://` to a server on the same
host, at 10k and 100k memories, for any query up to 512 tokens; 1M under the deadline rule. Before
this round the budgets were server-side only (55 / 65 ms at 10k / 100k for ≤ 16 tokens, 90 / 100 ms
at 64 tokens, 110-130 ms at 1M) and a 64-token query alone could miss 99 ms. The figures it starts
from: TLS loopback per fresh process 2.17 / 2.83 ms p50 / p95 (S-1); the engine's search with the
query embedding cached 13 / 20 ms (E2, SQLite); the query embedding (S-2, `candle`, 2 threads)
26.2 / 34.0 ms at ≤ 16 tokens and 56.9 / 67.3 ms at 64.

| Part | Design | Where |
| --- | --- | --- |
| Deadline | Recall plans to `D` = `RequestMeta.deadline_ms` or `recall.deadline_ms` (**80 ms**); at the cut-off `D − 15 ms` (the fusion reserve, re-set from A1a-9) it fuses what is done | [recall §3.5](agent-memory-recall.md#35-deadline-driven-recall) |
| Late vector branch | Left out with `meta.degraded: ["vector_late"]` (a new word in the closed list); rules, lexical and graph are never cut; the late embedding still fills the query-embedding cache | recall §3.5, [interfaces §3.2](agent-memory-interfaces.md#32-response) |
| Query cap | The query is embedded from its **first 32 tokens** (`recall.query_embed_max_tokens`); lexical and spotting use the whole query. 32, not 64: about 45 ms p95 interpolated from S-2, so the vector branch (about 50 ms) fits the 65 ms cut-off; 64 tokens (67 ms) would not. `ort` (about 2× faster) lets the owner raise it to 64 | recall §3.5, [server and CLI §9.2](agent-memory-server-and-cli.md#92-runtime-decided-by-spike-s-2) |
| Budget | CLI ≤ 6 ms + sandbox hop ≤ 3 ms + server 80 ms + 10 ms margin = 99 ms; `vector_late` in ≤ 5 % of calls; at 1M the server waits for lexical + graph (≤ 80 ms) and is ≤ 100 ms (from 110 / 130), about 110 ms end to end, not gated | [architecture §8](agent-memory-architecture.md#8-performance-budgets), [server and CLI §11](agent-memory-server-and-cli.md#11-budgets) |
| Remote links | + 3 round trips per fresh CLI process (TCP, TLS 1.3, the call); sandboxes use a server on the same host. Later options: a persistent connection per sandbox, 0-RTT reads | recall §3.5 |
| Measurement | **A1a-9** (P1a, A13): the CLI in a network namespace and in a rootless container, fresh process, `tls://`, 500 calls per query-length class (≤ 8 to ≤ 512 tokens) at 10k and 100k: p95 ≤ 99 ms per class, `vector_late` ≤ 5 %. **P0 smoke**: 100 loopback calls, reported | [evaluation §5](agent-memory-evaluation.md#5-performance-benchmarks), [plan §4](agent-memory-implementation-plan.md#4-phases), [p0](plans/p0.md) |

### New requirement changes RC-71 and RC-72

| RC | Change | Supersedes | Source |
| --- | --- | --- | --- |
| RC-71 | **Access by credential only**: the server enforces only what a credential may do to memory; admin is whoever holds an admin credential (owner or service admin key), every admin action audited; no OS-level presence check; the peer uid is hygiene, never an access right; Linux device keys in the `0600` file, the `@u` keyring as a cache, TPM in P2; isolation between agents is the host sandbox's job | RC-57; RC-58 (FIDO2 becomes optional, later); RC-59's Secret Service part | Owner, round 18 |
| RC-72 | **Recall back to a sandboxed agent within 99 ms**: p95 end to end from the light CLI over `tls://` on the same host, at 10k and 100k, any query ≤ 512 tokens; recall plans to a deadline and says when the vector branch was late | Amends RC-5 (budgets now end to end for `recall`) and the round-5 and round-11 recall rows | Owner, round 18 |

### New decisions AM-ADR-77 and 78

**AM-ADR-77 The memory cares only what a credential may do to it** (supersedes AM-ADR-58; amends
AM-ADR-40, 59 and 60). *Context*: the polkit check stopped only an agent that did not know the
person's password, needed a root step, a graphical session and self-checks, and still left the
same-user agent able to read the store files; the Secret Service needed a D-Bus client and a soak
test to protect no more than the `0600` file against a same-user agent. *Decision*: the server knows
credentials, not OS users: an agent credential reaches its own agent's memory, an admin credential
(the owner admin key file from `init`, or a service admin key) everything; every admin action is
audited with the credential id and kind; no presence check; the peer uid is a hygiene check that
approves nothing, and automatic enrollment is the CLI approving its own request with the owner key;
on Linux the `0600` key file is the device keystore, the `@u` keyring a token cache, TPM in P2; FIDO2
admin keys are an optional later hardening. *Alternatives*: keep polkit as an optional extra (code,
packaging and a threat-model row for a knowledge check the owner does not want); a password set in
`agent-memoryd init` (a secret the person types into a terminal an agent can watch, with nothing
gained over a `0600` file); keep peer-uid auto-approval (an access right from the OS user, against
the principle). *Consequences*: whoever can read an admin key file is an admin, and the threat model
says so; isolation between agents on one machine is the host sandbox's job (hide the key files, the
data root and the Unix socket) or a separate OS user for the server; P1a loses A7 (3 days) and
gains the admin keys in A1 and the self-approval in A6; P1b loses B8; the IDL reserves the presence
fields (below).

**AM-ADR-78 Deadline-driven recall and the query cap** (amends AM-ADR-45's query budgets and the
round-11 recall rows at 1M). *Decision*: recall plans to a deadline (80 ms by default, or the call's
`deadline_ms`), fuses at the cut-off what is done, and leaves out a late vector branch with
`vector_late`; rules, lexical and graph are never cut; the query is embedded from its first 32 tokens;
the gate is end to end from a sandbox (A1a-9). *Alternatives*: wait for every generator (a 64-token
query misses 99 ms on `candle`); `ort` by default (fails the 350 MB RSS budget and brings a C++
library; kept as the owner's option, which also lets the cap rise to 64); a smaller cap such as 16
tokens (more queries lose meaning on the vector side for a few milliseconds); cutting lexical too (an
answer with no lexical list is worse than a slower one). *Consequences*: recall's latency no longer
depends on the query's length; at 1M recall is bounded by lexical + graph (≤ 100 ms server side);
the retrieval suites run with the cap and report any loss.

### IDL change (interfaces §14), exactly

Enum numbers are stable; removed values and fields are `reserved`. Protox compiles it and the codegen
`check` passes. Binary frames stay compatible (no number is reused), but **the I-4 compatibility gate
fails** (`crates/agent-memory-codegen/tests/compat.rs`), as §2.4 says it must for a removed field or
enum value within a major: it lists exactly the six removals below. The committed snapshot
`proto/snapshots/agentmemory-v1.0.descriptor.bin` was cut in P0 and equals the pre-round-18
generated descriptor; no release has shipped. **Decision needed** (coordinator or owner): re-cut the
pre-release v1.0 snapshot from the new descriptor (the owner asked for removal with reserved numbers,
and the new snapshot's reservations then guard the numbers), or keep the six as deprecated fields and
values until a v2 major. The architect did not change the snapshot.

| Message or enum | Change |
| --- | --- |
| `Hello` (frame) | `oneof auth`: `bool admin_presence = 4` removed; `reserved 4;` at message level (was the polkit check) |
| `HelloOutput` | `bool single_user = 8` → `reserved 8;` (the peer uid approves nothing) |
| `EnrollStartOutput` | `bool approved = 6` → `reserved 6;` (no automatic approval by the peer uid) |
| `KeyProtection` | `KEY_PROTECTION_SECRET_SERVICE = 4` → `reserved 4;` |
| `AdminKeyKind` | `ADMIN_KEY_KIND_POLKIT = 2` and `ADMIN_KEY_KIND_UNPROTECTED = 4` → `reserved 2; reserved 4;`; **new `ADMIN_KEY_KIND_OWNER = 5`**; `FIDO2 = 1` and `SERVICE = 3` kept |
| `ResponseMeta` | Comments only: `warnings` loses `admin_presence_bypassed`, `admin_presence_weak`, `admin_presence_unavailable`, `admin_unprotected`; `degraded` gains `vector_late` |
| `KeyProof` | Comments only: FIDO2 "a later option"; `key = 3` is "a device key or an admin key (owner or service)" |
| `RequestMeta.deadline_ms` | Unchanged; interfaces §3.1 adds that `recall` plans to it |

### Code brought in line (P0 crates, at the coordinator's request)

Codegen regenerated (`proto/agentmemory/v1/{access,common,frame,host}.proto`, the generated types,
descriptor and CLI tables); `agent-memory-codegen check --root <this checkout>` passes (the
`target/` directory is shared with another worktree, so a codegen binary built there checks that
tree unless `--root` is given). In
`agent-memory-server`: the `AdminPresence` arm removed from `conn.rs`; `single_user` no longer sent
in `HelloOutput` and `approved` no longer set in `EnrollStartOutput` (`ops.rs`); the owner key from
`init` and an admin key enrolled with target `admin_key` stored as kind `Owner` (were `Service` and
`Fido2`); tests updated (`protocol.rs`, `flows.rs`, `access.rs`). In `agent-memory-cli`: the Secret
Service arm removed (`account.rs`). `agent-memory-platform` needed nothing. The tests of the server,
CLI, platform, proto, the apps and the testkit pass; codegen's pass except the compatibility gate
(above).
**Behaviour gap left for P1a**: the server still approves an enrollment automatically over the Unix
socket for its own OS user with `single_user` (the client sees it at its first poll); A6 replaces it
with the owner-key self-approval (the `ops.rs` comment says so).

### Packages after the round

| Plan | Packages | Size |
| --- | --- | --- |
| [P1a](plans/p1a.md) | A1 credentials in `registry.db` **with service admin keys, `admin key add`, the audit and registry v2** (3 days, from 2); A2 (3); A3 (3); A4 (3); A5 (3); A6 enrollment **with the owner-key self-approval**, `login`, keyring cache (2.5, from 2); ~~A7~~ withdrawn; A8 (1.5); A9 (3); A10 (3); A11 (4); A12 (1.5); A13 with **the sandbox latency bench** (3.5, from 3); **A14 deadline-driven recall and the query cap** (2, new) | about 36 builder-days (from 35). Tracks: access and admin API A1 → A6 → A8 → A11 (11); engine A2 → A9 → A10 → A14 (11); storage and model A3 → A4 → A5 → A12 (10.5); A13 last |
| [P1b](plans/p1b.md) | B1-B7, B9-B11; ~~B8~~ withdrawn | about 30.5 builder-days (from 32.5). Tracks: ranking B2 → B3 → B10 → B11 (11.5); graph and identity B5 → B6 → B7 (12.5); edges and fleet B4 → B9 (6.5) |

Acceptance ids: **A1a-9** new (P1a); A1a-7 now names AC-17 and "admin by credential only";
**A1b-6 withdrawn**; A2-7 is the TPM keystore only. Access tests rewritten: AC-5 (owner-key
self-approval, peer-uid hygiene), AC-10 (admin by credential only), AC-11 (keystores without the
Secret Service; TPM in P2), AC-13 (audit with credential id and kind), AC-16 (the token cache is a
cache; admin tokens never cached), AC-17 (admin key files, the one-shot recovery); the polkit and
Secret Service tests removed.

### Open items for the owner

| Item | Recommendation |
| --- | --- |
| ~~The I-4 compatibility gate fails on the round-18 removals~~ **Resolved (owner, 2026-12-08):** the pre-release `agentmemory-v1.0.descriptor.bin` is re-cut from the round-18 descriptor (nothing had been released; removed numbers stay reserved). The gate is green and guards every change from here | Done |
| Recall at 1M within 99 ms end to end | Not gated now: it needs lexical + graph ≤ 65 ms p95 at 1M (H16 is ≤ 70 ms); revisit with the pruning lexical engine or `ort` |
| The query cap | 32 tokens on `candle`; 64 if the owner selects `ort`. The retrieval suites report any loss |
| ~~The fixtures' README S10 paragraph still describes the polkit check and the opt-in~~ **Done in round 19** | Reworded for admin by credential only |

### Document changes (round 18)

| File | Change |
| --- | --- |
| [agent-memory-access.md](agent-memory-access.md) | §1 principle and rows; §5.1; §6.1-§6.5 rewritten for admin keys, no polkit, no Secret Service, peer-uid hygiene; §6.7-§6.9, §7, §8 (the principle), §9; AC-5, AC-10, AC-11, AC-13, AC-16, AC-17 |
| [agent-memory-protocol.md](agent-memory-protocol.md) | §1, §4 (Hello), §5.2 bytes (141-byte example), §7.5, §7.6 "Admin commands: a proof by an admin key" (new sequence diagram), §11 |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | §3.1 `deadline_ms` for recall; §3.2 the `admin_*` warnings removed, `vector_late` added; §5 `forbidden`; catalogue and §8.16 admin key rows; §14 IDL (above) |
| [agent-memory-recall.md](agent-memory-recall.md) | §3.1, §3.5 deadline-driven recall (new), §15 |
| [agent-memory-architecture.md](agent-memory-architecture.md) | Crates, helper and threat rows; §8 budgets (deadline rows, end to end, 1M by the deadline rule); §12 `[recall]`, `[auth]`, `[client]` |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | Authentication, listeners, §5, §8 `init`; §9.2 the query cap and `ort`; §11 the end-to-end recall budget |
| [agent-memory-storage.md](agent-memory-storage.md) | Registry DDL: `admin_credentials` v2 (kinds `owner`, `service`, `fido2`; key required), devices, enrollments and `auth_log` comments; §12.1 |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | S10 cases; §4.1 S10 P1a subset; §5 the sandbox recall bench and the 32-token embedding measurement |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md) | Layout, traits, unsafe list; §3 helper TPM only (FIDO2 later); §4 P0 (as merged, the smoke measurement), P1a (admin by credential, self-approval, deadline recall, A1a-9), P1b (no Secret Service, A1b-6 withdrawn), P2 (A2-7 TPM only); S-5 row; tests and risks |
| [plans/p0.md](plans/p0.md), [plans/p1a.md](plans/p1a.md), [plans/p1b.md](plans/p1b.md) | As in "Packages after the round"; D5 and D7 resolved |
| [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md) | RC-71, RC-72 |
| [README.md](README.md), this file | Status, document rows, current decisions, round 18 |

## Round 17 (2026-12-08): P1 implementation plans

While P0 (server, CLI, transport) and I3 (extraction fixes) are built by other agents, P1a and P1b
are planned so that they start the moment P0 lands. The plans are grounded in the built code
(`main`, `eval-first-build`, the P0 worktree and `docs/plans/i1-i3`), not only in the specs. No
code, migration or fixture was changed; no paid run.

| Plan | Content |
| --- | --- |
| [plans/p0.md](plans/p0.md) | The P0 brief mapped to the specs and acceptance ids; what the builder added beyond it (server-layer credential operations, one background pipeline thread, credentials in a JSON snapshot that P1a moves to `registry.db`); what the brief missed from the P0 spec (the I-4 compatibility gate, I-1 schemas, I-6 help and primer, `hello` and `schema`, SC-2, SC-5's one-shot forwarding, A0-3, A0-5, the improvement cycles' operations through the server) |
| [plans/p1a.md](plans/p1a.md) | Thirteen work packages, about 35 builder-days: A1 credentials in `registry.db`, A2 the background runtime and the rest of the write path, A3 the fleet store manager and background migrator, A4 durable-commit design B and its decision bench (LazyFS), A5 model download, A6 enrollment, `login` and the keyring cache, A7 the polkit password check, service keys and the opt-in, A8 host tokens, revocation and `tls rotate`, A9 notes and watchpoints, A10 `forget --subject`, `maintain`, the hourly purge, the outbox, `status` and shutdown, A11 the admin management API, A12 bench corpora and the pending E1 gates, A13 the exit through the server and dogfood. Three tracks: access (A1, A6, A7, A8), engine (A2, A9, A10, A11), storage and model (A3, A4, A5, A12); A13 last. No migration and no IDL change expected |
| [plans/p1b.md](plans/p1b.md) | Eleven work packages, about 32.5 builder-days: B1 the P1b fixture files and trace-schema additions, B2 mention spotting and appraisal, B3 activation, decay, tiers and read side effects, B4 capture beyond episodes, the harness adapters and `setup --harness`, B5 rules by key and `entity link`, B6 identity admin, the self-model and `about`'s relationship and appraisal sections, B7 forgetting a person, B8 the Secret Service keystore, B9 the fleet bench, engine capacity and `dm-log-writes`, B10 the fusion recalibration with `R` and `I` (retrieval only), B11 recall's episode generator and RELATIONSHIP lines. Three tracks: ranking (B2, B3, B10, B11), graph and identity (B5, B6, B7), edges and fleet (B4, B8, B9). No migration and no IDL change expected |

Shared-file rules for the builders' worktrees (both plans, §5): one `Cargo.toml` change (`ureq` in
the embedder's `download` feature, already pinned), others through the coordinator; append-only
route lines; each package's port methods in their own block, with their conformance cases and a new
store module per package; migration numbers assigned at merge, never in a worktree.

### Spec gaps found, and fixed

| Gap | Fix | Where |
| --- | --- | --- |
| Store schema version 2 (I2) and its port methods were only in the code | `episode_message_memories` and `memory_evidence` in the DDL and the table list; `episode`, `episode_by_id`, `evidence_of`, `evidence_in`, `leased_job`, `set_episode_state`, `put_evidence` and `renew_lease` (in place of `renew`) as built | storage §4, §5 |
| `maintain`, detach and attach had no port methods | `Backend::detach`, `Backend::attach`; `Store::check`, `backup_into`, `vacuum`; `WriteTxn::rebuild_derived`, `purge_expired` | storage §5 |
| Appraisal and decay had no read methods for their inputs | `ReadTxn::signals_of`, `self_report_stats`, `tier_due`; `WriteTxn::put_self_report_stats` | storage §5 |
| `forget --subject` answered `unsupported` though E1 built the link stage it needed | In P1a's scope (A10) | plan §4 P1a |
| `setup --harness` was in P1a, but the harness adapters it installs are P1b | Moved to P1b (B4) | plan §4 P1a, P1b |
| I-15 (read side effects) was gated in A1a-7, but read side effects are P1b | Moved to A1b-3 | plan §4 |
| Encode's mention spotting and novelty were deferred from E1 to no phase | P1b (B2) | plan §4 P1b |
| V19 waited for P2, but I2 brought extraction forward, so a person forget needs it now | P1b (B7) | plan §4 P1b |
| Recall's episode generator `E` and RELATIONSHIP lines: deferred to P1b by the code, named by no phase | P1b (B11) | plan §4 P1b |
| The outbox covered E1's events only | Every P1a change writes its event (A10) | plan §4 P1a |
| A1b-4 gated I-12 whole, but the event stream and its resume are P3b (A3-2) | A1b-4 gates I-12's outbox half (events in order); the stream half stays in A3-2 | plan §4 P1b |
| Two sections numbered 8.4 in the model | The second is §8.6 | model §8 |
| Pipes inside code spans split table cells in some renderers | Escaped in the round-12 row and the plans | REVIEW, plans |

### Larger gaps, not fixed in this round

| Gap | Proposal |
| --- | --- |
| **The background pipeline runtime.** The specs describe scheduling, rate limits and time-sliced maintenance, but the engine still runs the stages inline (`EngineConfig.inline_pipeline`) and P0 added one background thread | P1a A2 builds the scheduler and worker pool to the spec; the inline mode stays for the bench and tests |
| **The improvement cycles' `SPEC:` notes**, waiting for I3 to merge: a `conversation` profile of the extraction prompt beside ingestion §7.3; V10 dating an event left on the episode's day to the one earlier day its text names; V12 keeping the memory and dropping only a bad structural triple; `LIVES_IN`, `WORKS_AT` and `WORKS_AS` registered with cardinality `one` and synonyms read as them (`NAMED` and `HAS_BIRTHDAY` tried and left out); I3's facts generator; I1's `RecallTuning` levers (session diversity, time-aware ranking, advice requests, neighbours), all off by default | Fold them into ingestion §7.3 and §10, storage §3.3 and recall §3 in one round after I3 merges. Recommendation for the one open choice: the `conversation` prompt as a second named profile chosen per agent, §7.3 kept for agents that work on projects |

### Owner decisions (each with a recommendation in its plan)

Owner answers (2026-12-08): D1, D3, D4, D6 and D8 **accepted as recommended**; D2 **deferred until
after P1** (budgets measured on the shared VM stay provisional, and the P1a/P1b exit rows that need
the reference runner are deferred with it); D5 and D7 **open, clarification requested**.

| # | Decision | Recommendation | Status |
| --- | --- | --- | --- |
| D1 | macOS in P1a (S-5's macOS half is paused) | Linux-first; macOS on the `0600` file keystore until S-5 resumes | Accepted |
| D2 | The reference runner (8 cores, NVMe, `/dev/fuse`) for fsync-bound budgets, design B, LazyFS, the fleet bench | Provide one before the P1a exit; shared-VM numbers are provisional until then | Deferred until after P1 |
| D3 | Extraction while dogfooding (it spends tokens per conversation) | `extractor = "none"` until paid usage is back on | Accepted |
| D4 | Dogfood from the P0 exit on single-user Linux machines | Yes | Accepted |
| D5 | The polkit action file needs one root step | Packages install it; `init` prints the one `sudo` command otherwise | **Resolved in round 18**: no polkit check at all (AM-ADR-77) |
| D6 | Appraisal of memories written before P1b | A low-priority automatic `reappraise` pass after the upgrade | Accepted |
| D7 | A keyring that fails the Secret Service soak test | Enable the Secret Service per keyring that passes; the file elsewhere | **Resolved in round 18**: no Secret Service keystore (AM-ADR-77) |
| D8 | A paid QA confirmation of P1b's ranking changes (about $25) | Not now; calibrate on retrieval, keep the QA batches ready | Accepted |

### Document changes (round 17)

| File | Change |
| --- | --- |
| [plans/p0.md](plans/p0.md), [plans/p1a.md](plans/p1a.md), [plans/p1b.md](plans/p1b.md) | New |
| [agent-memory-storage.md](agent-memory-storage.md) | Schema version 2 DDL and table row; the port as built and the round-17 additions |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md) | P1a and P1b scope moves and additions; A1a-7 and A1b-3; the phase table (E2 done, P0 in progress, P1a and P1b planned) with links to the plans and the improvement cycles |
| [agent-memory-model.md](agent-memory-model.md) | §8.6 renumbered |
| [README.md](README.md), this file | Status, plan links, the MVP row, the owner-decision row |

## Round 16 (2026-12-03): E2, LongMemEval through the engine

E2 is committed on `eval-first-build` (`4cb97c1`; report:
`crates/agent-memory-testkit/external-results/longmemeval/E2-report.md`). E2-1 and E2-3 are met;
E2-2 (QA) is ready and waits for the owner. P0 is next.

### Results

| Row (419 scored questions, `recall_all@10`) | Turn | Session |
| --- | --- | --- |
| **Engine hybrid, calibrated defaults** | **0.821** | **0.881** |
| Engine hybrid, E1 weights | 0.807 | 0.874 |
| Engine lexical | 0.764 | 0.811 |
| Engine vector | 0.723 | 0.826 |
| Spike: hybrid as designed | 0.773 | 0.842 |
| Official `flat-bm25` | 0.592 | 0.644 |

Identical rankings on SQLite and memory; every metric recomputed by the spike's Python port.
Traced causes: the 500-row floor gives the main gain over the spike's "as designed" row (every
store is below it, so lexical is plain BM25); tags indexed with the text shift BM25's length
normalisation slightly; the graph generator is empty (P1a creates no entities from chat turns;
extraction is P2); the factors `T`, `C`, `S`, `B` are 1.0 everywhere; the binary codes are exact at
these sizes. Per type, the calibrated weights roughly halve the hybrid's loss against lexical alone
on single-session-user (-0.9 points of turn NDCG@10) and knowledge-update (-1.8). **Open tuning
item**: single-session-preference, where vector leads, loses about 3 points against E1's weights on
the confirming half and stays 9.5 points below vector alone; per-type weights stay excluded.

### Decisions

| Item | Decision | Where |
| --- | --- | --- |
| Fusion defaults | **`w_L = 1.0, w_V = 0.75, w_G = 0.75, k = 20`**, by AM-ADR-76's rule: the full 250-point grid, seed 20261203, a split stratified by question type; the confirming half's macro NDCG@10 rose from 0.744 to 0.754 (95 % CI +0.002 to +0.019) and every S3 gate holds on both backends (paraphrase gain +0.352). `w_G` keeps E1's ratio to `w_L`, because LongMemEval cannot measure it. E1's weights stay a named constant (`E1_FUSION`) for comparison | recall §3.2 and the worked example; evaluation §4.2 |
| Calibration procedure (amends AM-ADR-76) | The split is stratified by question type; ties among other settings break toward the defaults (`w_G / w_L` first, then each value), a tie with the defaults keeps them; a weight the data cannot measure keeps its ratio; LongMemEval's NDCG@10 is the official turn-level `ndcg_any@10` | evaluation §4.2 |
| Adapter rules | Opaque hashed tags (session ids carry ground-truth tokens such as `answer_`); the clock at the question's date and no `as_of` (76 questions dated before their last session see the whole history); turns under 8 bytes refused (466 references, none evidence); bench-only generator switch for ablations and bench-only `Engine::set_fusion_config` for the grid | evaluation §6.2; `longmemeval.md` §2.1, §2.3, §3.1 |
| QA | The pipeline is stable: batches from the engine's ranking pass the dry run; evidence in the hybrid prompts 94.8 % (any) and 81.2 % (all); about 10.2M input tokens, about $2.84 at Haiku list prices. Still gated on the owner's approval and an API key | evaluation §6.2; plan E2 |

*Note on AM-ADR-76 (round 16)*: applied once in E2; the defaults changed under its rule, with the
procedure made precise as above. No new ADR or requirement change; no IDL change.

### Document changes (round 16)

| File | Change |
| --- | --- |
| [agent-memory-recall.md](agent-memory-recall.md) | §3.2 the calibrated defaults and why; §4 the worked example's fusion table recomputed (same order) |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | §4.2 stratified split, tie rule, unmeasurable weights, the first calibration's result; §6.2 LongMemEval through the engine (new) |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [README.md](README.md) | E2 done for retrieval with its result, QA pending, P0 next |
| [longmemeval.md](../crates/agent-memory-testkit/fixtures/external/longmemeval.md) | Opaque tags and why; refused short turns; questions without `as_of` and the clock rule; the E2 result against the gate-like target |

## Round 15 (2026-12-03): E1 done, and what E1b found

E1 is complete and merged to `main` (`4fb1d8f`): the engine-level P1a subsets of S1, S2, S3, S4, S5
and S11 pass on the memory and SQLite backends, with every gate met (rule recall 1.0,
contradiction leakage 0, conflict precision and recall 1.0, unresolved honesty 1.0, check
completeness 1.0, S3 paraphrase hybrid +0.335 Recall@10 over lexical alone, S11 precision 1.0).
A1a-3's BEIR NQ gate and A1a-8 (the 100k binary-code gate) wait for their corpora. E2 (LongMemEval
through the engine) is being built. This round decides three findings and writes E1b's readings
into the specs; read-path behaviour is recorded as built.

### Decisions

**AM-ADR-75 Frequent-only H16 at 10k and 100k: ≤ 10 ms.** *Context*: E1 measured 0.5-0.9 ms p95
at 10k for mixed and rare-only queries (budget 3 ms) but 5.5-10 ms for frequent-only ones on
SQLite: the newest-2,000 window alone is about 3 ms in FTS5 (about 1.5 µs per matched row, as in
S-6), and the core scores the 2,000 candidates. *Decision*: re-budget frequent-only H16 to ≤ 10 ms
p95 at 10k and 100k; the other classes keep 3 and 8 ms, and 1M keeps 25 ms. *Why not a window
scaled to the store*: the cost is a fixed ~2,000-row read and score at every size (S-6: 5.9 ms at
100k, 6.3 ms at 1M), and the budget was never measured at 10k; with the 500-row floor a frequent
term is in more than 5 % of a 10k store, where a 2,000-row window covers most of its matches; a
smaller window would cut every such query to save a few milliseconds on a rare class (none of
3,452 real questions was frequent-only on memory-length text in S-6). `recall` at 10k (lexical +
graph ≤ 15 ms) still holds. *Consequences*: storage §10.1 and §10.3, evaluation §5; the 100k figure
is measured in the P1a bench.

**AM-ADR-76 How the fusion weights are calibrated.** *Context*: E1 meets every gate with the default
weights (1.0 / 1.0 / 0.8, `k` = 60), but the S3 lexical subset drops from 0.972 (lexical alone) to
0.880 NDCG@10 in the hybrid while the entity subset rises from 0.901 to 0.967; the LongMemEval spike
found vector alone ahead of fusion on multi-session questions. *Decision*: the procedure of
[evaluation §4.2](agent-memory-evaluation.md#42-calibrating-fusion-weights): objective, the macro
average of NDCG@10 over query subsets weighted equally, under the S3 gates; one setting from a coarse
grid (weights in {0.5, 0.75, 1, 1.5, 2}, `k` in {20, 60}); fit on a seeded half of the LongMemEval-S
questions (and the full S3 corpus once built), confirm on the other half and the S3 P1a trace, which
never drives the choice; the defaults change only if the confirming half improves and every gate
holds. First in E2 (E2-3), again at the P1b exit with `R`, `I` and S8, and at P2 with `U`.
*Alternatives*: tuning on the S3 P1a trace (64 queries written to the design: overfits); per-query
weights (a read-path change, and more to overfit). *Consequences*: E2 gains E2-3; P1b's scope
includes the recalibration. *Round 16*: applied in E2 with a split stratified by question type and
ties broken toward the defaults; it changed the defaults to `w_L 1.0, w_V 0.75, w_G 0.75, k 20`.

**`mentions.current`: kept and maintained; the join stays the authority.** E1b's note that the
column is "not maintained after insert" does not hold for SQLite: E1a's `memory_mentions_au`
trigger (round 14) updates it on every change of status, `valid_to` and salience, so supersession,
retraction and restore all reach it. E1b's H8 and H9 filter through the join with `memories`, which
is exact and stays: `current = 1` is an index filter that may narrow the range and give the fan
count from the index alone, for reads at now without staged rows, once the P1a bench at 100k or 1M
needs it (hub entities make the join's fan count O(mentions)). The memory backend keeps no such
column. No change to the build.

### E1b's readings, confirmed and written into the specs

| Reading | Where |
| --- | --- |
| The port's `lexical` is one method with the index in `LexQuery`; hits carry the indexed text columns, not full rows; `lexical_stats` and `term_docs` give BM25's statistics | storage §5 |
| `mentions_of(node, order, &MemoryFilter, limit)`; the page's total is the fan | storage §5 |
| Query terms are `unicode61` tokens, unique by stem, at most 24; unmatched terms in the caller's spelling | recall §3.1; interfaces §8.2 |
| A memory's lexical score is the better of its gist's and its detail's BM25 | recall §3.1 |
| A collapse survivor takes its group's best score | recall §3.3 |
| `B` means current with a `valid_to` | recall §3.2 |
| Rule delivery order: target, then `applies_to`, then walk path by length; each group by `recorded_at`, then ref | recall §8 |
| The walk judges trust and status only until sources (P2); its 5,000-node cap counts distinct nodes; an ambiguous name in `check` walks from every match | recall §7 |
| `.` resolves to nothing until the server knows the workspace (P1a); weak seeds arrive with P1a | recall §2.2, §2.3 |
| Observations render under FACTS | recall §10; interfaces §9 |
| `rules_over_budget` counts the never-dropped part (rules, conflicts, `NOT IN MEMORY`) | recall §8 |
| Proposed rules typed `proposed: true` with the `PROPOSED RULE (unconfirmed)` label; `context` pins active always-rules only | recall §8 |
| `about`: lessons in facts; `truncated` whenever a section returns a next cursor | recall §5.1; interfaces §8.3 |
| `context`: no SELF (P1b) or NOTES (P1a) yet; without `meta.session` the first call is counted per credential | recall §9 |
| `relations`: `limit_per_node` covers both directions; mention edges typed `mention` (memory ref as `from`, role word as predicate); link edges carry the link-type word | recall §6; interfaces §8.4 |
| `fts5vocab` tables in each connection's `temp` schema: the store schema is unchanged | storage §7.1 |

One edge case of the `B` reading, noted rather than changed: a memory superseded by a replacement
that starts in the future has a `valid_to` while still current, so it gets `B` until then. Carrying
`time_bounded` in the model's `Memory` would remove it; it changes ranking only, and only in that
case, so it waits for a read-path change that needs it.

### Differences from the build

None in code. The specs now describe what E1 built; the two process decisions (AM-ADR-75, AM-ADR-76)
need no code change in E1, and E2 gains E2-3. No IDL change, no requirement change.

### Document changes (round 15)

| File | Change |
| --- | --- |
| [agent-memory-storage.md](agent-memory-storage.md) | §5 the lexical port (`lexical_stats`, `term_docs`, one `lexical` with `LexQuery` and `LexHit`) and `mentions_of`; §7.1 `fts5vocab` in `temp`; §7.4 notes on `mentions.current`; §10.1 and §10.3 the frequent-only budget |
| [agent-memory-recall.md](agent-memory-recall.md), [agent-memory-interfaces.md](agent-memory-interfaces.md) | E1b's readings listed above; the calibration pointer in recall §3.2 |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | §4.2 calibrating fusion weights (new); §5 the 10k lexical bench |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [README.md](README.md) | E0 and E1 done with E1's result, E2 in progress with E2-3, P1b recalibration |

## Round 14 (2026-12-02): what E1a found

E1a (the SQLite backend, durable commits with design A, the link stage, the embedder and the code
index) is committed on `eval-first-build` (`a4de937`). This round records the owner's decision on
`unsafe` and the readings E1a marked `SPEC:`. Read-path semantics (`recall`, `check`, `about`,
`relations`, `context`, `list`) are unchanged: E1b is building them now.

### Owner decision: documented `unsafe` for special cases

**AM-ADR-74 Documented `unsafe` for the runtime POPCNT scan** (owner decision; amends the
engineering rule of implementation plan §3 and the "no `unsafe`" consequence of AM-ADR-48).
*Context*: storage §10.3 picks the popcount instruction at run time (8.5 ms against 28 ms for the 1M
scan), which needs a call into a `#[target_feature(enable = "popcnt")]` function after
`is_x86_feature_detected!`, an `unsafe` call; plan §3 said vector search used "a scalar popcount
scan" with no `unsafe`. *Decision*: the owner allows documented `unsafe` for special cases. The
allow-list gains `agent-memory-core/src/runtime/codes/popcount.rs`: on x86-64 the detected scan,
otherwise a scalar fallback; on aarch64 `count_ones` (baseline `cnt`, no `unsafe`). The core is
`deny(unsafe_code)` with `allow` on that module only, listed in `.github/unsafe.allow`; the
engineering test fails on `unsafe` anywhere else and on any crate that relaxes `forbid` without a
listed file. *Alternatives*: an x86-64-v2 build target (no `unsafe`, but no binary for older CPUs);
the scalar scan (3× slower at 1M). *Consequences*: one audited `unsafe` call in the core; every
further case needs the owner and a row in the allow-list.

### Decisions on E1a's readings

| # | Reading | Decision | Where |
| --- | --- | --- | --- |
| a | A written triple before linking | `memory_link_hints.triple` (JSON, as written): the claim columns are all set or all null, so the names wait there. `Memory.triple` reports it as written until the link stage, then the claim's node names (canonical), on every backend (as built) | storage §5 (`LinkHints`), §7.4 |
| b | Indexes for foreign-key deletes | Rule: every foreign key whose parent is deleted in bulk has an index on its child column. Added `memory_vectors(memory_rid)`, `memory_codes(rid)` (as built) and **`memories(supersedes_rid)` (partial, not null) and `exposures(memory_rid)`** (new). Small tables and node references, whose deletes are rare, scan | storage §7.4 DDL and notes |
| c | Triggers | Written into the DDL as built: `mentions.current` and `salience` follow the memory (a time-bounded memory's own `valid_to` does not clear `current`, an index filter that readers re-check); `memory_codes.flags` mirror tier and status (bits 0-1 tier, 2-4 status, 5 has `valid_to`); spans deleted with their memory or message; FTS triggers for details and messages spelled out | storage §7.4 |
| d | Port additions | `by_text_hash` (H23), `set_node_kind`, `put_vectors(space, &[VectorWrite]) -> Vec<VecRid>` (codes computed by the core), `prepare_commit` with `CommitStep` (design A), `spaces`, `codes`, `codes_of`, `vectors`, and the error kinds `Busy` and `VersionUnsupported` | storage §5 |
| e | Link-stage choices | As built: several exact matches → the node whose own name has the key, then no disambiguation, then the oldest; dedupe only into a linked, live twin valid now with the same `valid_to` (the oldest); a claim with the same object is the same value and supersedes nothing | ingestion §3.7, §11; storage §3.3 |
| f | Storage readings | Without a vector: the flag is the pending `reembed` job (as built). **`ops_log.response` is a BLOB** (the encoded output; the build stores hex in TEXT). **`store_id` is a UUIDv7 from the core's `IdSource`, passed in `NewStore`** (the build derives it from blake3 because `create` had no id source). **Last use is `stores.last_used_at`**, written at most every 10 minutes per store and on close (the build keeps a `touch` row in `registry_log`). A failed job with a ready twin is dropped (as built) | storage §5, §7.4, §7.5; ingestion §3.2, §5 |
| g | Background commits | Confirmed: under design A only foreground batches go to the commit pool with `FULL`; pipeline, maintenance and read-side-effect batches commit on the lane with `NORMAL`, and losing the last of them on power loss is fine because their jobs run again. Added: anything handed out as permanent must be durable first, so the event stream (P3b) serves events only up to the last durable sequence | storage §7.1 |
| - | Model-dependent tests | They skip with a reason when the model is absent and **fail** with `AGENT_MEMORY_REQUIRE_MODEL=1`, set wherever the model is cached and on the reference runner | evaluation §2; plan §6 |

### Differences from the E1a build

| # | Built | Spec now | Change in crates/ |
| --- | --- | --- | --- |
| b | No index on `memories(supersedes_rid)` or `exposures(memory_rid)` | Both indexes | Two `CREATE INDEX` lines in schema v1 (not released, so no migration) |
| f | `ops_log.response` TEXT holding hex | BLOB holding the bytes | Column type and the read/write mapping |
| f | `store_id` = blake3(agent, created_at) | UUIDv7 from the core's `IdSource` in `NewStore.store_id` | One field; the backend stores it |
| f | Last use as a `touch` row in `registry_log` | `stores.last_used_at`, throttled to once per 10 minutes per store and on close | Column and the `Touch` change |
| others | As built | Unchanged | None |

No IDL change. No requirement change.

### Document changes (round 14)

| File | Change |
| --- | --- |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [agent-memory-architecture.md](agent-memory-architecture.md) | §3 the `unsafe` rule, the allow-list row and the vector-search sentence; §6 the `AGENT_MEMORY_REQUIRE_MODEL` rule; architecture §11 the `unsafe` sentence |
| [agent-memory-storage.md](agent-memory-storage.md) | §3.3 same-object claims; §5 port additions, `CommitStep`, `StoreErrorKind`, `LinkHints.triple`, `NewStore.store_id`; §7.1 background commits and the durable-only event stream; §7.4 link-hint triple, FTS, mention, span and code-flag triggers, the new indexes and the foreign-key index rule, `ops_log.response` BLOB; §7.5 `store_id` and `last_used_at`; §10.3 the popcount `unsafe` |
| [agent-memory-ingestion.md](agent-memory-ingestion.md), [agent-memory-evaluation.md](agent-memory-evaluation.md) | The `reembed` flag, dedupe conditions, dropped failed jobs, exact-match preference; the model-dependent test rule |

## Round 13 (2026-12-02): spec gaps found by the E0 build

Phase E0 is built and committed on branch `eval-first-build` (commit `f84fbcd`). Its builder marked
every place where the specs were silent or contradictory with `// SPEC:` and chose a reading. This
round decides each one before E1 starts, because E1 fixes the SQLite schema and the storage port.
These are small decisions inside existing ADRs: no new requirement change or ADR id.

### Decisions

| # | Gap | Decision | Where |
| --- | --- | --- | --- |
| 1 | `replaces` at the same instant: S2 and S3 expect success, the DDL required `valid_to > valid_from` | Allowed: the old memory gets `valid_to = valid_from`, valid at no instant, kept in history with its status; the DDL check becomes `valid_to >= valid_from` (V10 stays strict for time-bounded writes). A replacement that starts before the memory it replaces answers `invalid_input` | storage §7.4 DDL; architecture §2.1; ingestion §14; interfaces §8.1 |
| 2 | Rule `target` and `applies_to` had no DDL home | The rule's mention edges: target role `object`, `applies_to` role `subject`, written by `rule add` in its transaction; no rule columns (the claim columns stay all-or-nothing, and rules are found by node like everything else) | storage §3.1; ingestion §14; interfaces §8.9 |
| 3 | `about` names and `entity_kinds` before the link stage | A sparse table `memory_link_hints (memory_rid, about, entity_kinds)`, written at intake only when non-empty and deleted by the link stage in its applying transaction; port: `NewMemory.link_hints`, `ReadTxn::link_hints`, `WriteTxn::clear_link_hints` (the memory backend may keep them on its record). Not a column (it would stay on the hottest table after linking) and not the job payload (jobs coalesce and have none) | storage §4, §5, §7.4; ingestion §3.1, §6 |
| 4 | No `consolidate` job kind | Kind 15 `consolidate`, numbered last so kinds 1-14 keep their values | storage §7.4; ingestion §5 |
| 5 | Store-scoped admin operations unmarked | **IDL change**: `OpSpec.store_scoped` (field 12), set on `rule add`, `rule retract`, `rule confirm`, `entity link`, `entity merge`, `epoch bump`, `identity edit`, `identity revert`, `source read`, `review`, `ingest manifests`. Such a call needs `meta.agent` (`invalid_input` otherwise) unless it also fans out by input; `agent` operations are store-scoped by role | interfaces §2.1, §4, §13 (I-16), §14.1, §14.8 |
| 6 | Empty `meta.agent` from an agent credential | Means the credential's own agent | interfaces §3.1 |
| 7 | `act_as = agent` with `content_trust` | `forbidden` (`field: meta.content_trust`) | interfaces §3.1 |
| 8 | Name keys and identity grammar | Name key: NFKC, lower case, runs of whitespace, `-` and `_` folded to one `_`, trimmed; `.` and `/` kept. Identity: `ns:id`, `ns` of 1-32 `[a-z0-9_-]`, `id` non-empty without whitespace; anything else is a name | recall §2.1; storage DDL comment; interfaces §8.3 |
| 9 | A gist with no sentence boundary within 300 bytes | Cut at the last word boundary within 297 bytes and append `...` | model §3.2 |
| 10 | Phone-number shapes | `+` and 8-15 digits (spaces, dots, dashes, parentheses between), or `ddd-ddd-dddd`, `ddd.ddd.dddd`, `(ddd) ddd-dddd`, not preceded by a letter or digit, so dates, versions and counts survive | ingestion §2 |
| 11 | `agent create` with an existing id | `conflict`, nothing changed; not replayed by idempotency key (no store exists yet); a client that lost the answer uses `agent show` | interfaces §3.1, §8.16 |
| 12 | AMP-JSON details | Zero-valued non-optional enum and unset message print `null`; empty map `{}`; every `oneof` member printed, `null` unless set; on input integers only as JSON numbers and enums only as their word | interfaces §3.3 rules 2-4 |
| 13 | `list` and `get` limits | `limit` 1-1,000, default 50, opaque cursor; **`timeline` with `as_of` answers `invalid_input`** (use `valid_between`); `min_salience`, `emotion`, `order: salience`, `group_by: emotion` and the source filters answer `unsupported` until their phases; `get` and `forget` take at most 100 refs | interfaces §8.6, §8.11 |
| 14 | Retry under an earlier step's idempotency key | It carries that step's `fx:` tag, so it repeats the same input (S7 `i02`, `i04`); stated in evaluation §2, and the fixtures README should say the same (crates/, not edited here); the traces need no change | evaluation §2 |
| 15 | Supersession refusals | Order: trust (`forbidden`), then a rule (`invalid_input`; any `revise` of a rule too), then a retired memory (`conflict`), then an earlier start (`invalid_input`) | ingestion §14; interfaces §8.1 |
| 16 | Sanitize at intake | Gist and tags at intake; a detail verbatim after redaction, sanitized by the renderer when shown | ingestion §2; model §3.2 |
| 17 | Port methods the build needed | `Registry::stores(after, limit)`, `ReadTxn::by_id`, `ReadTxn::details`, `ReadTxn::node_by_ref`, plus the link-hint methods of #3 | storage §5 |
| - | S10 at the engine layer | S10 is `layer: server`: its token-credential steps answer `unsupported` until P0/P1a, and its end-state count (line 33) is a known failure until then, reported, not gated | evaluation §4.1; plan E0-4 |

### Differences from the E0 build

| # | Built | Spec now | Change needed in crates/ |
| --- | --- | --- | --- |
| 3 | `link_hints` on the memory record | `memory_link_hints` table and port methods | Add `ReadTxn::link_hints`, `WriteTxn::clear_link_hints` and `NewMemory.link_hints`; the memory backend may keep its record field behind them; SQLite gets the table in E1 |
| 5 | A hard-coded list `STORE_SCOPED_ADMIN` without `IngestManifests` | `OpSpec.store_scoped` in the IDL, on 11 methods including `IngestManifests` | Regenerate `proto/` and the generated code from §14; read `spec.store_scoped` instead of the list |
| 13 | `timeline` ignores `as_of` | `invalid_input` (`field: as_of`) | One branch in `read/list.rs` |
| 15 | `replaces` and `revise supersede` check "is a rule" before trust (`revise retract`/`restore` already check trust first) | Trust first, then rule | Swap two checks in `supersede_change` |
| 1 | DDL check `>` (store-memory has no DDL) | `>=` | SQLite DDL in E1 |
| others | As built | Unchanged | None |

### IDL change (interfaces §14), exactly

- `options.proto`, message `OpSpec`: new field after `streaming = 11`:
  `bool store_scoped = 12;      // ADMIN methods only: acts on the one agent store named by meta.agent (§4); AGENT methods are by their role`
- `service.proto`: ` store_scoped: true` appended to the `option (op)` of 11 methods, after their last
  existing key: `SourceRead`, `EntityLink`, `EpochBump`, `IdentityEdit`, `IdentityRevert`,
  `RuleAdd`, `RuleRetract`, `RuleConfirm`, `Review`, `EntityMerge`, `IngestManifests`.
- Nothing else in §14 changed. Additive within protocol major 1 (a new field and option values).

### Open questions for the owner

None.

### Document changes (round 13)

| File | Change |
| --- | --- |
| [agent-memory-storage.md](agent-memory-storage.md) | §3.1 rule targets as mention edges; §4 table list; §5 port additions and `LinkHints`; DDL: the validity check, `memory_link_hints`, job kind 15, the name-key comment |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | §2.1 and §14 the `store_scoped` marker; §3.1 empty `meta.agent`, `act_as` with `content_trust`, idempotency of `agent create`; §3.3 rules 2-4; §4 store-scoped operations; §8.1 `replaces`; §8.3 identity grammar; §8.6 and §8.11 limits, paging, `timeline` with `as_of`, unsupported filters; §8.9 rule targets; §8.16 `agent create`; I-16 |
| [agent-memory-ingestion.md](agent-memory-ingestion.md), [agent-memory-model.md](agent-memory-model.md), [agent-memory-recall.md](agent-memory-recall.md), [agent-memory-architecture.md](agent-memory-architecture.md) | Phone shapes and sanitize scope; job kinds; link hints at intake and in the link stage; supersession checks and the same-instant rule; rule targets; the gist cut; name keys; supersede at the same instant |
| [agent-memory-evaluation.md](agent-memory-evaluation.md), [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md) | The retry tag rule; S10 at the engine layer; E0-4 and the E1 schema |

## Round 12 (2026-12-02): eval-first phase order (owner decision)

The owner approved an **eval-first build**, and it has started: phase E0 is in progress on branch
`eval-first-build`. The engine and the evaluation harness are built before the server, the light
CLI and the access layers. Three new phases come first and take the engine parts out of P0 and P1a.

### Decision

| Order | Phase | Rough size | Exit |
| --- | --- | --- | --- |
| 1 | **E0 - Foundation** (in progress): workspace; protos extracted from interfaces §14, codegen with `protox` and `prost`, generated code committed and diffed; `agent-memory-proto` with AMP-JSON; the core skeleton (dispatcher, authorize, idempotency, `Clock`, `VirtualClock`, `IdSource`, redaction, the fence, the store manager and writer lanes over `store-memory`, `PipelineControl` with stage stubs); `agent create\|list\|show`, `remember` (intake), `get`, `list` (as far as it goes without link), `forget`, `rule add\|list\|retract`; the trace runner and `apps/agent-memory-bench` | about 2 weeks | Every check clean; the bench runs all 9 traces; every E0-only step passes |
| 2 | **E1 - Retrieval engine**: `store-sqlite` (schema v1, FTS5, `memory_codes`, the cheap migrations, durable commits with design A); the link and consolidate stages; `agent-memory-embed` (the S-2 `candle` port, the `pread` loader, the manifest, a locally cached model); the resident centred codes; `recall` (with the frequent-term floor and core scoring), `context`, `check`, `about`, `relations`, and `revise` and the full `list`, which the E1 traces use | about 4 weeks | The P1a subsets of S1, S2, S3, S4, S5 and S11 on memory and SQLite (A1a-2, A1a-3 without the 100k binary-code gate, E1-1), and the conformance suite for the E1 hot queries (A1a-1) |
| 3 | **E2 - External evaluation**: the LongMemEval adapter through the engine; retrieval compared with the spike baseline; then QA, gated on a stable pipeline and the owner's approval of the token cost (recommended: an API key and the official runner) | about 1 week, plus QA when approved | The retrieval report through the engine (E2-1); QA when approved (E2-2) |
| 4 | **P0** - transport, server and CLI | about 1 week | A0-1 (without the I-tests now in E0), A0-3, A0-4, A0-5 |
| 5 | **P1a** - network access, credentials, the admin API, the remaining operations, the fleet-grade store manager | about 3 weeks | A1a-4 to A1a-7, A1a-8 (the 100k binary-code gate), the rest of A1a-1; dogfood exit |
| 6 | **P1b**, then P2, P3a, P3b, P4 | unchanged | unchanged |

MVP = E0 + E1 + E2 + P0 + P1a + P1b, in that order: the same content as before, about 14 weeks
instead of 10 for one engineer with agents (E2 is new work, and the harness comes before the
features it measures).

**Rationale.** Measure quality before investing in transport: the riskiest parts of the design are
retrieval quality and the engine's behaviour, not the listeners. The fixtures are the executable
specification: 9 traces, 6,877 steps and 248 queries already state what correct means for P1a, so
the engine can be built against them from the first day. LongMemEval early: the search layer's
first external result came from a spike and found two design bugs (round 11); running it through
the engine before agents depend on it finds the next ones while they are cheap to fix.

### New requirement change RC-70

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-70 | MVP = P0 + P1a + P1b, transport and access built beside the engine from P0 | MVP = E0 + E1 + E2 + P0 + P1a + P1b, in that order: the engine and the evaluation harness first, measured in process on the fixtures and on LongMemEval, then the server, CLI and access layers | Owner decision |

### New decision AM-ADR-73

**AM-ADR-73 Eval-first phase order** (RC-70; amends the phase plan of R3-06). *Context*: P0 and
P1a built the transport, credentials and the engine side by side; the first measurement of retrieval
quality through the engine would have come at the P1a exit, after about 7 weeks, while the
fixtures and a LongMemEval baseline already existed. *Decision (owner)*: phases E0 (foundation and
the bench), E1 (retrieval engine) and E2 (external evaluation) come first; P0 and P1a keep the
server, the CLI, transport, access, the admin API, the remaining operations and the dogfood exit;
acceptance ids keep their numbers and move with their content, and new ids `E0-n`, `E1-n`, `E2-n`
cover what the new phases add. The P1a suite subsets are gated in two steps: the engine's at the E1
exit, the server's and the rest at the P1a exit. *Alternatives*: the previous order (quality
measured late); building the server first with a stub engine (transport risk is low after S-1 and
S-5). *Consequences*: about 4 more weeks before agents can use the memory, in exchange for quality
numbers from E1 and LongMemEval from E2; the bench, not the CLI, is the first client of the engine;
the engine's interfaces are exercised in process before the frame and HTTP doors wrap them.

### Acceptance ids moved

| Id | Was | Now |
| --- | --- | --- |
| A0-1 | P0: I-1 to I-4, I-6, I-13, I-14, I-16; SC and AC tests | **E0-1** takes I-1's generated-code diff, I-2, I-3, I-13, I-14, I-16 and I-5 in process; A0-1 keeps I-1's schemas, I-4, I-6 and the SC and AC tests in P0 |
| A0-2 | P0 | **E0** (unchanged content) |
| A0-3, A0-4 | P0 | Stay in P0; their engine parts are E0-3 (in-process round trip) and E0-2 (engine crates' hygiene) |
| A1a-1 | P1a | **E1** for the E1 hot queries; the rest (and concurrent note sessions) at P1a |
| A1a-2 | P1a | **E1** (unchanged content) |
| A1a-3 | P1a | **E1** without the 100k binary-code gate, which becomes **A1a-8** at P1a |
| A1a-7 | P1a | Stays in P1a; its S4 part is **E1-1** in process, and S4 runs again through the server |
| E0-4, E1-2, E2-1, E2-2 | — | New: the bench runs all traces; parity tests; LongMemEval retrieval through the engine; QA when approved |

### Judgement calls

| Call | Choice | Why |
| --- | --- | --- |
| `revise` and the full `list` | In E1, not P1a | The E1 exit's traces use them (S1 and S4 `revise`, S5 `list` modes) |
| S7 at the E1 exit | No: at P1a | It covers back-pressure and the spool, which belong to P1a and P0 |
| Durable-commit design B | Stays in P1a with the decision bench | E1 needs one correct design; A is the default |
| Embedding download | Minimal in E1 (a locally cached model verified by hash), the full download experience in P1a | E1 needs vectors, not the download UX |
| The interfaces catalogue's phase column | Kept, defined as the phase that makes an operation available to agents | Rewriting each row would hide that the engine has it earlier; one note says so |
| The traces' `phase: P1a` metadata | Unchanged (crates/ is being edited on the build branch) | The plan and evaluation §4.1 state which exit gates each P1a trace; the fixtures README can say so when the builder next touches it |

### Open questions for the owner

None new. Still optional: the timing of the pruning lexical engine. Gated by the owner: the
LongMemEval QA run (E2-2) and the check of the filler sessions' terms before any number is published.

### Document changes (round 12)

| File | Change |
| --- | --- |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md) | Status; §4 intro (MVP order), the phase order table, E0, E1 and E2 with acceptance, P0 and P1a re-cut with ids mapped, the LME spike row, §6 quality and external rows |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | §4.1 the two-step gating of the P1a subsets; §5 lexical at 10k in E1; §6.1 retrieval through the engine in E2, QA as E2's gated part |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | §2 the IDL condition by the E0 exit; §7 the meaning of the phase column under the new order |
| [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md), [README.md](README.md) | RC-70 (evaluation first) and the status; the plan's description |

## Round 11 (2026-12-02): real 1M vector figures and the LongMemEval baseline

Spike S-6's follow-up run ([results](../spikes/search-scale/RESULTS.md), figures marked † there) ran
on the quiet machine once the other spikes had finished. It embedded all 1M scale-set sentences,
measured recall and H17 on the real 1M vectors, re-timed lexical search at 1M with 300 questions per
class, and found what a cold open costs the code index. A LongMemEval-S baseline
([results](../spikes/lme-baseline/RESULTS.md)) ran the round-10 search layer outside the engine under
the benchmark's official retrieval protocol (retrieval only, no LLM). This round replaces the 1M
estimates with measurements and fixes the two design bugs the baseline found.

### Results

| Part | Result |
| --- | --- |
| Vector recall@50 at 1M, measured | Centred codes, k' = 1,600: **0.977** for held-out sentences, **0.969** for NQ questions; the worst 5 % of queries 0.86-0.88: **pass**. Plain sign codes, k' = 1,600: 0.958 / **0.946**: fails for question-shaped queries. Centred k' = 3,200: 0.991 / 0.988. The design as first written (sign, k' = 400): 0.848 / 0.825. The first run's estimates were within ±0.02 everywhere |
| H17 at 1M, real vectors | Centred k' = 1,600: **18.6 / 22.7 ms** p50 / p95 (scan 8.9, selection 2.7, rerank 6.9 ms at p50); k' = 3,200: 22.4 / 28.1 ms. Within 1.8 ms of the tiled-vector timings |
| Cold open of the code index | The build read the whole `memory_vectors` table (2.07 GB at 1M), because the 48-byte codes shared rows and pages with the 1.5 KB vectors: **4.6-12.7 s** with a cold page cache, 0.92 s warm |
| Lexical at 1M, re-timed (300 questions per class, quiet machine) | "Complete" shape: mixed questions **32.4 / 65.7 ms**, rare-only 33.3 / 68.8 ms, frequent-only 4.4 / 6.3 ms; the cheap `MATCH` alone is 58-65 ms of the p95 (FTS5's BM25 over the rare terms' matches). The first run's 55.2 ms came from 60 questions, too few for a stable p95. NDCG unchanged (-0.35 points) |
| LongMemEval-S, the designed hybrid | `recall_all@10`: **0.773** at turn level, **0.842** at session level from turns, **0.945** with one document per session. Official `flat-bm25` on the same data: 0.592 at turn level. The paper's best retriever (Stella V5 1.5B) reaches 0.784 at turn level, but on LongMemEval_M, so only the direction compares |
| Bug 1: no floor on "frequent" | 2 % of a 197-305-row store is 4-6 rows, so most question words counted as frequent; the lexical list shrank to a median of 8 items, costing the hybrid **7.9 points** of `recall_all@5` and 3.2 of `@10` (session level, from turns) against the rule switched off |
| Bug 2: absent terms | A term with document count 0 counted as "non-frequent", so the `MATCH` required it and returned nothing: 5 questions at turn level, 160 at session level |
| Other LongMemEval findings | The hybrid is below vector alone on multi-session questions (0.678 against 0.736 session `@10`; 0.777 with the rule off); granite is weaker than FTS5 BM25 at the top ranks (turn `@5` 0.549 against 0.644); 211 of the 500 S histories are not in date order in the file; the ShareGPT and UltraChat filler sessions' terms are unverified; QA accuracy not run |

### Decisions

| Area | Decision | Where |
| --- | --- | --- |
| Codes in their own table | `memory_codes (space_id, rid, code, flags)`, `WITHOUT ROWID`, keyed so the active space is one contiguous range; the flags mirror the memory's tier and status, so an open reads about 60 B per memory (about 60 MB at 1M) and touches neither `memory_vectors` nor `memories`. Derived data: the writer lane writes it in the same transaction as the change it mirrors, and `maintain reindex` rebuilds it. **Cold-open build budget: ≤ 20 ms at 10k, ≤ 100 ms at 100k, ≤ 1 s at 1M.** The vector generator still skips while the index loads (`vector_index_loading`) | storage §1, §6 DDL, H17, §10.1, §10.3, §11, §13, §15; architecture §6; plan P1a, P2, A2-5; evaluation §5 |
| 1M vector confirmation | **Done**: measured on 1M real vectors. **Centring is required**, not optional: plain codes with the same candidates fail for questions. `code_candidates` stays 32; 64 is the fallback for larger stores or other models | storage §10.3; evaluation §4; plan spikes, P2, risks |
| Lexical budget at 1M | **H16 ≤ 70 ms p95** for queries with non-frequent terms (mixed and rare-only); frequent-only stays ≤ 25 ms; 100k unchanged. `recall` at 1M: lexical + graph **≤ 80 ms** (from 70); full without the embedding **≤ 100 ms** (from 80, which no longer holds even with the generators in parallel); with a ≤ 16-token embedding **≤ 110 ms** (from 95: its branch is about as long as the lexical one); with a ≤ 64-token embedding ≤ 130 ms holds; `--deep` holds. The P2 bench times at least 300 questions per class | storage §10.1, §10.3; architecture §8; evaluation §5; plan P2, A2-5, option; REQ-01 |
| Frequent-term floor | A term is frequent only when its document count exceeds **max(2 % of rows, 500)**; below about 800 rows every query is plain BM25, and from 25,000 rows the 2 % rule is unchanged. `search.frequent_term_floor` | storage §1, §10.3, H16; architecture §12; recall §3.1 |
| Absent terms | Terms with document count 0 are dropped before the `MATCH` is built; a query of absent terms only gets an empty lexical list. `recall` returns them in `unmatched_terms` (new `RecallOutput` field 6, additive) and ends the fence with a `NOT IN MEMORY` line | storage §10.3, §15; interfaces §8.2, §9, §14; recall §3.1 |
| Tests | Unit tests for the floor and absent terms; two S3 queries for small stores (`lx17`, `lx18`); the P1a bench checks H16 at 10k with the floor | plan §6, A1a-3; evaluation §4, §5; S3 fixture |
| LongMemEval | Recorded as the first external result; the date-order claim corrected; QA pending: the owner asked to spend LLM tokens only once the pipeline is stable; recommended (not yet decided): run it on the real engine through the official runner with an API key | evaluation §6.1; plan spikes; `longmemeval.md` |
| f16 rerank vectors | A candidate, not adopted: half the vector disk (1.5 → 0.75 KB per memory); gate: recall@50 at 1M within 0.002 of the f32 rerank on the S-6 fixture, in the P2 bench | storage §10.3; evaluation §5; plan P2 |

### New requirement changes RC-67 to RC-69

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-67 | The resident code index built from `memory_vectors.code`, about 1 s at 1M (warm) | Codes and flags in a table of their own; the index built within ≤ 1 s at 1M (≤ 100 ms at 100k) after a cold open | S-6 cold open |
| RC-68 | Frequent = more than 2 % of rows; terms absent from the store unspecified | Frequent = more than max(2 % of rows, 500); absent terms dropped and reported to the caller (`unmatched_terms`) | LongMemEval baseline |
| RC-69 | H16 at 1M ≤ 60 ms for questions with non-frequent terms; `recall` at 1M lexical + graph ≤ 70 ms, full ≤ 80 / 95 / 130 ms | H16 ≤ 70 ms; lexical + graph ≤ 80 ms; full ≤ 100 / 110 / 130 ms; at least 300 questions per class in the bench | S-6 re-time, owner re-budget |

### New decisions AM-ADR-70 to 72

**AM-ADR-70 Binary codes in their own table** (RC-67; amends AM-ADR-48 and AM-ADR-66). *Context*:
the code index was built from a column of `memory_vectors`, whose 1.5 KB rows put the 48-byte codes
on 2 GB of pages at 1M; a cold open took 4.6-12.7 s to build it. *Decision*: a derived
`memory_codes` table keyed by `(space_id, rid)` holds each vector's code and the flags H17 and H32
filter on; the writer lane keeps it in the same transaction as the change it mirrors; the open reads
one range of about 60 MB at 1M; build budget ≤ 1 s at 1M after a cold open. *Alternatives*: a
covering index on `memory_vectors(space_id, rid, code)` (reads about as little, but the flags would
still need a pass over `memories`); keeping the column and accepting the cold build (the vector
generator would be off for up to 13 s after a cold open at 1M); persisting the resident array as a
file (a second durability path). *Consequences*: one more write per vector and per tier or status
change; about 12 B more disk per memory than a column; the cold-open window of `vector_index_loading`
stays near a second at 1M.

**AM-ADR-71 A floor for frequent terms, and absent terms dropped** (RC-68; amends AM-ADR-67).
*Context*: the LongMemEval baseline ran the rule on stores of 197-305 rows, where 2 % is 4-6 rows,
and lost 7.9 points of `recall_all@5`; absent terms emptied the lexical list for 5 to 160 questions.
*Decision*: frequent means a document count above max(2 % of rows, 500); terms with count 0 are
dropped before the `MATCH` and returned as `unmatched_terms`. The floor comes from S-6's cost of
about 1-1.9 µs per matched row: 500 bounds each term kept in a 10k store's `MATCH` to 500 rows, so a
question's 3-5 such terms touch about 2,500 rows, about the 3 ms budget at 10k; stores under about
800 rows run plain BM25, which S-6's numbers show costs under a millisecond there. *Alternatives*: a
floor of 2,000 (keeps terms in up to 20 % of a 10k store: up to about 8,000 rows, about 10 ms); a
store-size switch to plain BM25 (a cliff in behaviour at one size); absent terms as an error.
*Consequences*: LongMemEval-sized stores rank like the baseline's "rule off" row (hybrid session
`recall_all@10` 0.874 against 0.842); the 10k budget is checked by the P1a bench; an additive field
in `RecallOutput`.

**AM-ADR-72 Lexical search at 1M budgeted at 70 ms** (RC-69; amends AM-ADR-67's budget). *Context*:
with 300 questions per class on a quiet machine, mixed questions took 65.7 ms p95 and rare-only ones
68.8 ms at 1M, almost all of it FTS5's BM25 over the rare terms' matches. *Decision (owner,
delegated)*: H16 at 1M ≤ 70 ms p95 for queries with non-frequent terms, and the `recall` budgets at
1M that follow from it (lexical + graph ≤ 80 ms, full ≤ 100 ms without the embedding, ≤ 110 ms with a
≤ 16-token one). *Alternatives*: keep 60 ms (known to fail); a 0.5 % threshold (meets 25 ms, -7
points of NDCG@10); the pruning engine now (AM-ADR-68, which the owner can fund sooner).
*Consequences*: little headroom at 1M (rare-only 68.8 ms), which makes it the pruning engine's
measured trigger; 10k and 100k budgets unchanged.

### Judgement calls

| Call | Choice | Why |
| --- | --- | --- |
| The floor's value | 500 rows, not the 2,000 suggested as an example | 2,000 would keep terms in up to 20 % of a 10k store, about 10 ms against its 3 ms budget by S-6's per-match cost; 500 fits it and still makes every store under about 800 rows plain BM25. Checked by the P1a bench at 10k |
| Table or covering index for the codes | A table with the flags | A covering index avoids the vectors but not `memories`, which the tier and status flags would otherwise come from |
| Key of `memory_codes` | `(space_id, rid)`, `WITHOUT ROWID` | The active space is one contiguous range; during a re-embedding both spaces coexist without the open reading the other one |
| `recall` with a ≤ 16-token embedding at 1M | ≤ 110 ms, not 100 | Its branch (embedding 45 ms + vector 23 ms) is about as long as lexical + graph, and the p95 of the slower of two near-equal branches is above either p95 |
| Reporting absent terms | A typed `unmatched_terms` field and a `NOT IN MEMORY` line inside the fence | Typed results carry what the text says (AM-ADR-52); the line stays inside the fence because it reports on memory |
| S3 fixture | Two generated queries (`lx17`, `lx18`) on the existing 300-memory store | Cheap, and they fail under either bug: `lx17` holds a word no memory has, `lx18` a rare word its answer lacks, and every shared word is in more than 2 % of the store |
| Bench protocol at 1M | At least 300 questions per query class | With the first 60 questions the p95 ranged 47-64 ms across shapes; 300 gave 65.7 ms, reproduced at 64.9 ms |

### Open questions for the owner

None new. Still optional: the timing of the pruning lexical engine. Pending, gated by the owner (LLM tokens only once the pipeline is stable):
the LongMemEval QA run (on the real engine, official runner, API key) and the check of the filler
sessions' terms before any LongMemEval number is published.

### Document changes (round 11)

| File | Change |
| --- | --- |
| [agent-memory-storage.md](agent-memory-storage.md) | §1 rows; table list; DDL (`memory_codes`; `code` leaves `memory_vectors`); §13 the new-table pattern and derived tables; H16 and H17 rows; §10.1 H16 ≤ 70 ms, the code-index build row, disk; §10.3 the floor, absent terms, the re-time and 70 ms decision, the LongMemEval paragraph, measured 1M recall and latency, centring required, the codes table and cold-open budget, f16 candidate, alternatives at 1M; §11 cache row; §15 conformance |
| [agent-memory-architecture.md](agent-memory-architecture.md) | §6 table list; §8 `recall` rows at 1M and how they follow from parallel branches; §12 `frequent_term_floor` |
| [agent-memory-interfaces.md](agent-memory-interfaces.md), [agent-memory-recall.md](agent-memory-recall.md) | `unmatched_terms` in §8.2, §9 and the IDL (`RecallOutput` field 6); recall §3.1 lexical row |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | S3 row with the measured 1M recall and the small-store cases; §5 lexical at 10k, the 1M bench (300 questions, cold-open build, f16 gate); §6.1 the LongMemEval-S retrieval baseline |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md), [README.md](README.md) | Spike table (S-6 measured, the LongMemEval row), P1a (codes table, floor, absent terms), A1a-3, P2 scope, A2-5, the pruning option's trigger, unit tests, risks (binary-code recall "mitigated, measured at 1M"); RC-67 to RC-69; status |
| [S3 fixture](../crates/agent-memory-testkit/fixtures/traces/s03_retrieval_p1a.jsonl), its generator and the [fixtures README](../crates/agent-memory-testkit/fixtures/README.md); [longmemeval.md](../crates/agent-memory-testkit/fixtures/external/longmemeval.md) | Queries `lx17` and `lx18` (64 queries); the S histories' date order corrected and the baseline noted |

## Round 10 (2026-12-02): spikes S-6 (search at scale) and S-8 (libSQL)

Spike S-6 ([results](../spikes/search-scale/RESULTS.md)) measured search on real data: a scale set
of 1M memory-length sentences from Simple English Wikipedia (median 83 bytes), and a quality set of
100k BEIR NQ passages with relevance judgements. Embedding finished only 180k of the 1M sentences
within the time-box, so vector recall is measured at 100k and 180k and **estimated at 1M**; the 1M
vector latency ran on the real 100k vectors tiled ten times, and the 1M lexical numbers are complete.
Spike S-8 ([results](../spikes/libsql/RESULTS.md)) measured libSQL, Turso's C fork of SQLite, against
SQLite on the S-3 workloads and on real embeddings. Both ran on the shared 4-vCPU VM with other
spikes' jobs running and every timed section gated on a load below 1.5: read ratios more than
absolute numbers. This round finishes the storage and search design.

### Results

| Part | Result |
| --- | --- |
| Binary codes as designed (sign, k' = 8k) | recall@50 against exact **0.876 at 100k, 0.865 at 180k, about 0.83 at 1M** (estimated), against ≥ 0.95: **fail**. Cause: granite's embeddings are anisotropic (mean vector norm 0.83; 91 of 384 sign bits are set in more than 70 % or fewer than 30 % of memories), so plain sign codes waste capacity |
| Centred codes | The sign of `v − μ` balances every bit (47-55 % set) at the same 48 bytes. With k' = 32k: **0.989 at 100k, 0.986 at 180k, about 0.97-0.98 at 1M** (estimated); 4.4 / 5.4 ms p50 / p95 at 100k, **17.3 / 22.3 ms at 1M** (budgets 15 and 40). With k' = 64k: 0.997 / 0.996 / about 0.99, 29.0 ms p95 at 1M. A centre from another corpus (cosine 0.997 with the first) gives the same recall |
| Popcount and rerank | The 1M scan takes 28 ms with the default target's software popcount (S-3's number) and 8.5 ms with the instruction; the primary-key rerank costs about 3.6 ms per 1,000 candidates at 1M. Building the index on open: 0.92 s at 1M; recomputing centred codes from the f32 vectors: 2.1 s per 1M |
| Vector alternatives | Plain codes with more candidates: 0.977 at k' = 1,600, 0.993 at 3,200 (passes, less margin). Centred Hamming then an int8 stage: 0.993 at 441 MB per 1M. Centred Hamming then a 2-bit stage: 0.991, 16 ms p95 at 1M, 153 MB per 1M. Full table-lookup scans: 53 / 122 ms p95 at 1M. HNSW (`hnsw_rs`, f32, M = 16): 0.977 at 4 ms p95 (ef 128) for about 4.4 KB per memory and a 99 s build per 100k |
| Lexical shape as designed | **-8.64 points of NDCG@10** against the unwindowed shape on NQ (0.441 against 0.528): a term in 2 % of rows still carries ranking signal. Frequent-only queries 30.5 / **54.0 ms** at 1M, because FTS5's `bm25()` counts every match of each phrase for its IDF (26 / 47 ms of it); mixed questions 27.2 / 48.5 ms at 1M |
| Lexical "complete" | Frequent terms left out of the `MATCH`, their BM25 added in the core to the top 200 candidates: **-0.35 points** (-0.19 with 400 candidates). Latency: ≤ 6.7 ms p95 for every class at 100k (budget 8); at 1M, frequent-only 6.9 ms, rare-only questions 53.2 ms and **mixed questions 55.2 ms** p95, because FTS5 scores every match of the 3-5 mid-frequency terms (median 21k rows) and has no top-k pruning. A 0.5 % threshold would reach 16.7 ms at a cost of 7 points |
| Term statistics | `fts5vocab` per term (`term = ?`): 0.14 ms at 1M; reading the whole frequent set: 10.1 s at 1M. NQ passages are about 5× longer than memories (median 421 against 83 bytes): 454 terms cross 2 % there, 66-68 on memory-length text |
| Hybrid | Lexical + vector against lexical only on NQ: **+15.7 points of Recall@10** overall (0.740 → 0.897) and **+20.8** on the paraphrase-like subset (0.634 → 0.842). On NQ the vector generator alone (0.932) beats the equal-weight fusion, so `w_L` and `w_V` are tuned on the S3 corpus |
| S-8 relational and lexical parity | libSQL 0.10.0 (SQLite 3.47.0) accepted the whole DDL, every pragma and FTS5 option, with the same plans and file sizes; frequent-term FTS5 13-23 % slower; everything else equal within noise. The newest-2,000 window *with* `bm25()`: 3.9-4.4 ms p50, 5.8-6.5 ms p95 at 1M on S-3's synthetic store (one frequent term in 10 % of rows) |
| S-8 vector index (DiskANN) | 100k real embeddings: `float1bit` neighbours 0.773 at 7.9 ms p95; with `search_l = 1000` 0.958 at 184 ms; `float8` 0.994 at 18.2 ms with 26.6 KB of index per memory (about 27 GB at 1M) and 8-14 ms per inserted row. A store with the index fails `integrity_check`, writes to the table and `VACUUM` in stock SQLite tools, and the index cannot live on a `STRICT` table |
| S-8 maintenance | 7 SQLite minor versions behind, with no backport in the public record of the WAL-reset corruption fix or the 2025-2026 FTS5, FTS3 and R-Tree CVE fixes; its README sends new projects to Turso; crash test passed (SQLite's WAL); encryption via SQLite3MultipleCiphers costs 30-45 % on commits and needs `mmap_size = 0` |

### Decisions

| Area | Decision | Where |
| --- | --- | --- |
| Vector codes | **Centred codes**: a memory's code is the sign of each dimension of `v − μ`; the query's code the sign of `q − μ`. `μ` (384 f32, 1.5 KB) is a constant of the model, computed once per model revision as the mean embedding of a pinned reference corpus, shipped in the model manifest with its blake3, and copied into `embedding_spaces.code_center` (with `center_hash`) when a space is created. A centre never changes within a space: a new model is a new space with the manifest's centre; a new centre for the same model is a new space built by the `reembed` job from the stored f32 vectors (about 2.1 s per 1M, no model), switched atomically | storage §1, §6 DDL, §10.3, §11, §15; server and CLI §9.3, §9.4 |
| Candidates and popcount | `search.code_candidates` = **32** (k' = 1,600 for 50 results); **64** (k' = 3,200) if the P2 gate at 1M reads below 0.95, then a 2-bit second stage. The hardware popcount is picked at run time (`popcnt` feature detection or an x86-64-v2 build; Apple Silicon `cnt`) | storage §10.1, §10.3; architecture §12; recall §3.1, §15 |
| 1M recall | Written as "**about 0.97-0.98, estimated, being confirmed**"; the S3 gate at 1M runs on a **pinned 1M real-embedding fixture** (a pinned corpus revision embedded by the pinned default model), rebuilt by a script and cached on the bench runner, not committed | evaluation §4, §5; plan P2, A2-5 |
| Lexical shape | Frequent terms (> 2 % of rows) **left out of candidate generation but kept for scoring**: candidates from a `MATCH` over the non-frequent terms (top `4 × limit` by FTS5's BM25), then the core adds each frequent term's BM25 with FTS5's formula (k1 1.2, b 0.75, column weights 1.0 / 0.6), cached per-term document counts (`fts5vocab`, `WHERE term = ?`) and the average row length. Frequent-only queries take the newest 2,000 matches **without `rank` or `bm25()`** and are scored the same way. The core's tokenizer is a port of FTS5's `porter unicode61 remove_diacritics 2`, with a parity test against FTS5. From P1a, since the 8 ms budget at 100k needs it | storage §1, §10.3; recall §3.1, §15; architecture §12; plan P1a, §6 |
| Lexical budgets | **H16 at 1M ≤ 60 ms p95 for queries with non-frequent terms** (mixed and rare-only questions; owner re-budget; S-6 55.2 and 53.2 ms); frequent-only keeps ≤ 25 ms at 1M (6.9 ms); every class keeps ≤ 8 ms at 100k (≤ 6.7 ms). `recall` lexical + graph at 1M ≤ 70 ms (was 50); the full-recall rows at 1M are unchanged, because the lexical, graph and vector generators and the query embedding run concurrently | storage §10.1, §10.3; architecture §8; plan A2-5; REQ-01 |
| Lexical quality gate | Within 1 point of NDCG@10 of the unwindowed shape **on the S3 corpus and on a pinned BEIR NQ subset** (rebuilt by script, not committed), with the caveat that NQ passages are about 5× longer than memories and overstate the loss | evaluation §4, §4.1 |
| Pruning engine | A later option, not scheduled: a lexical engine with dynamic pruning (block-max WAND: a dedicated index such as tantivy, or a BM25 index kept by the core) behind the lexical port. Entry criteria: 1M-memory stores become common, or mixed H16 misses ≤ 60 ms p95 at 1M on the reference runner. The owner can fund it sooner. Not Turso's tantivy-based FTS, which S-3 found experimental | storage §10.3; plan §4 |
| libSQL | Not adopted; SQLite stays the only embedded engine, Turso stays the deferred preference | storage §7.0, §10.3; plan spikes |

### New requirement changes RC-65 and RC-66

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-65 | Vector search over binary codes (the sign of each dimension), k' = 8k, with a recall gate on real embeddings | Codes centred on a fixed per-model mean shipped in the model manifest; 32 candidates per result (64 as the fallback); the hardware popcount; the 1M recall gate on a pinned real-embedding fixture; the 1M figure an estimate until the gate reads it | S-6 vectors |
| RC-66 | Frequent terms dropped from mixed queries; frequent-only queries ranked over the newest 2,000 matches; H16 ≤ 25 ms at 1M, unmeasured | Frequent terms kept for scoring in the core (FTS5-compatible tokenizer, parity test); the window without `bm25()`; the quality gate also on BEIR NQ; H16 at 1M ≤ 60 ms for queries with non-frequent terms and ≤ 25 ms for frequent-only; `recall` lexical + graph at 1M ≤ 70 ms | S-6 lexical, owner re-budget |

### New decisions AM-ADR-66 to 69

**AM-ADR-66 Centred binary codes, 32 candidates per result** (RC-65; amends AM-ADR-48). *Context*:
on real embeddings from the default model, the plain sign codes with k' = 8k reached recall@50 0.876
at 100k and about 0.83 at 1M (estimated), against 0.95; the model's embeddings are lopsided (mean
norm 0.83). *Decision*: the code is the sign of `v − μ`, with `μ` a constant of the model's
embedding space computed once from a pinned reference corpus, shipped in the manifest and stored in
`embedding_spaces.code_center`; a different centre is a different space. `code_candidates` = 32
(k' = 1,600), 64 as the documented fallback; the popcount instruction picked at run time. The 1M
recall (about 0.97-0.98) is an estimate until the P2 gate measures it on a pinned 1M fixture.
*Alternatives*: plain codes with 32-64 candidates (0.977-0.993 at 100k, less margin at the same
cost); a centred Hamming stage followed by int8 (0.993, 441 MB per 1M) or 2-bit codes (0.991, 153 MB
per 1M; kept as the second fallback); full table-lookup scans (53-122 ms at 1M); HNSW (0.977 at 4 ms,
but about 4.4 GB per 1M and a 99 s build per 100k); libSQL's DiskANN index (S-8: 0.773 with
`float1bit`, 0.994 with `float8` at 26.6 KB per memory and 8-14 ms per insert; files stock SQLite
cannot check). *Consequences*: the same 57 B per memory and the same scan; a rerank of 1,600 rows
(about 6 ms at 1M); a 1.5 KB centre per space; a release that changes the centre triggers a
model-free recode, not a re-embedding. *Round 11*: confirmed on 1M real vectors (0.977, and 0.969
for questions, the worst 5 % of queries 0.86-0.88; 22.7 ms p95); plain codes with the same 1,600
candidates fail for questions (0.946), so centring is required; the 1M estimates were within ±0.02.
The codes moved to a table of their own (AM-ADR-70).

**AM-ADR-67 Frequent terms scored in the core; H16 re-budgeted at 1M** (RC-66; amends AM-ADR-47).
*Context*: S-6 found the windowed shape losing 8.64 points of NDCG@10 on NQ and frequent-only
queries at 54 ms p95 at 1M; and real questions at 1M cost about 55 ms whatever the shape, because
FTS5 scores every match of their mid-frequency terms. *Decision*: frequent terms stay out of the
`MATCH` and are scored in the core on the top 200 candidates with FTS5's BM25 and a ported
FTS5-compatible tokenizer (parity test); frequent-only queries take the newest 2,000 matches without
`bm25()`; per-term document counts looked up per term and cached. Owner re-budget: H16 at 1M ≤ 60 ms
p95 for queries with non-frequent terms, ≤ 25 ms for frequent-only; `recall` lexical + graph at 1M
≤ 70 ms; 100k budgets unchanged. *Alternatives*: a 0.5 % threshold (meets 25 ms, -7 points); a 10 %
threshold (-0.84 points, but keeps 100k-match terms in the `MATCH`); a posting budget (-13.5
points); a temporary FTS5 table as the tokenizer (exact but slow); a pruning engine now (AM-ADR-68).
*Consequences*: -0.35 points against unrestricted ranking on NQ; about 600 lines of ported
tokenizer kept at parity with the bundled SQLite; the 1M lexical budget is honest rather than
aspirational. *Round 11*: amended by AM-ADR-71 (frequent only above max(2 %, 500 rows); absent
terms dropped and reported) and AM-ADR-72 (≤ 70 ms at 1M after a re-time with 300 questions).

**AM-ADR-68 Pruning lexical engine as a later option**. *Decision*: a lexical engine with dynamic
pruning (block-max WAND; a dedicated index such as tantivy, or a BM25 index kept by the core) may
replace FTS5 ranking behind the lexical port when 1M-memory stores become common in deployments or
mixed H16 misses ≤ 60 ms p95 at 1M on the reference runner; the owner can fund it sooner. Acceptance
in [plan §4](agent-memory-implementation-plan.md#4-phases). *Alternatives*: Turso's tantivy-based FTS
(experimental in S-3); nothing (the re-budget stands). *Consequences*: the lexical port keeps the
ranking contract (BM25 over all query terms, the S3 and NQ gates) engine-neutral. *Round 11*: the
trigger is now measured: mixed H16 at 1M 65.7 ms and rare-only 68.8 ms p95 against the 70 ms budget
(S-6 re-time); the entry criterion is H16 above 70 ms p95 at 1M on the reference runner in the P2
bench, with at least 300 questions per class.

**AM-ADR-69 libSQL not adopted** (confirms AM-ADR-46). *Decision*: SQLite (rusqlite, bundled) stays
the only embedded engine; libSQL is recorded in the backend history. *Alternatives*: libSQL as the
engine or as an optional backend; its vector index. *Consequences*: none for the design; if
encryption at rest is ever needed, SQLCipher or SQLite3MultipleCiphers over a current SQLite do not
require libSQL.

### Judgement calls

| Call | Choice | Why |
| --- | --- | --- |
| Which 1M lexical queries get the 60 ms budget | Every query with non-frequent terms (mixed and rare-only), not mixed alone; frequent-only keeps 25 ms | S-6 measured rare-only questions at 53.2 ms p95 at 1M; a 25 ms budget for them would be known to fail. The 100k budget stays 8 ms (met at ≤ 6.7 ms) |
| S-8's window figure | Cited as measured: newest 2,000 **with** `bm25()`, 3.9-4.4 ms p50 at 1M, on one synthetic term in 10 % of rows | It is consistent with S-6: `bm25()`'s count grows with each term's matches, and S-6's frequent-only queries carry several terms matching up to 62 % of rows (26 / 47 ms) |
| Where the centre lives | In the model manifest, copied into the space; a new centre is a new space | The centre is a property of the model (two corpora gave the same recall); codes and queries can never disagree, and a store needs no statistics pass |
| Recode without a new job kind | The `reembed` job copies f32 vectors and recomputes codes when only the centre changed | No IDL or job-enum change; the switch is the same atomic space swap |
| Embedding space name | Gains the centre hash prefix | `name` is `UNIQUE`; two spaces of one model with different centres must coexist during a recode |
| When the lexical completion ships | P1a, with the tokenizer parity test; the NQ gate in the P1a S3 subset | Unrestricted ranking misses 8 ms at 100k (137 ms p95 for real questions), and the shape without completion fails quality |
| Fallback order for vectors | k' = 64k before a 2-bit stage | No memory or schema change; 29 ms p95 at 1M is within 40 |
| 1M fixture | Not committed; rebuilt by script from pinned inputs and cached on the bench runner | About 2 GB of vectors and CC BY-SA text; about 1.8 h of embedding on a quiet 4-vCPU machine |

### Open questions for the owner

One, optional: whether to fund the pruning lexical engine before its entry criteria are met. Nothing
else waits on the owner; the 1M vector recall is confirmed by the P2 gate, not by a decision.

### Document changes (round 10)

| File | Change |
| --- | --- |
| [agent-memory-storage.md](agent-memory-storage.md) | §1 vector and lexical rows; §7.0 libSQL paragraph; DDL (`code_center`, `center_hash`, space name, code comment, k' = 32k); H16, H17, H32 rows; §10.1 H16 split and the 1M re-budget, H17 and H32 rerank of 32k; §10.3 rewritten (lexical steps with S-6 numbers, the remaining 1M cost, the pruning option, centred codes, candidates, popcount, alternatives table); §11 cache row; §15 lexical and vector row |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | §9.3 the code centre in the pinned manifest; §9.4 centres per space and the model-free recode |
| [agent-memory-architecture.md](agent-memory-architecture.md), [agent-memory-recall.md](agent-memory-recall.md) | §8 `recall` lexical + graph at 1M ≤ 70 ms and why full recall still fits; §12 `code_candidates = 32` and the frequent-term comments; recall §3.1 lexical and vector generators, §15 costs |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | S3 gates with S-6's measured values, the pinned 1M fixture, the NQ gate and the hybrid result; §4.1 subsets; §5 the 1M bench per query class |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md), [README.md](README.md) | Spike table (S-6, S-8 closed), P1a lexical completion and centred codes, A1a-3, P2 scope, A2-5, the pruning-engine option, the Turso milestone's tokenizer note, unit tests, risks (mitigated); RC-65 and RC-66; status |
| [S3 fixture](../crates/agent-memory-testkit/fixtures/traces/s03_retrieval_p1a.jsonl) | The meta line's note on later sets (the frequent-term gate in the P1a bench with BEIR NQ, the 1M recall gate on the pinned fixture), regenerated by its generator; no step changed; the validator passes |

## Round 9 (2026-12-02): spike S-7 (fleet, power loss, write concurrency, S-PG)

Spike S-7 ([results](../spikes/fleet-durability/RESULTS.md)) tested the SQLite write path under
simulated power loss, a fleet of 2,000 stores, writer lanes for one agent and for 100 agents, and
the Postgres `schema_per_agent` threshold (S-PG). It ran on a shared 4-vCPU Firecracker VM with a
virtio disk whose fsync p50 moved between 1 and 4 ms during the day, with other spikes' jobs often
running: counts and sizes are firm, and every fsync-bound latency is re-measured on the reference
runner's NVMe before a budget is accepted or re-budgeted. S-6 (search at scale) and S-8 (libSQL)
are still running; nothing here touches search (storage §10.3) or the backend choice.

### Results

| Part | Result |
| --- | --- |
| Power loss (LazyFS, which discards unsynced data) | **Pass.** `synchronous = FULL`: 60 faults during savepoint-per-operation group commits, 0 of 36,944 acknowledged operations lost, 0 partial batches; `integrity_check`, foreign keys and FTS consistent every time. Spool: 60 faults, 0 of 16,270 acknowledged records lost. Negative controls lost data as they must: `NORMAL` lost 1,666 acknowledged operations in 17 of 20 faults (never atomicity); the spool without its record fsync lost every record. Spooled write on the real disk 1.32 / 4.50 ms p50 / p95. Not covered: lost metadata (directory fsync, WAL creation and truncation) and torn sectors |
| Fleet (2,000 stores × 10k, LRU 256) | **Holds structurally**: about 1,080 descriptors and about 200 MiB of RSS with 64 readers; hit rates 45 / 66 / 82 % at Zipf 0.8 / 1.0 / 1.2. Open + schema check 1.3 / 1.7 ms warm, **7.6 / 20.6 ms cold**; first request to a closed store +3.2 / 4.2 ms warm, **+21 / 76 ms cold**; closed-store requests in the mix 12-20 ms p50, 26-78 ms p95, against "+ ≤ 5 ms". The page-cache rule did not add up (2 MiB × 320 connections > 256 MiB) and the parsed schema (0.5 MiB per connection) was in no budget. The fleet is 24-30 GB without vectors, about 60 GB with |
| Lazy migration | 1.6 s per cold 10k store, about 53 minutes for 2,000, mostly SQLite checking every row of `memories` on `ADD COLUMN` to a `STRICT` table with CHECK constraints |
| Write concurrency | (a) One agent, 16 writers: 1,501 acks/s, ack p95 19 ms (targets ≥ 2,000/s, ≤ 5 ms); limits: about 0.4 ms of CPU per `remember` and a bare fsync p95 of 5.5 ms on this disk; the 2 ms collection window only added latency. (b) 100 agents, one writer each: **730 acks/s, ack p50 110 ms, p95 292 ms**, because 4 writer threads each hold one fsync; fsync contention is not the cause (16 parallel fsyncs on 16 files: 8,494/s, one thread: 242/s); a `syncfs` syncer gave +43 to +131 % even under load |
| S-PG (Postgres 16) | **Closed.** Hot requests flat from 100 to 5,000 schemas (2.2-2.7 ms p50 warm), the same as `shared` with RLS (2.9 ms). Per agent: 202 `pg_class` rows, 1,158 `pg_attribute` rows, 0.68 MiB of catalog, 1.9 MiB of disk, 202 files (5,000 agents: 1.01M relations, 3.4 GiB of catalog, a million files). Backend memory 0.28 MiB per schema touched on the hot path, 0.78 MiB with every table (1.4 GiB for one backend at 5,000). `pg_dump -n` of one agent 1.9 / 29 / 156 s at 100 / 1,000 / 5,000 (per-agent backup O(N²)); the whole-database dump failed at 1,000 with the default lock table. Creating an agent about 240 ms (`shared`: 0.7 ms); migrating all 5,000 schemas 23 s |
| Disk per memory | 1.2-1.5 KB measured (budget 2.5 KB) |

### Decisions

| Area | Decision | Where |
| --- | --- | --- |
| Durable commits off the CPU threads | A lane thread never waits on an fsync. **Design A (default)**: the prepared transaction commits with `FULL` on a commit pool of up to 64 threads, relying on SQLite's own durability logic (directory sync included). **Design B (optional)**: `NORMAL` commits and a WAL-sync stage (Linux `files`, up to 64 in flight, or `syncfs`; macOS `F_FULLFSYNC` rounds), with `PERSIST_WAL`, a directory fsync per new WAL inode, a `(st_dev, st_ino)` check of its descriptor, and `syncfs` refused unless the data root is its own file system; B becomes the default only if the reference bench shows a clear gain (≥ 25 %). No collection window. Idempotent replays wait for their row's batch to be durable; with B readers may see a batch before it is durable (round 9 review) | storage §7.1, §7.2, §7.3; ingestion §3.1, §3.3, §3.6, §3.8; architecture §7, §12 |
| Durability rule | An acknowledgement, an admin operation's answer, an idempotency row or a spool replay's answer is never released on a `NORMAL` commit alone (the stage's sync, or a `FULL` commit where no stage runs) | storage §7.1; architecture §7 |
| Budgets | Kept, with the caveat that every fsync-bound number is re-measured on the reference NVMe: ack p95 ≤ 5 ms (one agent), new ≤ 10 ms with 100 agents writing one at a time at 2,000 acks/s; capacity ≥ 2,000/s for one agent and ≥ 10,000/s across 100 agents with **one writer per agent** | storage §7.3; ingestion §3.3; architecture §8 |
| Fleet store manager | Descriptor formula (writer 3, the WAL-sync stage 1 with design B, each reader 2, 1 deferred); readers `max_open / 2`; a fixed page-cache split (readers 1.5 MiB, writers 256 KiB) and the parsed schema in the RSS budget; `malloc_trim` after evictions; eviction and idle close on a closer thread; prefetch on open; warm and cold open costs stated separately, with a cold budget (+ ≤ 25 ms at 10k on NVMe) | storage §7.2; architecture §8, §12 |
| Migration style | No `ADD COLUMN` on large tables: new data in new tables keyed by `rid`, constraints on the new table and in the core; reshapes grouped into schema majors by create-copy-swap; stores served on their old schema when every pending step allows; per-table checks; backups only before rewrites | storage §13 |
| Postgres `schema_per_agent` | Measured costs replace the estimates; 1,000 agents per database is a ceiling; agent affinity, recycling after 200 distinct schemas, maintenance on short-lived connections, `max_locks_per_transaction` ≥ 64 × agents / (`max_connections` + `max_prepared_transactions`) and export-stream per-agent backups (above about 100 agents) are mandatory; create-agent about 240 ms; `shared` recommended when agents are created often | storage §8.1, §8.2, §12 |
| Power-loss test policy | The LazyFS suite in CI with mandatory negative controls, and a block-level metadata test (`dm-log-writes`) on the reference runner before the P1b exit; the Turso entry criterion reuses them | evaluation §5; storage §7.0, §15; plan §4, §6 |
| Disk | 1.2-1.5 KB per memory; the fleet bench needs about 30 GB without vectors and 60 GB with | storage §10.1; evaluation §5 |

### New requirement changes RC-60 to RC-64

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-60 | Writer lanes group-commit with one fsync per batch held by a writer thread | Durable commits run off the CPU writer threads, many in flight (a `FULL` commit pool by default, a WAL-sync stage if it clearly wins), and acknowledgements follow the durable commit; ack budgets for many agents with one writer each | S-7 (b) |
| RC-61 | A power-loss test "before the first release", unspecified | A LazyFS power-loss suite with mandatory negative controls in CI, and a block-level metadata test before the P1b exit | S-7 power loss |
| RC-62 | First request to a closed store + ≤ 5 ms | Warm and cold opens budgeted separately; a fleet larger than RAM is the normal case | S-7 fleet |
| RC-63 | Lazy migrations on first open, the store `unavailable` meanwhile | Cheap migration steps (no `ADD COLUMN` on large tables), run in the background, the store served on its old schema where a step allows | S-7 migration |
| RC-64 | `schema_per_agent` up to 1,000 agents, to be confirmed by S-PG, with optional mitigations | 1,000 agents per database confirmed as a ceiling, with its conditions mandatory | S-PG |

### New decisions AM-ADR-61 to 65

**AM-ADR-61 Durable commits off the CPU threads** (RC-60; amends AM-ADR-27 and AM-ADR-19; revised in
the round-9 review). *Context*: with one fsync per acknowledgement held by a writer thread, at most
`min(cores, 8)` fsyncs are in flight; 100 agents writing one at a time got 730 acks/s and an ack p95
of 292 ms, while 16 parallel fsyncs on 16 files reached 8,494/s. *Decision*: the CPU work of a batch
(statements, savepoints) runs on the lane threads, which never wait on an fsync; the durable commit
runs elsewhere with many in flight, and acknowledgements follow it. **Design A, the default**: the
prepared transaction commits with `synchronous = FULL` on a commit pool sized for I/O concurrency (up
to 64 threads blocked in `COMMIT`); it relies entirely on SQLite's durability logic, including the
directory sync of a newly created WAL, and touches no WAL internals. **Design B, an optional
optimisation**: lanes commit with `NORMAL` and a stage makes the WAL durable (Linux `fdatasync` per
dirty `-wal`, up to 64 in flight, or one `syncfs()` per round; macOS one `F_FULLFSYNC` per round),
which coalesces several batches of one store into one sync and syncs many stores per round; it must
set `SQLITE_FCNTL_PERSIST_WAL`, fsync the store directory before releasing anything that depends on
a WAL inode it has not seen, open its descriptor only after SQLite created the WAL (never
`O_CREAT`) and check `(st_dev, st_ino)` against the path at open, after `wal_checkpoint(TRUNCATE)` and
after any reopen (on a mismatch: reopen, sync file and directory, then release), and run `syncfs`
only when the data root's `st_dev` differs from its parent's (refused at startup otherwise).
**Decision rule**: B becomes the default only if the reference runner's bench (evaluation §5) shows
at least 25 % more acknowledgements per second within the ack p95 budget, or a 25 % lower ack p95 at
the same offered load, in the 100-agent case, with no loss in the one-agent case; otherwise A stays
the default and B an option. Whichever runs must pass the LazyFS suite and the `dm-log-writes`
metadata test, with the cases of WAL creation, reopen after eviction, `wal_checkpoint(TRUNCATE)`
followed by writes and `journal_size_limit` truncation. No collection window. *Alternatives*: fsyncs
held by the CPU threads (S-7's failure); a fixed 2 ms collection window (only added latency).
*Consequences*: an acknowledgement still means durable under both designs; A costs threads blocked
in I/O, B costs WAL-level code that must get metadata and inode cases right (hence the explicit
tests); with B readers can see a batch before it is durable, and a power cut in that window removes
it as if never written. S-7 measured only B's `syncfs` form; A with a large pool is unmeasured.

**AM-ADR-62 Cheap migration steps** (RC-63; amends AM-ADR-27). *Context*: SQLite checks every row of
a `STRICT` table, or one with CHECK constraints, on each `ADD COLUMN`: 1.6 s per cold 10k store,
about 53 minutes for 2,000, much more at 1M. *Decision*: no `ADD COLUMN` on a large table; new data
goes into a new table keyed by `rid` (a sparse one-to-one extension) or a table for the new concept,
with its constraints on the new, empty table and in the core; reshapes are grouped into rare schema
majors done by create-copy-swap in the background; each step declares whether a store can be served
before it, and such stores open at once on their old schema while the background migrator catches
up; checks per touched table; backups only before rewrites. *Alternatives*: drop `STRICT` and CHECK
from large tables (cheap `ADD COLUMN`, but the database's own type and constraint checks on the most
important tables would be lost); accept O(rows) steps with the store `unavailable` meanwhile (minutes
at 1M). *Consequences*: steps cost milliseconds per store; an occasional join for extension data;
the same shape on Postgres, where `ADD COLUMN` is cheap anyway.

**AM-ADR-63 `schema_per_agent` conditions** (RC-64; amends AM-ADR-28). *Decision*: 1,000 agents per
database is a ceiling; agent-affinity pooling, backend recycling after 200 distinct schemas,
maintenance on short-lived connections, `max_locks_per_transaction` sized by the installer and
per-agent backup by the export stream (never `pg_dump -n` above about 100 agents) are part of the
layout; `shared` is recommended when agents are created often and required above 1,000.
*Alternatives*: move the threshold (nothing breaks abruptly below 1,000: every cost is linear);
`shared` only (gives up per-agent schemas, `DROP SCHEMA` and per-agent dumps at small scale).
*Consequences*: a pooled backend's memory stays bounded (0.28 MiB per schema touched); per-agent
backup stays O(agent).

**AM-ADR-64 Power-loss test policy** (RC-61). *Decision*: the LazyFS suite of S-7 runs in CI on
Linux (≥ 50 faults, zero lost acknowledged operations, partial batches or inconsistencies, through
the durable-commit design that runs, with the explicit cases of WAL creation, reopen after eviction,
`wal_checkpoint(TRUNCATE)` followed by writes and `journal_size_limit` truncation; the spool likewise),
with **mandatory negative controls** that must lose data
(`NORMAL` without a sync, the spool without its record fsync); a block-level test with
`dm-log-writes`, replayed to every flush, covers metadata and runs on the reference runner before
the P1b exit; macOS uses a VM power-off test. *Alternatives*: `kill -9` only (keeps the page cache:
proves nothing about power loss); LazyFS alone (misses directory fsyncs and WAL creation).
*Consequences*: a harness that cannot detect loss fails by itself; Turso's power-loss entry
criterion is this same suite.

**AM-ADR-65 Store manager corrections and a cold-open budget** (RC-62; amends AM-ADR-27).
*Decision*: the measured descriptor formula; readers sized at `max_open / 2` and kept with recently
used stores; a fixed page-cache split and the parsed schema in the RSS budget; eviction and idle
close on a closer thread; prefetch on open; the first request to a closed store budgeted warm
(+ ≤ 5 ms) and cold (+ ≤ 25 ms at 10k, on NVMe, to be measured). *Alternatives*: keep "+ ≤ 5 ms" for
every closed store (true only when the file is cached, which a fleet larger than RAM is not); more
RAM (does not scale with agents). *Consequences*: honest fleet budgets; more readers cost about
0.5 MiB of parsed schema each.

### Judgement calls

| Call | Choice | Why |
| --- | --- | --- |
| Durable-commit design (revised after the coordinator's review) | A `FULL` commit pool by default; the WAL-sync stage only if the reference bench shows a ≥ 25 % gain | A relies on SQLite's own durability logic, directory sync included; B's advantages (coalescing per store, `syncfs` or `F_FULLFSYNC` rounds) must pay for the WAL-level code it adds. Within B, per-store `fdatasync` by default and `syncfs` only on a dedicated data file system (checked by `st_dev` at startup) |
| The durability rule's wording | "Never released on a `NORMAL` commit alone" instead of "never commits with `NORMAL`" | With design B every lane commit is `NORMAL`; what matters is that nothing answers a caller before its commit is durable |
| Registry writes | `FULL` commits | Low rate, one file; simpler |
| Cold-open budget | + ≤ 25 ms p95 at 10k (30 at 100k, 50 at 1M) on NVMe | S-7's +76 ms came from 0.3-1 ms random reads on a virtual disk; about 60-100 such reads take 5-10 ms on NVMe; prefetch on open helps further. Re-measured before acceptance, not loosened before |
| Many-agents ack budget | p95 ≤ 10 ms at 2,000 acks/s (100 agents × the nominal 20/s) | The case that needs cross-store fsync overlap; one agent keeps ≤ 5 ms |
| Readers | `max_open / 2` (128) | 64 readers for 256 stores made 22-57 % of hits open a reader first; each reader costs 2 descriptors and about 0.5 MiB of parsed schema |
| Extension tables over dropping `STRICT` | Extension tables | Keeps database-level checks on the hottest tables |

### Open questions for the owner

None.

### Document changes (round 9)

| File | Change |
| --- | --- |
| [agent-memory-storage.md](agent-memory-storage.md) | §7.0 power-loss result and limits; §7.1 the durability rule; §7.2 descriptors, readers, page cache, parsed schema, closer thread, warm and cold open costs; §7.3 no collection window, the durability stage, budgets with the reference-runner caveat; §8.1 measured costs, the ceiling and mandatory conditions; §8.2 create-agent time; §10.1 disk per memory and the ack row; §12 per-agent Postgres backup; §13 migration cost and style; §15 power-loss row |
| [agent-memory-ingestion.md](agent-memory-ingestion.md) | §3.1 diagram and the durability note; §3.3 many-agents ack budget; §3.6 power loss; §3.8 side-effect durability |
| [agent-memory-architecture.md](agent-memory-architecture.md) | §7 writes and durability rows; §8 many-agents ack row, warm and cold open rows, fleet paragraph; §12 `durability_sync`, `readers`, page-cache comment |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | §5 fleet bench (Zipf hit rates, cold and warm, disk), concurrency bench (one writer per agent, open and closed loop), migration bench, the LazyFS power-loss suite with negative controls, the block-level metadata test, the Postgres regression bench, the reference-runner caveat |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md), [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md) | Spike table (S-PG and S-7 closed), P1a store manager and durability stage, A1a-6, A1b-5, P4 Postgres item, CI crash tests, Turso criterion, risks (fsync-bound writes, migrations, fleet, Postgres); the spool record fsync and the measured spool and renewal numbers; RC-60 to RC-64 |

## Round 8 (2026-12-02): spike S-5, Linux half

Spike S-5's Linux half is finished ([results](../spikes/credentials-linux/RESULTS.md)): credentials,
keystores and polkit admin presence with unsigned binaries, on a 4-vCPU Firecracker VM (Ubuntu 24.04
userland, polkit 124, no logind on the VM itself; session behaviour measured in a `systemd-nspawn`
container with logind; no hardware TPM, swtpm instead). The macOS half is paused by the owner. Three
spikes are still running (S-6 search at scale, S-7 fleet, durability and Postgres, S-8 libSQL);
nothing here touches storage or search.

### Results

| Item | Result | Phase |
| --- | --- | --- |
| `0600` key file | Works in the light CLI: +15.6 KB, no crate (`ring` is already linked). Created atomically, never replaces an existing key; loads refuse a mode other than `0600`, another owner, a symlink and a directory that is not `0700`; every corruption tried is detected. Load + sign in a fresh process: 1.68 / 2.11 ms p50 / p95, the VM's exec floor (1.64 / 2.12 ms) | P0 |
| Kernel keyring token cache | The user keyring `@u` with a timeout, through raw `add_key`/`keyctl` (+5.2 KB, no crate). Readable by every process of the same user; survives logout until reboot. **Docker's default seccomp profile blocks it (`EPERM`)**, and a user namespace gets its own `@u`, so the `$XDG_RUNTIME_DIR` file is the fallback (also on `EDQUOT`). Get in a fresh process: 1.53 / 1.98 ms | P1a |
| Secret Service | Only a hand-written D-Bus client fits the light CLI (+24.3 KB, no crate); zbus adds 50 linked crates and libdbus eight C libraries. **The hand-written client made gnome-keyring 46.1 abort** after about 80 calls (about 1,000 with `Session.Close`); zbus, libdbus and libsecret survived 1,500 calls each; cause not found. A locked collection fails in 5-12 ms without a prompt | P1b, behind a soak test |
| TPM 2.0 | Non-exportable P-256 key on swtpm (`Duplicate` refused; the blob fails on another TPM). `tss-esapi` adds 23 crates and links `libtss2-*` and **OpenSSL's `libcrypto`**, which the light CLI bans: a helper. Load + sign + flush 8.2 / 10.2 ms on swtpm (hardware unmeasured). On Ubuntu `/dev/tpmrm0` is `0660 tss:tss` | P2, helper |
| polkit presence | **Not pty-proof.** A same-user process that knows the user's password registers an authentication agent for the admin client (`pkttyagent --process` on a pty it drives, or its own D-Bus agent) and gets the check authorized; with an empty password (`nullok`, Ubuntu's default) with no input at all. In a real logind session the attacker's process-scoped agent took the prompt from the session's agent. The only subject that would prevent it, `unix-session`, crashes polkitd 124 (an upstream bug, also in master). A wrong password is refused. Also: `_keep` retains authorizations, an `imply` or rule pre-authorizes, and the admin client's token was readable from `/proc/<pid>/mem` until `PR_SET_DUMPABLE=0` | P1a, as a password check |

Decision rule: every Linux row works unsigned or moves (met); signing ≤ 100 ms (met: p95 2.1 ms
file, 10.2 ms TPM on swtpm); "polkit presence cannot be answered through a pty" **failed**, and holds
only as "cannot be answered without the user's password" (met), which is the rule from now on.

### Decisions

The owner delegated the details: best practice, stated honestly.

| Area | Decision | Where |
| --- | --- | --- |
| The Linux mechanism | Renamed the **polkit password check**: it stops an agent that does not know the user's password, not one that knows or learns it (typed into its terminal, in its context or files, phished), and an empty password defeats it | access §1, §6.5, §8; architecture §9; server and CLI; protocol §7.6 |
| Hardening | Subject: the client's process by pidfd (polkit ≥ 124) or pid + start time + uid, never a bare pid; only for clients in a local graphical logind session; never the session subject until polkit is fixed; action defaults `no` / `no` / `auth_self`, never `_keep`, no `imply`; the CLI never registers a polkit agent and never prompts in a terminal; the admin client sets `PR_SET_DUMPABLE=0`; `status` and `init` warn `admin_presence_bypassed` (pre-authorized), `admin_presence_weak` (empty password, treated as no presence) and `admin_presence_unavailable` (locked password); the `owner` annotation is required for a server under its own OS user | access §6.5; interfaces §3.2, §14.2 |
| Strong presence | **FIDO2 security key** (a hardware passkey; CTAP2 user presence, a touch), recommended on Linux, local or remote over TLS; `auth.admin_presence = "fido2"` makes it mandatory; the polkit check stays the zero-setup default | access §6.5; interfaces §14.9, §14.10; storage §7.5; architecture §12 |
| Where FIDO2 lives | In the **`agent-memory-keys` helper**, shared with the TPM keystore: CTAP2 needs a HID transport and a CBOR codec, and libfido2 (what OpenSSH uses) is a C library; the light agent CLI links no C library and spawns the helper only for admin commands and token renewals | access §6.5; architecture §4, §11; plan §2 |
| FIDO2 phase | **P2**, pulled forward from P3b: the helper is built in P2 for TPM anyway, so FIDO2 adds no new binary, packaging or spawn protocol, and Linux owners get real presence a phase earlier; remote use needs only the TLS path of P1a | plan §4 |
| Audit | Presence method on every admin token and operation: `polkit-password`, `fido2`, `service`, `unprotected` (`touch-id` with signed builds) | access §6.5, §6.7; storage §7.5 |
| Keystores and cache | File keystore in its S-5 format (P0); `@u` keyring cache with the runtime-file fallback (P1a); Secret Service through a built-in client after a 10,000-call soak test against gnome-keyring and KWallet, never calling `Unlock` (P1b); TPM through the helper, `/dev/tpmrm0`, `tss` group (P2); the light CLI's closure excludes zbus, libdbus, `tss-esapi` and FIDO2 or HID libraries | access §6.2, §6.4; plan §3, §4 |
| Threat model | Added: a same-user agent that knows or learns the password; empty passwords; X11 input injection; same-user memory reads of an admin token (blocked by `PR_SET_DUMPABLE=0`, not against root or a ptrace-capable process); tokens in the keyring readable by same-user processes | access §8 |
| Tests | AC-10 rewritten (cannot be answered without the password; the CLI never prompts in a terminal; empty-password and pre-authorized setups flagged); AC-11 with the S-5 file, Secret Service and TPM cases; AC-16 keyring cache; AC-17 FIDO2 (P2); evaluation S10 wording | access §10; evaluation §4; plan §4, §6 |
| Follow-up | Report the polkitd 124 crash on a `unix-session` subject upstream; revisit the session subject for Wayland sessions once fixed | plan §4, §7 |

### New requirement changes RC-57 to RC-59

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-57 | Admin credentials sit behind user presence; polkit on Linux; "a pty cannot answer" | On Linux by default the **polkit password check**, named as a knowledge check, with its hardening and `status` self-checks | S-5 (polkit) |
| RC-58 | FIDO2 admin keys for remote administration in P3b | A **FIDO2 security key** as the strong admin presence, recommended on Linux, local and remote, from P2; the owner can make it mandatory | S-5 (polkit); owner delegation |
| RC-59 | Linux keystores (TPM, Secret Service, file) and the keyring cache pending S-5 | File keystore P0; `@u` keyring cache with a runtime-file fallback P1a; Secret Service P1b after a soak test; TPM P2 in a helper | S-5 |

### New decisions AM-ADR-58 to 60

**AM-ADR-58 The polkit password check** (*superseded by AM-ADR-77 in round 18*; amends AM-ADR-40; corrects the round-4 claim that a pty
cannot answer the polkit dialog). *Context*: S-5 showed that on polkit 124 a same-user process that
knows the user's password answers the check through an authentication agent it registers, which
takes precedence over the desktop's agent, and that an empty password needs no input; the only
subject that routes the prompt to the session's agent alone crashes polkitd. *Decision*: keep polkit
as the zero-setup default on Linux, call it the polkit password check, and harden it: the client's
process by pidfd (or pid, start time and uid), local graphical sessions only, no session subject
until polkit is fixed, defaults `no` / `no` / `auth_self` without `_keep` or `imply`, no polkit agent
and no terminal prompt from the CLI, a non-dumpable admin client, and `status` warnings for
pre-authorized actions, empty passwords and locked passwords. *Alternatives*: drop polkit (no
zero-setup admin on Linux at all); `pam_u2f` in `/etc/pam.d/polkit-1` (needs root and system PAM
changes; FIDO2 in agent-memory gives the same touch without them); the session subject (crashes
polkitd 124). *Consequences*: the threat model and AC-10 state what it stops and what it does not;
owners who need real presence use FIDO2 or a server under its own OS user.

**AM-ADR-59 FIDO2 strong presence and the `agent-memory-keys` helper** (*amended by AM-ADR-77 in
round 18: FIDO2 admin keys are an optional later hardening, P2 or later, never a mandatory presence;
the helper holds the TPM keystore*; amends AM-ADR-40; moves
FIDO2 admin keys from P3b to P2). *Decision*: a FIDO2 security key (CTAP2 user presence: a touch)
is the recommended admin presence on Linux and works locally and over TLS; the assertion covers the
proof's canonical bytes for the relying party `agent-memory:<server id>`, and the server checks the
user-presence flag and a rising signature counter; `auth.admin_presence = "fido2"` makes it
mandatory for person admins. CTAP2 lives with the TPM keystore in the helper `agent-memory-keys`,
which may link C libraries (libfido2, `libtss2`, `libcrypto`); the light CLI spawns it only for
admin commands and token renewals. *Alternatives*: FIDO2 inside the light CLI (a HID transport, a
CBOR codec and, for a mature stack, a C library in every agent call's binary); a separate FIDO2
helper (a second binary, packaging and spawn protocol for the same job); keeping P3b (Linux owners
would wait a phase longer for real presence while the helper already exists in P2); phone passkeys
over the hybrid transport (Bluetooth and a network relay; not in v1). *Consequences*: real presence
on Linux needs a security key; headless and remote servers get presence through remote
administration; the owner can require it.

**AM-ADR-60 Linux keystores and the token cache** (*amended by AM-ADR-77 in round 18: no Secret
Service; the `0600` key file is the Linux keystore and the `@u` keyring a cache*; amends AM-ADR-40). *Decision*: the `0600` key
file in the S-5 format from P0 (atomic create, never replace, refusals on mode, owner, symlink and
directory); access tokens in the kernel `@u` keyring with a timeout, through raw system calls, with
a `0600` file under `$XDG_RUNTIME_DIR` where the keyring is blocked or full, and no cache without
it; the Secret Service through a built-in D-Bus client in P1b only after a 10,000-call soak test,
never calling `Unlock`, falling back to the file; TPM keys in the helper from P2 through
`/dev/tpmrm0`. *Alternatives*: zbus or libdbus for the Secret Service (50 linked crates, or eight C
libraries); `linux-keyutils` (2 crates for the same calls); the session or persistent keyring (per
login, or nothing gained). *Consequences*: the light CLI grows by about 21 KB with no crate in P0
and P1a; Linux desktops use the file keystore until the Secret Service client passes its soak test,
which against a same-user agent protects as much.

### Judgement calls

| Call | Choice | Why |
| --- | --- | --- |
| FIDO2 placement | The `agent-memory-keys` helper, shared with TPM | Keeps the light CLI free of C libraries and HID code; one helper, one packaging and spawn path for both hardware-backed operations |
| FIDO2 phase | P2 (from P3b) | The helper exists in P2 for TPM; real presence a phase earlier at no extra binary |
| FIDO2 factor | User presence (a touch); a PIN not required | Presence is the property polkit cannot give; possession plus a touch is the factor; a PIN can be added later as an option |
| Passkeys | Security keys only in v1 | Phone passkeys need the hybrid transport (Bluetooth and a relay), which the helper's library does not offer |
| Empty password | Treated as no presence | It defeats the check with no input |
| Status words | `admin_presence_bypassed`, `admin_presence_weak`, `admin_presence_unavailable` added to the closed warning list | `status` must flag the setups the spike found |
| `AdminKeyKind` | `PRESENCE` renamed `FIDO2`, same number; `KeyProtection.FIDO2`, `KeyProof.authenticator_data` and `fido2_credential` fields added | Nothing has shipped; names say what the key is |

### Fixtures

Unchanged: no S10 expectation depends on the presence claim, and the validator passes. The
fixtures README's list of harness-level cases still describes AC-10 as "admin operations through a
pty without polkit presence"; its owner should reword it to the new AC-10 (this round did not edit
the fixtures).

### Open questions for the owner

None. The owner may make FIDO2 mandatory for admin (`auth.admin_presence = "fido2"`, from P2); the
default stays the polkit password check with FIDO2 recommended.

### Document changes (round 8)

| File | Change |
| --- | --- |
| [agent-memory-access.md](agent-memory-access.md) | §1 credentials and admin rows; §6.1; §6.2 Linux rows with phases, the key-file format and refusals, the S-5 split; §6.4 the `@u` cache and its fallback, the FIDO2 proof note; §6.5 the polkit password check and its rules, FIDO2 strong presence, audit methods; §6.7; §6.8; §7; §8 threat model; §9; AC-10, AC-11, AC-13, new AC-16 and AC-17 |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | §3.2 presence warnings; §7 and §8.16 admin keys; IDL: warnings comment, `KeyProof.authenticator_data`, `Hello.admin_presence` comment, `KeyProtection.FIDO2`, `AdminKeyKind.FIDO2`, `fido2_credential` fields |
| [agent-memory-protocol.md](agent-memory-protocol.md) | §7.6 rewritten as the polkit password check, with the FIDO2 path (Mermaid re-rendered) |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md) | Crate layout (`agent-memory-keys`), polkit action, closure test, port signatures, the S-5 row (Linux closed, macOS paused, the restated polkit rule, the upstream follow-up), P0, P1a, P1b, P2 (helper, TPM, FIDO2), P3b, acceptance A1a-7, A1b-6, A2-7, test plan, risks |
| [agent-memory-architecture.md](agent-memory-architecture.md), [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md), [agent-memory-storage.md](agent-memory-storage.md), [agent-memory-evaluation.md](agent-memory-evaluation.md), [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md) | Components, builds, security row, `unsafe` rule and `admin_presence` values; what the light CLI never contains, the admin token row, `init`; registry DDL (`fido2` kind, credential id, counter, presence methods); S10 wording; RC-57 to RC-59 |

## Round 7 (2026-12-02): fixture findings

The P1a evaluation fixtures were written test-first, before any engine code
([fixtures README](../crates/agent-memory-testkit/fixtures/README.md)): traces for S1, S2 (with a
generated high-fan-out trace), S3 (300 memories, 62 graded queries), S4, S5, S7, S10 and S11, a
validator that checks every operation and field against the IDL of interfaces §14 and every spec
anchor against these documents, and the LongMemEval adapter design. Writing them exposed places
where the specs were silent, ambiguous or contradictory. They are recorded here as **FX-01 to
FX-43** (the author's numbers; REVIEW's F-01 to F-32 are the first round's), with the LongMemEval
gaps G1 to G7. Every one is resolved in the specs, and no fixture step is `assumed` any more.

Four spikes are still running (S-5, S-6, S-7, S-8); nothing here touches the credential rows, the
vector and lexical decisions at 1M, the durability claims or the backend choice beyond what a
finding required.

### Inputs

| Input | Source |
| --- | --- |
| 43 findings (no FX-08: the author's list skips that number), each with where, problem, proposed fix and what the fixtures assumed; top: FX-01, 02, 06, 19, 25, 26, 34, 43 | The fixture author's report, relayed by the coordinator |
| LongMemEval gaps G1 to G7 (G1, G2 and G4 to resolve) | `crates/agent-memory-testkit/fixtures/external/longmemeval.md` §5 |
| Lean for FX-06: kind hints (`EntityRef {name, kind?}`, `Triple.subject_kind/object_kind`), and "two people with one name" in S11's P1b subset; for FX-01: IDL fields or a bench-only engine call | Coordinator |

### Resolutions

Severity as reported: high = blocked a gate or made a fixture impossible; medium = changed
expectations; low = wording.

| FX | Sev. | Finding | Resolution | Changed |
| --- | --- | --- | --- | --- |
| FX-01 | high | The settle mode (`wait_until`, `wait_ms`) had no protocol form | **Bench-only engine control**, not IDL fields: `PipelineControl` (pause, resume, drain) in the testkit; no protocol field waits for a stage; hosts read `meta.pending` or `get`'s stage (AM-ADR-53, RC-54) | ingestion §3.4, evaluation §2, plan §2.1-§2.2 |
| FX-02 | high | Delivered rules existed only as lines of the RULES text | Typed `rules` (`DeliveredRule`, with `via` and path) in `RecallOutput`, `AboutOutput` and `PinnedBlock`, in delivery order; the gate reads them (AM-ADR-52, RC-53) | interfaces §8.2, §8.8, §14.4; recall §8; evaluation §3 |
| FX-03 | medium | `RecallInclude` defaults could not be expressed with plain bools | `optional bool` flags, each absent = `true` (`memories` was `false`: with `render: none` a recall returned nothing) | interfaces §8.2, §14.4 |
| FX-04 | medium | What `RecallOutput.memories` holds, and its order | The memories packed within `k` and `max_tokens`, descending final score, `score` set, never rules, external ones only with `include.untrusted` | interfaces §8.2; recall §10 |
| FX-05 | medium | Rules in graded relevance | R* holds memories only, graded 1-3; rules are measured by rule recall (the validator now refuses a rule in `active`) | evaluation §3 |
| FX-06 | high | P1a could not type entities, add aliases or create two people with one name | **Kind hints**: `RememberInput.entity_kinds` `{name: kind}` for names in `about` and `triple`, plus kinds implied by a predicate that allows one kind at an end; "two people with one name" stays in S11's P1b subset (it needs identities, `entity link`, P1b). One map instead of `EntityRef` and two `Triple` fields, see AM-ADR-54 (RC-55) | interfaces §8.1, §14.4; ingestion §11; storage §3.3; evaluation §4.1; plan P1a |
| FX-07 | medium | A memory valid only in the future is invisible to current reads | Stated: not current until `valid_from`; `list` with a future `as_of` or `valid_between` shows it; plans to recall now are written current, with dates in the text and `valid_to` at their end | architecture §2.1; interfaces §8.1 |
| FX-08 | — | (number not used in the report) | — | — |
| FX-09 | medium | `forbidden` or `not_found` for an agent credential naming another agent | The server always answers `not_found`; `forbidden` is the light CLI's, raised before any call when `--agent` differs from an injected token | interfaces §3.1, §5, I-7; access §2.1, AC-2 |
| FX-10 | medium | What the always-rules budget measures | The estimated tokens of the rendered RULES block of the active always-rules, header and ref lines included | recall §8; interfaces §8.9; architecture §12 |
| FX-11 | low | Reading a retracted memory | `get` returns it with `status` and `retired_reason`; `recall`, `about`, `relations`, `check`, `context` never; `list` only when `statuses` asks | interfaces §8.6, §8.11; architecture §2.1 |
| FX-12 | medium | `list --around` | Anchor = the ref's `valid_from` (`edge: start`, default) or `valid_to` (`end`, falling back); `after` → `(anchor, anchor + d]`, `before` → `[anchor − d, anchor)`; anchor excluded | interfaces §8.11 |
| FX-13 | medium | `valid_between` | `valid_from` in `[from, to)`, not overlapping validity | interfaces §8.11, §14.2 |
| FX-14 | medium | `list` modes, filters and group keys | One table: `items`/`count` current, `timeline` with history ascending; default statuses; filter meanings; `order` words; group keys per `group_by`; memories without a key under `""` so `total` = the sum of groups | interfaces §8.11, §14.4; recall §13 |
| FX-15 | low | `AboutOutput.resolved_by` vocabulary | Enum `ResolvedBy`: `ref`, `identity`, `name`, `alias`, `fuzzy`, `self`, `workspace` | interfaces §8.3, §14.4; recall §5.1 |
| FX-16 | low | `AboutRule.via` vocabulary | Enum `RuleVia`: `always`, `target`, `applies_to`, `path` | interfaces §8.3, §14.4 |
| FX-17 | low | The `work` family in `about`; inverse names | `social` and `work` claims are relations only, typed with the canonical predicate and `direction`; the text renders inverse names; a memory appears in one section | recall §5.1; interfaces §8.3 |
| FX-18 | low | What `about self` returns | Every ordinary section plus the self-model in the profile; the self node is named `self` (kind `agent`, display name an alias) | recall §5.2; interfaces §8.3, §8.4 |
| FX-19 | high | The primer broke pinned-text determinism | The primer is `ContextOutput.primer`, outside the pinned text and its etag; the etag is the same from a session's first call (AM-ADR-52) | interfaces §8.8, §14.4, I-10; recall §9; architecture §5 |
| FX-20 | low | Cross-references: id or ref? | AMP-JSON rule 7: a field naming another object holds its ref; ids only as an object's own `id`, in `LineageEntry.memory` and in exports | interfaces §3.3, §14.3 |
| FX-21 | low | `Error.field` path format | Dot path relative to the input, `[i]` for list elements, `.key` for map entries, `meta.` for metadata | interfaces §5, §14.2 |
| FX-22 | low | Open vocabularies of `meta.degraded` and `meta.warnings` | Closed lists, in a table and in the IDL comments (`vector_as_of` names the generator `as_of` turns off) | interfaces §3.2, §14.2; storage §6 |
| FX-23 | medium | Lexical search of details: at intake, or only with `deep`? | Details are searched lexically while hot, by default; archived details only with `deep` | recall §3.1; model §3.2 |
| FX-24 | medium | Entities and rules before the link stage | A name known only from unlinked memories: `not_found` in `about` and `relations`, `unresolved` in `check`; `rule add` resolves or creates its target and `applies_to` in its own transaction, so a rule works at once | recall §3.4; ingestion §14; interfaces §8.9 |
| FX-25 | high | Contradiction leakage without settling | CLR is measured on settled stores; in no-settle mode only intake supersessions (`replaces`, `revise supersede`) count (RC-54) | evaluation §3 |
| FX-26 | high | The conflict path: reversed edges, first discovery, conflicts per rule | The walk visits states (node, clean): a node is reached at most twice, so a short external path never hides a longer trusted one; a reversed `RENAMED_TO` renders `RENAMED_FROM`; one conflict per rule, the best over candidates (AM-ADR-55) | recall §7; interfaces §8.7; storage §3.3 |
| FX-27 | low | The trace example of evaluation §2 | Example made IDL-exact; `active` kept and defined as R*; labels bind to returned refs, `fx:` tags only on remembered memories | evaluation §2 |
| FX-28 | low | `remember` about an unknown identity | `not_found` with `field: about[i]` at intake; link the identity first | interfaces §8.1; ingestion §11 |
| FX-29 | medium | Token expiry and the virtual clock | The server reads time through the `Clock` port; a token is valid while now < `expires_at` | access §6.4; plan §2.2 |
| FX-30 | low | `primary_field` of `rule add` and `rule apply` | A dotted field path (`rule.text`); the validator follows it | interfaces §14.1, §14.8 |
| FX-31 | medium | `act_as = agent` and admin operations | The call runs with the agent's role: admin operations answer `forbidden` | interfaces §3.1, §5, I-7; access §2.3 |
| FX-32 | medium | Idempotency: "the same caller", conflicts | Caller = (credential, agent store); an input hash is stored with the response; another hash → `conflict`; refused and dry-run calls are not stored | interfaces §3.1, I-5; ingestion §3.7; storage §7.4 (`ops_log.input_hash`) |
| FX-33 | medium | Are always-rules delivered by `recall`? | `context` delivers them every time; `recall` and `about` deliver any rule, always-rules included, only when matched (AM-ADR-56) | recall §8 |
| FX-34 | high | Which seeds deliver on-match rules | Explicit, spotted and touched seeds and the conflict walk from them only; never workspace, session focus or vector-seeded entities, so delivery is a function of store and input (AM-ADR-56, RC-56) | recall §2.3, §3, §8; evaluation §3 |
| FX-35 | medium | Budgets with `render: none` | Budgets select the typed result; the text renders the same selection; `meta.tokens` is estimated either way (AM-ADR-52) | interfaces §3.2, §9; recall §10 |
| FX-36 | low | Predicate kinds | Advisory: never enforced; a predicate that allows exactly one kind at an end sets the kind of a new or `concept` node there; an explicit hint wins | storage §3.3; ingestion §11 |
| FX-37 | low | `check` with names only in proposed edges | A name without a node that is the subject of a proposed edge counts as resolved; any other unknown name, proposed objects included, is `unresolved` | recall §7; interfaces §8.7 |
| FX-38 | low | Is `max_depth` a walk bound? | No: it limits the question; reaching it with nothing found is `clear`; only the visit caps truncate | recall §7; interfaces §8.7 |
| FX-39 | low | What a content duplicate is | Equal normalized gist (NFKC, case-folded, whitespace folded), same kind, trust and triple (or none), no detail or the same detail | ingestion §3.7; model §5 |
| FX-40 | low | Tiers in P1a | Tiers move only in the decay sweep (P1b); in P1a every memory stays `hot` | model §6.2; plan P1a |
| FX-41 | medium | No-settle must pause the pipeline | `PipelineControl.pause` holds every stage job after intake until a drain step (AM-ADR-53) | evaluation §2; ingestion §3.4 |
| FX-42 | low | Calls naming an archived agent | `not_found` to every agent-scoped call from any credential (its own were revoked); `state: archived` in `agent show` and `agent list`; restore by `agent attach` | storage §12; interfaces §8.16 |
| FX-43 | high | Which `valid_to` link-stage supersession sets | The new memory's `valid_from`; of two current values the later `valid_from` wins (tie: later `recorded_at`), so `as_of` answers do not depend on pipeline lag (AM-ADR-57) | storage §3.3; ingestion §14; model §5; interfaces §8.1 |
| G1 | | Only the gist of a long text is embedded | Writing long content as several memories is the supported way (model §3.2); chunked detail embedding stays P4 | model §3.2; architecture §13; evaluation §6 |
| G2 | | No typed list of the episodes recall used | `RecallOutput.evidence` (`EvidenceSnippet`) | interfaces §8.2, §14.4 |
| G3 | | A session is an instance, not a conversation | A host may use one session per conversation it relays | architecture §2 |
| G4 | | `agent import`'s pipeline behaviour | Imported memories keep their stage; records without `stage` run the whole pipeline; an admin bulk path without intake rate limits | storage §14 |
| G5 | | Graded NDCG vs binary relevance | External datasets keep their own metric definitions | evaluation §6 |
| G6, G7 | | Time zones; recall cannot abstain | Adapter choice (UTC) and by design; no spec change | longmemeval.md §5 |

### New requirement changes RC-53 to RC-56

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-53 | Read results were defined by their rendered text; rules existed only as RULES lines; `include.memories` defaulted to false; the primer was part of the pinned text | Every read returns its result typed as well as rendered, within the same budget: ranked memories with scores, delivered rules, conflicts, evidence; the primer is outside the pinned block | FX-02, 03, 04, 19, 35, G2 |
| RC-54 | Suites could pass `wait_until` and `wait_ms` to writes | Read-after-write in suites is an engine control (drain, pause), never a protocol field; contradiction leakage is measured on settled stores | FX-01, 25, 41 |
| RC-55 | Entity kinds came only from workers, capture authors and `entity link` (P1b and later) | Writes can hint entity kinds from P1a; predicates that allow one kind imply it | FX-06, 36 |
| RC-56 | On-match rules were delivered when any seed matched, weak and vector-seeded ones included | Delivery depends only on the store and the input: explicit, spotted and touched seeds and the conflict walk | FX-33, 34 |

### New decisions AM-ADR-52 to 57

**AM-ADR-52 Typed read results** (RC-53; complements AM-ADR-34). *Context*: hosts and the HTTP API
default to `render: none`, and the rule-recall gate parsed text. *Decision*: `recall` returns
`rules`, `memories` (the packed list, in score order), `conflicts` and `evidence`; `about` and
`context` return their rules typed (`DeliveredRule`, with `via` and the walk path); every
`include` flag defaults to true; budgets select the typed result and the text renders the same
selection; the primer moves to `ContextOutput.primer`, outside the pinned text and its etag.
*Alternatives*: parse rendered text (nothing to parse under `render: none`); typed results only on
request (an empty answer by default). *Consequences*: typed and rendered answers cannot diverge
(I-10); the etag is stable from a session's first call; responses are larger for hosts that ask
for typed data, and the light CLI's text-only path omits the response as before.

**AM-ADR-53 Settle mode is a bench-only engine control** (RC-54). *Decision*: `PipelineControl`
(pause, resume, drain until consolidated) in the testkit, compiled only with the `testkit` feature;
no protocol field waits for a stage. *Alternatives*: `wait_until` and `wait_ms` on `remember` and
`capture` or in `RequestMeta` (a test hook in the wire contract, a parked server thread per waiting
call, and no way to express a paused pipeline, which the no-settle mode needs). *Consequences*:
the protocol stays free of test hooks; server-layer traces run the server in process with the
same control; hosts that need graph reads right after a write use `meta.pending` or `get`.

**AM-ADR-54 Entity kind hints from P1a** (RC-55; amends AM-ADR-29). *Decision*:
`RememberInput.entity_kinds` maps names in `about` and `triple` to a kind; the link stage uses the
hint when it creates a node or finds a `concept` node, then the kind a predicate implies when it
allows exactly one kind at that end, else `concept`; allowed kinds stay advisory. `entity link`
stays P1b, and so do two people with one name. *Alternatives*: move `entity link` to P1a (an admin
operation, needed anyway for identities, but it does not let an agent type its own entities);
`EntityRef {name, kind?}` objects in `about` plus `subject_kind` and `object_kind` on `Triple` (two
mechanisms, a breaking JSON shape for `about`, and kind fields on a message that `check` and `list`
also use, where a kind means nothing). *Consequences*: one optional map, the CLI flag
`--kind-of Name=kind`; P1a graphs carry useful kinds; S11 asserts a hinted kind at P1a.

**AM-ADR-55 Conflict-walk path rule**. *Decision*: the walk visits states (node, clean), clean
meaning every edge so far is block-capable; each node is reached at most twice, so the shortest
clean path and the shortest path of any kind are both found; severity follows the path chosen;
one conflict per rule, the best over candidates (block, then shorter, then earlier candidate); a
reversed `RENAMED_TO` renders `RENAMED_FROM`; `max_depth` is the question's depth, not a bound
(only the visit caps truncate); names without nodes are resolved when they are the subject of a
proposed edge and `unresolved` otherwise, proposed objects included. *Alternatives*: one parent
pointer per node (a short external path hid a longer trusted one: `warn` where `block` was due);
walking trusted edges first and the rest after (two walks, the same answer). *Consequences*: the
verdict no longer depends on discovery order; at most twice the visited states, within the same
caps.

**AM-ADR-56 Deterministic rule delivery** (RC-56). *Decision*: `context` delivers always-rules
every time; `recall` and `about` deliver any rule (always-rules included) whose target or
`applies_to` is an explicit, spotted or touched seed, or whose target the conflict walk reaches
from them; weak seeds and vector-seeded entities never deliver rules. *Alternatives*: deliver from
every seed (delivery depended on session history and the embedding model, so the rule-recall gate
could not be deterministic); deliver every always-rule in every recall (the pinned context already
carries them). *Consequences*: rule recall = 1.0 is a property of the store and the input.

**AM-ADR-57 Link-stage supersession time** (amends AM-ADR-06). *Decision*: when a new current value
of a single-valued predicate supersedes the old one at the link stage, the old memory's `valid_to`
is the new memory's `valid_from`; of two current values the one with the later `valid_from` wins
(tie: later `recorded_at`), and a back-dated value never cuts a newer one short. *Alternatives*: the
link time (later under load, much later for back-dated writes, so `as_of` answers would depend on
pipeline lag). *Consequences*: `as_of` answers are the same whether or not the pipeline lagged;
`replaces` at intake and link-stage supersession set the same boundary.

### Judgement calls

| Call | Choice | Why |
| --- | --- | --- |
| FX-01 | Engine control, not IDL fields | Keeps the contract free of test hooks; the no-settle mode needs a pause that no field can express |
| FX-06 | One `entity_kinds` map instead of `EntityRef` and two `Triple` fields | One mechanism for every name a write introduces; `about` and `Triple` keep their shape; `Triple` is also a `check` and `list` input, where kinds mean nothing |
| FX-03 | `include.memories` defaults to true | With the HTTP and host default `render: none`, a recall otherwise returned nothing; the light CLI omits the response in text mode, so it costs it nothing |
| FX-14 | Memories without a group key count under `""` | `total` always equals the sum of groups; nothing is dropped silently (the fixture's numbers agree under both readings) |
| FX-26 | Two states per node rather than two walks | The same answer as a trusted-first walk, in one pass, within the same caps |
| FX-36 | Implied kinds also upgrade `concept` nodes | The outcome does not depend on which claim was linked first, except between two conflicting implied kinds |
| FX-37 | Unknown objects of proposed edges are `unresolved` | Unresolved honesty: an unknown entity is never part of a `clear` |
| FX-08 | Not used | The author's report skips the number; the ids keep the author's numbering |

### Fixtures updated

- Every `"finding": "F-nn"` is now `FX-nn`, and the 14 assumed expectations are decided: the
  `assumed` flags are removed (S2 r06; S4 w11; S5 l05-l09, l12-l16; S11 a08, a15). Every decision
  matched the author's assumption, so no expectation changed; notes now cite the deciding section.
- Expectations the spec now decides were strengthened: context etags compared from a session's
  first call (S2 ctx02, ctx06; FX-19); the reversed-rename path asserted as
  `["Pad_Kit", "RENAMED_FROM", "Left_Pad_Legacy"]` (S2 c18; FX-26); the detail query runs without
  `deep` (S7 r04; FX-23); a P1a kind hint is written and asserted (S11 `priya_style`, a17; FX-06).
- `trace.schema.json` takes `FX-nn`; the validator follows dotted `primary_field` paths (FX-30) and
  refuses a rule in `active` (FX-05). The generators' output is unchanged.
- The fixture README points to this section instead of a findings file; `external/longmemeval.md`
  §5 lists G1 to G7 as resolved or by design.

### Open questions for the owner

None.

### Document changes (round 7)

| File | Change |
| --- | --- |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | §3.1 idempotency caller, agent naming, `act_as` role; §3.2 closed `degraded` and `warnings` lists, `meta.tokens`; §3.3 rule 7 (refs); §5 `forbidden` row and `field` paths; §8.1 `entity_kinds`, unknown identities, future validity, link-stage supersession; §8.2 include defaults and typed results; §8.3 `resolved_by`, `via`, sections, `about self`; §8.4 self node; §8.6 retracted reads; §8.7 check rules; §8.8 primer outside the etag; §8.9 rule add; §8.11 the `list` table; §8.16 archived agents; §9 budgets on typed results; I-5, I-7, I-10; IDL: `entity_kinds`, `RecallInclude`, `EvidenceSnippet`, `DeliveredRule`, `RuleVia`, `ResolvedBy`, `PinnedBlock.rules`, `ContextOutput.primer`, comments, dotted `primary_field` |
| [agent-memory-recall.md](agent-memory-recall.md) | §2.3 weak seeds deliver no rules; §3 diagram; §3.1 details; §3.4 before linking; §5.1-§5.2; §7 the walk; §8 delivery and budget; §9 primer; §10 typed selection; §13 |
| [agent-memory-ingestion.md](agent-memory-ingestion.md), [agent-memory-storage.md](agent-memory-storage.md), [agent-memory-model.md](agent-memory-model.md) | Settle control; idempotency and duplicates; kind hints and implied kinds; supersession time; rule add at once; `ops_log.input_hash`; `RENAMED_FROM`; degraded words; archived agents; import pipeline; gist-only embedding and long content; P1a tiers |
| [agent-memory-architecture.md](agent-memory-architecture.md), [agent-memory-evaluation.md](agent-memory-evaluation.md), [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [agent-memory-access.md](agent-memory-access.md), [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md) | Sessions per conversation, future validity, retract visibility, rules budget; harness modes, labels, example, R*, CLR, S11 phases, external metrics; `Clock` and `PipelineControl`, P1a scope; `not_found` vs `forbidden`, `act_as` role, token expiry; RC-53 to RC-56 |
| [../crates/agent-memory-testkit/fixtures/](../crates/agent-memory-testkit/fixtures/README.md) | Traces, schema, validator, README and the LongMemEval design, as listed above |

## Round 6 (2026-12-02): HTTP/JSON API and protocol rules

Two owner-driven changes. The owner dropped gRPC on 2026-12-02 and asked for an HTTP/JSON API on the
existing TLS port. And the [wire protocol](agent-memory-protocol.md) document, written byte by byte,
settled nine gaps (G1 to G9) that are now folded into the IDL and the specs. Spike S-5 (Linux
credentials) is still running; its results come as a separate round, so the credentials design is
unchanged apart from the canonical proof bytes (G7).

### Inputs

| Input | Source |
| --- | --- |
| Drop gRPC (`tonic`, `tonic-web`, HTTP/2 for gRPC). HTTP/JSON on the TLS port by ALPN (`amp/1`: AMP frame; `http/1.1` or `h2`: HTTP), served by `axum` in an optional edge crate that is the only `tokio` user; the light CLI unaffected. `POST /v1/<operation>` with the `XRequest` in AMP-JSON, the `XResponse` back; business errors 200 with `ok: false`, statuses for transport and auth failures (400, 401, 403, 404, 413, 429 with `Retry-After`, 503, 504); `GET /v1/schema` and an optional OpenAPI 3.1 document; `render` defaults to `none`; SSE for `subscribe` and `agent-export`, resumable; bearer tokens; a cookie session with CSRF or an in-memory bearer for the browser (pick one); CORS allow-list off by default; codegen for routes, OpenAPI and TypeScript types; `Capabilities.grpc` becomes `http` | Owner decision, 2026-12-02 |
| The HTTP door serves the browser UI, scripts and `curl`, clients in languages other than Rust, and any host that prefers HTTP; Agentic Org's adapter stays an AMP-frame client; a host may choose either door; AM-ADR-16 becomes "`tokio` only in the optional HTTP edge crate" | Coordinator clarification, same round |
| G1 to G9 | [protocol §12](agent-memory-protocol.md#12-gaps-settled-here-folded-into-the-idl-in-round-6) |

### How it was applied

| Area | Change | Where |
| --- | --- | --- |
| HTTP/JSON API | `agent-memory-http` (feature `http`, P3b) replaces `agent-memory-grpc`: `axum` on `hyper` and `tokio`, the only `tokio` crate; it owns the TLS port's acceptor when enabled and hands ALPN `amp/1` connections to the blocking frame reader through a synchronous bridge. In the default build from P3b, off until `http.enabled`; ≤ 6 MB, measured in CI | [server and CLI §1-§4.5](agent-memory-server-and-cli.md#45-httpjson-api-p3b), [architecture §3, §11, §12](agent-memory-architecture.md#3-system-context) |
| Routes | `POST /v1/<cli words joined by '-'>` per method, generated from `OpSpec.cli`; `GET /v1/schema`, `GET /v1/schema/<operation>`, `GET /v1/openapi.json`; `GET` stream variants for the browser's `EventSource` (cookie only); `/ui/` routes for the browser UI | server and CLI §4.5, [interfaces §2.3, §14.8](agent-memory-interfaces.md#23-code-generation) |
| Status codes | 200 for business outcomes; 400, 401, 403, 404, 405, 413, 415, 429, 500, 503, 504 for transport, authentication and server-state failures, always with the JSON envelope; an HTTP column in the error table | server and CLI §4.5, [interfaces §5](agent-memory-interfaces.md#5-error-model) |
| Streams | SSE with `id: <agent_id>/<seq>`, `Last-Event-ID` or the `after` map, 15 s keepalive comments, `event: result` at the end; export also as an NDJSON download ending with its blake3 footer | server and CLI §4.5, [interfaces §10](agent-memory-interfaces.md#10-event-stream) |
| Rendering | `render` defaults to `none` on HTTP; `text` on request | [interfaces §3.1](agent-memory-interfaces.md#31-request-metadata) |
| Browser sessions | `agent-memory ui login` (a new admin operation, P3b) mints a one-time code in a URL fragment; the page exchanges it for a `__Host-am_session` cookie (`Secure`, `HttpOnly`, `SameSite=Strict`), with a CSRF header and an origin check; writes within 5 minutes of login; strict CSP; CORS off by default and never with the cookie; a `ui_sessions` registry table | [access §6.9](agent-memory-access.md#69-http-clients-and-browser-sessions), [storage §7.5](agent-memory-storage.md#75-registry-ddl-registrydb) |
| Codegen | Routes, OpenAPI 3.1 and TypeScript types (types only, our own emitter); `agent-memory-proto` loses its `grpc` feature | interfaces §2.3 |
| G1 | `ERROR_CODE_CANCELLED = 16` (no retry), `ERROR_CODE_DEADLINE_EXCEEDED = 17` (retry with the same key); a write that committed first answers its success | interfaces §5, §14.2 |
| G2 | `RequestMeta.deadline_ms` is the only deadline; `Call` field 4 and its name reserved | interfaces §3.1, §14.9 |
| G3, G4, G5, G8 | Call ids ≥ 1 and strictly increasing; `GoAway.last_call_id`; what closes a connection; preface and format mismatch; TCP keepalive 60 s and idle close after 5 minutes | [server and CLI §4.2](agent-memory-server-and-cli.md#42-amp-frame), interfaces §14.9, protocol §3.1, §6, §9, §10 |
| G6 | `HelloOk.auth_error` renamed `HelloOk.error`, same number | interfaces §14.9, protocol §4, §6, §10 |
| G7 | Length-prefixed canonical bytes, `time` as u64 milliseconds, 64-byte `r ‖ s`; refined with a label per proof kind (`agent-memory-auth/1`, `agent-memory-enroll/1`) and every byte field prefixed | [access §6.3, §6.4](agent-memory-access.md#64-handshake-and-access-tokens), interfaces §14.9, §14.10, protocol §7.3 |
| G9 | `Capabilities.grpc` renamed `http`, same number | interfaces §14.5 |

### New requirement changes RC-51 and RC-52

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-51 | gRPC (with gRPC-Web) serves the v2 UI and clients in other languages, without server-rendered text (RC-18, RC-42, RC-47) | An HTTP/JSON API on the same TLS port serves the browser UI, scripts, clients in languages other than Rust and hosts that prefer HTTP: the same operations and messages in AMP-JSON, SSE streams, bearer tokens, a same-origin cookie session for the browser UI; gRPC is not used. Rust hosts keep the AMP frame | Owner decision, 2026-12-02 |
| RC-52 | "Every call gets one `Result`" with no code for a cancel or a deadline; two deadline fields; call ids, close rules, preface mismatch, keepalive and proof bytes unwritten | Every call gets exactly one outcome (`cancelled`, `deadline_exceeded` added); one deadline; strictly increasing call ids with `GoAway.last_call_id`; written close and keepalive rules; unambiguous proof bytes | Protocol gaps G1-G9 |

### New decisions AM-ADR-49 to 51

**AM-ADR-49 HTTP/JSON API instead of gRPC** (owner decision; supersedes the gRPC parts of
AM-ADR-15, 16, 24, 39 and 44; amends AM-ADR-14). *Context*: the owner wants the v2 UI, scripts and
other languages served without an RPC framework; the light CLI already uses the AMP frame (S-1).
*Decision*: `POST /v1/<operation>` on the TLS port by ALPN, AMP-JSON bodies equal to the frame's
`XRequest` and `XResponse`, business errors 200 with `ok: false`, statuses for transport and
authentication failures, SSE for streams, bearer tokens, routes, OpenAPI and TypeScript types
generated from the protos; `axum` in `agent-memory-http`, the only `tokio` crate. Rust hosts keep the
AMP frame; a host may choose either door. *Alternatives*: gRPC with gRPC-Web (a framework and a
second runtime path in the server, binary bodies opaque to browser tools and `curl`, gRPC-Web's
proxy and trailer quirks: dropped by the owner); resource-style REST (a second mapping beside the
operation catalogue, drifting from it); JSON-RPC on one endpoint (one URL hides the operations from
logs, proxies and OpenAPI); kebab-case URLs derived otherwise than from the CLI words (two
vocabularies). *Consequences*: no `tonic`; JSON encoding on the HTTP path only; URLs, CLI and docs
share one vocabulary; the event stream works with `EventSource`; the feature adds ≤ 6 MB.

**AM-ADR-50 Browser sessions for the built-in UI** (new). *Context*: the UI renders memory text,
which holds untrusted content, so injected script is the main browser risk. *Decision*: a
one-time login code from the admin operation `ui login`, carried in a URL fragment and exchanged once
for a `__Host-` cookie (`Secure`, `HttpOnly`, `SameSite=Strict`), with a CSRF header, an origin
check, a strict Content Security Policy, 30 minutes idle and 8 hours absolute, writes only within 5
minutes of login; CORS off by default, exact origins for bearer calls only. *Alternatives*: a
short-lived bearer in the page's memory (injected script can copy it out and use it elsewhere until
it expires; `EventSource` cannot send it); a bearer in `localStorage` (persistent and readable by
any script); a token in a URL (logged). *Consequences*: one new admin operation (79 methods); a
`ui_sessions` registry table; browsers need a certificate they trust for a network address; a
browser session never holds more write power than a 5-minute admin token.

**AM-ADR-51 Frame rules and canonical proofs** (folds G1-G9; amends AM-ADR-15 and AM-ADR-40).
*Decision*: the codes `cancelled` and `deadline_exceeded`, so every call gets exactly one outcome;
`RequestMeta.deadline_ms` as the only deadline; call ids ≥ 1 and strictly increasing, with
`GoAway.last_call_id`; protocol errors close with a `GoAway`, request-level errors keep the
connection; a silent close on wrong magic, a format-1 `GoAway` on an unknown format; TCP keepalive
and a 5-minute idle close; `HelloOk.error`; `Capabilities.http`; proofs over length-prefixed fields
behind a label per proof kind, signed as a fixed 64-byte `r ‖ s`. *Alternatives*: G7 as first
written (no label for `enroll poll`, fixed-size fields unprefixed): one rule is simpler for
implementers in other languages, and separate labels keep an enrollment signature from ever passing
as an auth proof. Keeping `Call.deadline_ms` beside `RequestMeta.deadline_ms`: two sources of truth,
and HTTP has no `Call`. *Consequences*: the IDL changes before v1 ships, so renames keep their field
numbers; the protocol document and the specs agree.

### Judgement calls

| Call | Choice | Why |
| --- | --- | --- |
| URL naming | `POST /v1/<cli words joined by '-'>`, every operation `POST`; `GET` only for discovery and the browser's stream variants | One vocabulary with the CLI, the docs and the catalogue; lower-case kebab case as URL paths usually are; derived mechanically from `OpSpec.cli`, so routes cannot drift; operations are verbs with structured inputs, so resource-style REST would be a second, lossy mapping |
| Browser authentication | Same-origin `HttpOnly` cookie session from a one-time code, CSRF header plus origin check, 5-minute write window | An `HttpOnly` cookie cannot be read by injected script, and the UI shows untrusted memory text; CSRF, the cookie's own risk, is closed three ways; `EventSource` sends cookies but not headers; sessions are server-side and revocable |
| Status mapping | Business outcomes 200 (including `forbidden` from trust rules and `version_unsupported` for a store); 403 only for role, CSRF and origin failures; 404 and 405 answer `unsupported`; 400 and 415 answer `invalid_input`; `internal` and `storage` 500; a disconnect is the cancel and gets no response | Keeps HTTP statuses for what proxies, retries and monitoring must see, while the envelope stays the contract; every error body carries the same envelope |
| A new operation | `ui login` (admin, P3b) | The browser needs a login handoff whichever credential it holds, and the light CLI has no HTTP client |
| Feature in the default build | `http` compiled into the default server from P3b, off by configuration | One release artefact; no listener surface until the admin enables it |
| Renames in place | `HelloOk.error` and `Capabilities.http` keep their field numbers | Nothing has shipped; the descriptor snapshot starts at the first release |
| No key proofs over HTTP in v1 | Clients get tokens over the AMP frame or from `token issue` | Avoids a second proof exchange; a challenge-signed HTTP exchange can be added later without changing tokens |
| Tokens never in URLs | `GET` stream routes accept only the cookie session | Query strings end up in logs and histories |

### Open questions for the owner

None.

### Document changes (round 6)

| File | Change |
| --- | --- |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | Decision table (HTTP/JSON API, async runtime, doors for hosts); §2 crates; §3 process model and acceptor; §4.1 TLS listener; §4.2 connection rules (G2-G5, G8), `Cancel`; §4.3 ALPN, browser certificates, tokens on HTTP; §4.4 gRPC kept as the rejected alternative; §4.5 replaced by the HTTP/JSON API; §5.2 authentication row; §11 the `http` feature's size; SC-1 and SC-11 |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | §1 doors; §2.3 codegen outputs (routes, OpenAPI, TypeScript, no `grpc` feature); §3.1 `render`, `deadline_ms`, `Idempotency-Key`; §5 error table with `cancelled`, `deadline_exceeded` and an HTTP column; §7 and §8.16 `ui login`; §10 SSE; I-18; §14.2 error codes; §14.5 `Capabilities.http`; §14.8 79 methods and routes; §14.9 `KeyProof` bytes, `HelloOk.error`, `Call` field 4 reserved, `GoAway.last_call_id`, call ids; §14.10 `ui login`, enroll-poll signature |
| [agent-memory-access.md](agent-memory-access.md) | Decision table; §6.3 and §6.4 canonical proof bytes (G7); §6.9 HTTP clients and browser sessions; §7 `ui login`; §8 browser threat-model row; §9 `ui_sessions`; AC-7 and AC-15 |
| [agent-memory-protocol.md](agent-memory-protocol.md) | §1 doors and the HTTP spec links; §3.1 and §3.2 close rules; §4 class diagram and table; §6 lifecycle (format, idle, deadline); §7.3 signed bytes table; §7.5; §7.8 SSE note; §7.10 `last_call_id`; §8 to §11; §12 marked as folded in round 6, with a G7 refinement and where each gap landed |
| [agent-memory-architecture.md](agent-memory-architecture.md), [agent-memory-storage.md](agent-memory-storage.md), [agent-memory-ui-v2.md](agent-memory-ui-v2.md) | System context, components, runtime, builds, dependency rule, `[http]` configuration; the `ui_sessions` DDL; the browser transport row |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [agent-memory-evaluation.md](agent-memory-evaluation.md), [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md) | Crate list and closure rule, P3b scope, A3-3, pull-forward of the HTTP API; HTTP benchmark; RC-51 and RC-52 |
| [README.md](README.md), [../README.md](../README.md) | Round 6 in the index and the summary |

## Round 5 (2026-12-02): spike results

Spikes S-1, S-2 and S-3 are finished and closed. Their reports are the source of truth for every
number below, with their caveats: all three ran on the same shared 4-vCPU Firecracker VM (Intel
Xeon, Granite Rapids class), with other agents' builds running, gated on a low load average. Process
start-up there takes 1.25 to 1.36 ms (typically 0.3 to 0.5 ms on bare-metal Linux). The CPU has
AVX-512 and AMX, but `candle` ran its AVX2 kernels while `ort` and `tract` used AVX-512. The disk
was virtual, with fsync latency between 0.2 and 4 ms.

| Spike | Report | Verdict | Status |
| --- | --- | --- | --- |
| S-1 Light CLI transport | [spikes/cli-transport/RESULTS.md](../spikes/cli-transport/RESULTS.md) | Keep the AMP frame. Add TCP + TLS 1.3 (`rustls` + `ring`, blocking, pinned server key, token in `Hello`) in the same binary as the Unix socket. Not gRPC for the CLI. No TLS resumption or 0-RTT now | **Closed**, adopted |
| S-2 Embedding runtime | [spikes/embed-candle/RESULTS.md](../spikes/embed-candle/RESULTS.md) | `candle` f32 with our own ModernBERT port, safetensors download, safe `pread` loader, 2 query threads and 1 background thread. The latency and throughput gates fail on every runtime and need a re-budget | **Closed**, adopted with the owner's re-budget; `ort` is the owner-selectable alternative |
| S-3 Turso as the embedded engine | [spikes/turso/RESULTS.md](../spikes/turso/RESULTS.md) | (b) SQLite now, Turso later behind the storage port. It also found two misses of the SQLite design at 1M memories | **Closed**: SQLite stays the default; Turso, the owner's preference, is deferred, not dropped |

### What changed

| Area | Change | Where |
| --- | --- | --- |
| Light CLI transport | AMP frame over the Unix socket (local, trusted) and TCP + TLS 1.3 with `rustls` + `ring` (blocking I/O, an ECDSA P-256 server key pinned by SPKI SHA-256 in the committed `agent-memory.json`, a token on every connection; for sandboxed or remote agents). `tls://` listener and `AGENT_MEMORY_SERVER` in the specs. No gRPC client: 70 crates (58 linked) including `tokio` and `hyper`, no round trip saved, and no server-rendered output (gRPC responses carry typed data only; gRPC clients render themselves). No TLS resumption or 0-RTT: `rustls` cannot persist a client session (0.23.46, 0.24.0-dev.3); OpenSSL starts about 1.5 ms slower per process; 0-RTT needs single-use tickets and a client ticket pool. Later option for read-only calls at RTT ≥ 5 ms, with our own server ticket store (`rustls`' `take` is O(n)). The server sends no tickets | [server and CLI §4.3-§4.5](agent-memory-server-and-cli.md#43-tls) |
| Light CLI budgets | ≤ 3 MB (target 2 MB), measured 1.18 MB with TLS and 0.36 MB without. ≤ 25 **linked** crates, measured 16 (24 in all). p50 ≤ 3 ms, p95 ≤ 6 ms per fresh local process, measured 2.17 / 2.83 ms over TLS and 1.64 / 2.13 ms over the Unix socket. Peak ≤ 10 MB, measured 2.8 MB. `opt-level = "z"`, `lexopt` (not `clap`: +0.18 MB, +10 linked crates). The closure test bans `aws-lc-rs` (22 to 30 ms of jitter-entropy seeding per process), OpenSSL, `tokio` and `hyper`. Replaces the provisional ≤ 4 MB, ≤ 45 crates | [server and CLI §11](agent-memory-server-and-cli.md#11-budgets) |
| Server TLS cost | About 0.2 ms of server CPU per full handshake (about 0.3 ms per connection in all). 16 parallel CLI processes reached 1,801 calls/s over TLS and 3,031 over the Unix socket | [server and CLI §11](agent-memory-server-and-cli.md#11-budgets) |
| Embedding runtime | `candle` 0.11.1, f32, our ModernBERT port: min cosine 1.000000. `candle-transformers`' version hard-codes GeGLU while this model uses SiLU, giving 0.714, so the server does not depend on it. Safe `pread` loader with no `mmap` and no `unsafe`: the 138 MB token table stays on disk and rows are read on demand; `malloc_trim` after load; RSS 172 MB. 2 query threads, 1 background thread with batches of 8 to 32. Truncation at 512 tokens (2,048 tokens take about 3 s at 705 MB peak). The `QTensor::quantize` layout-offset bug is why we never quantize views. Apple Silicon `accelerate` is untested: an implementation-plan check | [server and CLI §9.2](agent-memory-server-and-cli.md#92-runtime-decided-by-spike-s-2) |
| Model download | `model.safetensors` (bf16), `tokenizer.json` and `config.json`: 220,192,456 bytes (220.2 MB) at revision `835ad14087e140460703cf0fae09f97d469d65c2`, pinned by the blake3 hashes of S-2 §3. The upstream repository has no `LICENSE` or `NOTICE`; Apache-2.0 is declared only in the model card, so we ship our own. No prefixes; CLS pooling; special-token ids as constants; the egress allow-list needs Hugging Face's CDN host too | [server and CLI §9.3](agent-memory-server-and-cli.md#93-download-on-demand-pinned-by-hash) |
| Embedding budgets (owner re-budget) | Query embedding p50 ≤ 30 ms, p95 ≤ 45 ms at ≤ 16 tokens, and p50 ≤ 60 ms, p95 ≤ 80 ms at ≤ 64 tokens (measured with 2 threads: 26.2 / 34.0 and 56.9 / 67.3 ms). Background ≥ 1,000 tokens/s per thread, stated in tokens. Replaces 15 / 40 ms and ≥ 50 memories/s: those are above the f32 peak of current x86 cores at 56.6 MFLOP per token | [server and CLI §11](agent-memory-server-and-cli.md#11-budgets), [architecture §8](agent-memory-architecture.md#8-performance-budgets) |
| Downstream of the re-budget | Recall budgets now include rows with query embedding: the embedding runs in parallel with the lexical and graph generators, and repeated query texts hit the existing per-store cache. Ingestion's nominal load becomes 40 memories/s across agents per background thread, from 200/s, which would need about 22 to 25 cores. Above it, vectors are deferred to `reembed` jobs and appraisal and linking keep their budgets. Saving a memory never waits for an embedding | [ingestion §3.3](agent-memory-ingestion.md#33-timings), [architecture §8](agent-memory-architecture.md#8-performance-budgets) |
| Embedding fallbacks | `ort` f32: about 2× faster, but about 450 to 510 MB RSS, native code, and its default build downloads from `cdn.pyke.io`. It is the **owner-selectable alternative**, not the default. `tract` int8 and IBM's int8 ONNX are removed (min cosine 0.920). `multilingual-e5-small` saves only about 25 % of compute | [server and CLI §9.2](agent-memory-server-and-cli.md#92-runtime-decided-by-spike-s-2), [plan §4](agent-memory-implementation-plan.md#4-phases) |
| Regex exception | Names `tokenizers`, `regex`, `fancy-regex`, `zip` and `rand`, pulled by `candle-core` 0.11.1 and `tokenizers`, inside `agent-memory-embed` only. The token-id parity test against Python stays mandatory, because the `fancy-regex` feature is implicit | [plan §3](agent-memory-implementation-plan.md#3-engineering-rules-adopted-from-the-host-repository) |
| Storage engine | SQLite now. Turso later behind the port, as an unscheduled milestone with entry criteria: 1.0; stable FTS with stemming; `WITHOUT ROWID` with `UPDATE`, `DELETE`, indexes and FKs; fsync failure as an error, not a panic; power-loss test. The design changes it would need are listed. Blocking gaps today: no FTS5 (its tantivy FTS is experimental, has no stemming or diacritics, and does 386 one-row inserts/s); `WITHOUT ROWID` is insert-only (12 of our tables use it); no vector index; pre-1.0, with a WAL crash-loss fix in 0.8.0 and breaking behaviour between minors | [storage §7.0](agent-memory-storage.md#70-turso-the-owners-choice-deferred-behind-the-port-spike-s-3), [plan §4](agent-memory-implementation-plan.md#4-phases) |
| Lexical at 1M | FTS5 frequent-term top-50 took 122 ms p95 against 25 ms. Fix: a frequent-term query shape. Frequent terms (in more than 2 % of rows) are left out when a rarer term remains; frequent-only queries rank the newest 2,000 matches. The budget is kept and gated by the P2 bench, with a re-budget as the fallback | [storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3) |
| Vectors at 1M | sqlite-vec scans took 0.4 to 0.7 s against 40 ms. Adopted: binary codes resident in the core, a popcount scan, then a primary-key rerank, which took 31 ms p95 at 1M and 3.7 ms at 100k. sqlite-vec is dropped, which also removes its `unsafe` registration. Memory: 48 B of code per memory (about 57 B with row id and flags), about 57 MB per 1M-memory agent. It counts against the cache budget, is dropped first under LRU pressure, and is rebuilt lazily on open (about 1 s at 1M). Binary-code recall was measured only on synthetic vectors (1.0 at 100k, 0.65 at 1M), so there is now a recall gate on real embeddings (≥ 0.95 of exact), with more candidates or a larger f32 rerank as the fallback | [storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3), [evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites) |
| Crash safety | 50 `kill -9` per engine, 0 failures, supports the durability design. Power loss was not tested; a power-loss test is added before the first release | [storage §15](agent-memory-storage.md#15-conformance-and-plan-suites) |

### New requirement changes RC-47 to RC-50

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-47 | Light CLI transport pending S-1; ≤ 4 MB, ≤ 45 crates provisional | AMP frame over the Unix socket and TCP + TLS 1.3 (`rustls` + `ring`, pinned key, token per connection); no gRPC client; no resumption or 0-RTT now; ≤ 3 MB, ≤ 25 linked crates, p50 ≤ 3 / p95 ≤ 6 ms, ≤ 10 MB; gRPC responses carry no server-rendered text | S-1 |
| RC-48 | Query embedding p50 ≤ 15 / p95 ≤ 40 ms at 64 tokens; ≥ 50 memories/s per thread; `mmap` loader; `tract` int8 fallback | `candle` f32 with our port and a `pread` loader; query p50 ≤ 30 / p95 ≤ 45 ms (≤ 16 tokens) and ≤ 60 / 80 ms (≤ 64 tokens); ≥ 1,000 tokens/s per thread; nominal ingestion 40 memories/s per background thread; `ort` owner-selectable | S-2, owner re-budget |
| RC-49 | Embedded engine pending S-3 (Turso proposed) | SQLite now; Turso later behind the port with entry criteria (the owner's preference, deferred) | S-3 |
| RC-50 | H16 and H17 at 1M assumed FTS5 and sqlite-vec would meet 25 and 40 ms | Frequent-term lexical shape; vector search over core-resident binary codes with a PK rerank and a recall gate on real embeddings; sqlite-vec dropped | S-3 |

### New decisions AM-ADR-44 to 48

**AM-ADR-44 Light CLI transport** (decides the pending part of AM-ADR-39; amends AM-ADR-15).
*Decision*: the light CLI speaks the AMP frame over the Unix socket and over TCP + TLS 1.3 with
`rustls` and `ring`, blocking, the server key pinned (SPKI SHA-256), a token on every connection;
gRPC stays for the v2 UI and other-language clients, whose responses carry no server-rendered text;
no TLS resumption or 0-RTT now. *Alternatives*: a `tonic` gRPC client (70 crates, `tokio`, no
rendered output); OpenSSL with session files and 0-RTT reads (4.95 ms p50 locally); `aws-lc-rs`
(22 to 30 ms of entropy seeding per process). *Consequences*: one binary, one codec; about +0.5 ms
per call over the Unix socket; 0-RTT is a later option for read-only calls on links with RTT ≥ 5 ms
and needs our own server ticket store. *Round 6*: the clause keeping gRPC for the v2 UI and
other-language clients is superseded by AM-ADR-49; the light CLI decision stands.

**AM-ADR-45 Embedding runtime and budgets** (amends AM-ADR-18 and AM-ADR-35). *Decision*: `candle`
0.11.1 f32 with our own ModernBERT port, a safe `pread` loader (no `mmap`, no `unsafe`),
`malloc_trim` after load, 2 query threads and 1 background thread, 512-token truncation; the
re-budget of RC-48; the safetensors download pinned at revision `835ad140…` with our own `LICENSE`
and `NOTICE`. *Alternatives*: `ort` (about 2× faster, 450 to 510 MB RSS, native, build-time
download: owner-selectable), `tract` and int8 models (fail accuracy or speed), `candle-transformers`
(wrong activation). *Consequences*: exact embeddings in 172 MB; ingestion's nominal load bounded by
about 1,000 tokens/s per background thread; vectors lag under bursts, saving never does; Apple
Silicon still to be measured.

**AM-ADR-46 SQLite now, Turso later behind the port** (amends AM-ADR-27 and AM-ADR-41). *Context*:
the owner prefers Turso. *Decision*: SQLite (rusqlite bundled, FTS5) is the embedded default; a
Turso backend is an unscheduled milestone entered when Turso meets the criteria of storage §7.0.
*Consequences*: the port, schema, export format and suites stay engine-neutral; the S-3 harness
reruns per Turso release; the owner's preference is recorded as deferred, not dropped.

**AM-ADR-47 Frequent-term lexical shape** (amends H16). *Decision*: per-term document counts from
`fts5vocab`; terms in more than 2 % of rows are dropped from mixed queries; frequent-only queries
rank the newest 2,000 matches, with `meta.warnings: ["lexical_window"]`. *Alternatives*: re-budget
H16 at 1M to S-3's measured 122 ms; a lexical engine outside SQLite. *Consequences*: FTS5 work bounded
by the window; unmeasured until the P2 bench, which gates it, with a re-budget as the fallback.
*Round 10*: amended by AM-ADR-67. S-6 found the shape failing on real data (-8.64 points of NDCG@10
on BEIR NQ; frequent-only 54 ms p95 at 1M, because `bm25()` counts every match); frequent terms are
now kept for scoring in the core, the window runs without `bm25()`, and H16 at 1M is re-budgeted.

**AM-ADR-48 Vector search over core-resident binary codes** (amends H17 and H32). *Decision*: per
open store, the active space's 48-byte codes, with row ids and flags, are held in the core. A
popcount scan picks k' = 8k candidates, reranked exactly by primary key in SQL. sqlite-vec and vec0
tables are dropped. *Consequences*: H17 within budget at 100k and 1M on S-3's data; about 57 MB per
1M-memory agent in the cache budget, rebuilt lazily on open; recall must pass a gate on real
embeddings, with more candidates or a larger f32 rerank as the fallback; no `unsafe` extension
registration. *Round 10*: amended by AM-ADR-66. On real embeddings (S-6) these plain sign codes
with k' = 8k failed the gate (0.876 at 100k); codes are now centred on a per-model mean, k' = 32k,
and the popcount instruction is picked at run time. Alternatives measured since: libSQL's DiskANN
index (S-8; recall@50 0.773 with `float1bit`, 0.994 with `float8` at 26.6 KB per memory and 8-14 ms
per insert, against 0.977 for plain codes at k' = 32k), HNSW, int8 and 2-bit second stages (AM-ADR-66).

### Open questions for the owner

None. The S-2 re-budget is applied as the owner was told, with `ort` recorded as the owner's option.

### Document changes (round 5)

| File | Change |
| --- | --- |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | Decision table; §2 (no `aws-lc-rs` or OpenSSL; TLS is `rustls` + `ring`); §3 embedding threads; §4.1 `tls://` with a token on every connection; §4.3 TLS profile (ECDSA P-256 key, SPKI SHA-256 pins, no tickets); §4.4 the S-1 decision with its numbers; §4.5 gRPC without rendered text; §9.1-§9.4 the S-2 runtime, manifest, hashes, licence files, CDN host and alternatives; §10 `AGENT_MEMORY_SERVER`; §11 budgets with measured values; SC-3, SC-9, SC-11, SC-12 |
| [agent-memory-storage.md](agent-memory-storage.md) | §1 and §6 (SQLite, core-resident vectors); §7.0 Turso deferred with evidence, entry criteria and design changes; no sqlite-vec (§7.1, DDL); H16, H17, H32 and budgets; §10.3 frequent-term shape and binary codes; §11 caches; §15 conformance (recall gate, crash note) |
| [agent-memory-architecture.md](agent-memory-architecture.md) | Goals, system context, components, budgets with query embedding, security rows, builds, dependency and `unsafe` rules, configuration (`[embedding]` threads, `[search]`) |
| [agent-memory-recall.md](agent-memory-recall.md), [agent-memory-ingestion.md](agent-memory-ingestion.md), [agent-memory-evaluation.md](agent-memory-evaluation.md), [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [agent-memory-access.md](agent-memory-access.md), [agent-memory-interfaces.md](agent-memory-interfaces.md), [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md) | Generators and costs; nominal ingestion load and vector deferral; S3 recall gate, benchmarks, power-loss test; spikes closed, P1a/P2 scope, Turso and `ort` milestones, unsafe allow-list, regex exception, risks; SHA-256 pins, no resumption; gRPC render note; RC-47 to RC-50 |

## Round 4 (2026-12-02): owner decisions

The owner answered the open questions OQ-1 to OQ-4 and set a new direction for access, transports,
lifecycle and storage. Every decision below is applied throughout the specs; two choices are
pending spikes that are running (S-1 transport, S-3 Turso).

### Inputs

1. **Model download (OQ-1)**: downloaded on demand like Agentic Org's tools, not bundled; pinned by
   hash in the binary, cached in the data directory, configurable mirror, `model install --from
   <file>` offline; lexical + graph (degraded) with progress until ready.
2. **Identity (OQ-2)**: no human approval at all; facets are created, formed and evolved as an
   emergent result of memories; every change carries its lineage (memory ids and weights); the
   admin views, edits (an admin-sourced memory in the lineage) and reverts, with a change feed;
   approval flows, `identity approve` and the approval-related spike and gates removed; automatic
   integrity gates kept.
3. **Access (OQ-3)**: exactly two roles, `agent` and `admin`; no manager, team lead or other access
   concept; principal = admin; Agentic Org is an admin client.
4. **Retention and forgetting people (OQ-4)**: memories are kept until the agent is told to forget;
   forgetting is per agent (the admin fans out); forgetting a person pseudonymises (placeholder,
   names, aliases, identity links and identifying attributes removed, mentions redacted through
   spans, re-embedding and re-indexing, everything learned kept), with an audit trail that never
   keeps the erased name; one line on re-identifiability.
5. **Spikes**: launchd and socket activation dropped (the host supervises; standalone users run
   `agent-memoryd serve`); Turso proposed to replace SQLite, pending S-3; the OS-authentication
   spike folded into the credentials design.
6. **Network first**: TCP + TLS from P1a, spoken by the light CLI; the Unix socket for trusted local
   use; transport choice pending the CLI spike.
7. **Host-agnostic**: agent-memory knows nothing about Agentic Org and exposes an admin management
   API (create, list, delete, credentials, export, import, move, status).
8. **Agent identity and credentials**: committed identity files without secrets; resolution order
   with `ambiguous_agent`; `init`, `whoami`, `login`, `logout`; device keys, challenge-response,
   short-lived tokens, device-code enrollment, admin presence, host-injected tokens; a threat model.
9. **Signing (OQ-5, answered after the first round-4 pass)**: no code signing or notarization for
   now; macOS builds are not a concern at this stage. Nothing in P0, P1a or P1b may depend on a
   signed or notarized binary, entitlements or an Apple Developer ID; on macOS the device key uses
   the login Keychain plus the `0600` file fallback; Secure Enclave keys, Keychain access groups and
   the signed helper move to a later signed-builds milestone; admin presence on macOS falls back like
   other platforms without presence, keeping the explicit opt-in and the audit flag.

### How each decision was applied

| # | Applied as | Where |
| --- | --- | --- |
| 1 | Pinned manifest in the binary; download into `models/.partial/` with resumable ranges, size and hash checked while streaming, atomic install; `embedding.download = auto \| manual`, `embedding.mirrors`, `AGENT_MEMORY_MODEL_MIRROR`; `model install --from <file>`; progress in `status` and `hello`; `meta.degraded: ["vector_downloading"]`. The ~200 MB package concern is gone | [server and CLI §9.3](agent-memory-server-and-cli.md#93-download-on-demand-pinned-by-hash) |
| 2 | Changes `form`, `activate`, `evolve`, `demote`, `revert`, `edit`; lineage weights `r = S · τ · q · c` normalized, contradictions negative, triggers; gates: evidence (stricter for value and purpose), lineage (no external content), rules, rate, probation (28 days for value and purpose), a weekly drift budget enforced at runtime; `identity changes` (the change feed), `identity explain`, `identity edit`, `identity revert`; `identity approve\|reject` and the approval config removed; `identity_lineage` table | [model §8](agent-memory-model.md#8-identity-and-core-memories), [interfaces §8.15](agent-memory-interfaces.md#815-identity-and-review) |
| 3 | Roles in every `OpSpec` (`none`, `agent`, `admin`); `principal_op`, `PrincipalAuth`, `Caller`, grants (`cross_agent_read`, `people_admin`, viewer) removed; trust `principal` renamed `admin` and a `person` trust added for people's words relayed by an admin client (no access meaning); `act_as`, `content_trust` and `attribution` for admin clients | [access §2](agent-memory-access.md#2-roles), [interfaces §4](agent-memory-interfaces.md#4-roles-agents-and-trust), [architecture §2.2](agent-memory-architecture.md#22-trust-and-authority) |
| 4 | Retention off by default (`episode_retention_days = 0`); `forget --person` as a resumable pseudonymisation job with mention spans, a residual pass, re-embedding, node erasure, physical erasure (`secure_cleanup`), a privacy epoch for in-flight worker jobs, `forget_log` without the name, tests FP-1 to FP-10 including a byte scan | [ingestion §14.1](agent-memory-ingestion.md#141-forgetting-a-person-pseudonymisation), [storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1) |
| 5 | No `service install`, launchd or systemd units, socket activation or idle exit; S-4 dropped; S-3 re-scoped to Turso vs SQLite with storage §7.0 listing what either engine must show; S-5 re-scoped to credentials and keystores | [server and CLI §6](agent-memory-server-and-cli.md#6-server-lifecycle), [storage §7.0](agent-memory-storage.md#70-turso-the-owners-choice-deferred-behind-the-port-spike-s-3), [plan §4](agent-memory-implementation-plan.md#4-phases) |
| 6 | TLS listener (`rustls`, TLS 1.3, pinned server key, ALPN) and the Unix socket from P0/P1a; host mode, the host socket and the token-only agent socket removed; the spool replayed by the client | [server and CLI §4](agent-memory-server-and-cli.md#4-transports) |
| 7 | Admin management API (§8.16 of interfaces); Agentic Org section rewritten as an admin client (broker with `act_as = agent`, optional injected tokens, sandbox requirement) | [interfaces §8.16](agent-memory-interfaces.md#816-admin-management-api), [interfaces §12](agent-memory-interfaces.md#12-agentic-org-integration) |
| 9 | macOS keystore: login-Keychain generic-password items with the file fallback; no presence check on macOS (refused until the audited `admin_presence = "none"` opt-in, or a server under its own OS user); a threat-model row for unsigned macOS; S-5 limited to unsigned keystores; AC-10 and AC-11 need no signed binary; Secure Enclave, Keychain access groups, `agent-memory-auth` and Touch ID moved to the signed-builds milestone (not scheduled) | [access §6.2](agent-memory-access.md#62-device-keys), [§6.5](agent-memory-access.md#65-admin-credentials), [§6.8](agent-memory-access.md#68-later-milestone-signed-builds), [§8](agent-memory-access.md#8-threat-model), [plan §4](agent-memory-implementation-plan.md#4-phases) |
| 8 | New spec [access](agent-memory-access.md): identity files, resolution, commands, device keys and keystores per platform, enrollment, handshake and tokens, admin credentials, host tokens, revocation and audit, the threat model, AC-1 to AC-14; Hello auth in the IDL (`KeyProof`, `Grant`, `Auth` frame), `access.proto`; primer with the identity rule | [access](agent-memory-access.md), [interfaces §14.9-§14.10](agent-memory-interfaces.md#149-frameproto) |

### New requirement changes RC-36 to RC-46

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-36 | The model is a hard dependency shipped with the server package (~200 MB) | Downloaded on demand, pinned by hash in the binary, cached in the data directory, configurable mirror, offline install from a file; degraded with progress until ready | OQ-1 |
| RC-37 | Promotion gates with verified-principal approval for values and purpose | Identity emerges from memories without approval; lineage with ids and weights on every change; admin view, edit, revert and change feed; integrity gates kept | OQ-2 |
| RC-38 | Principals with authority, people's grants, viewer roles | Two roles, `agent` and `admin`; principal = admin; hosts are admin clients | OQ-3 |
| RC-39 | 90-day transcript retention; `forget --person` purges across agents | Kept until forgotten; forgetting per agent (admin fan-out); a person is pseudonymised, nothing learned is deleted | OQ-4 |
| RC-40 | User service with socket activation (launchd, systemd) | Foreground `serve`, host or operator supervision; no socket activation | Owner, decision 5 |
| RC-41 | SQLite is the embedded default | Embedded engine pending spike S-3 (Turso); either fits behind the port | Owner, decision 5 |
| RC-42 | Unix sockets for the light CLI and hosts; TLS only for gRPC (P3b) | TLS over TCP from P1a for the light CLI; the Unix socket for trusted local use; transport pending S-1 | Owner, decision 6 |
| RC-43 | An Agentic Org-specific host mode | A host-agnostic admin management API; Agentic Org is an admin client | Owner, decision 7 |
| RC-44 | Agent id configured per harness (RC-35) | Agent identity files in the repository and a resolution order ending in `ambiguous_agent` | Owner, decision 8 (supersedes RC-35) |
| RC-45 | Local principal authentication or `principal_unverified`; host and agent sockets (RC-32) | Device keys, challenge-response, short-lived tokens, enrollment, admin presence, host-injected tokens; a threat model per deployment | Owner, decision 8 (supersedes RC-32) |
| RC-46 | macOS keys in the Secure Enclave and admin presence by Touch ID through a signed helper (open question OQ-5) | No signed or notarized binary, entitlements or Apple Developer ID in P0-P1b: login-Keychain keys with the file fallback, no macOS presence check (audited opt-in); signed builds are a later milestone | OQ-5, deferred by the owner |

### New decisions AM-ADR-35 to 43

**AM-ADR-35 The embedding model is downloaded on demand** (amends AM-ADR-18). *Context*: OQ-1: a
~200 MB package was unwelcome. *Decision*: the server binary pins each model's manifest (files,
sizes, blake3 hashes, upstream revision); the server downloads the model on first start (or on
`model install`) from configurable mirrors, verifies every byte while streaming, installs it
atomically into the data directory's content-addressed cache, and serves lexical + graph retrieval
with progress until it is ready; `model install --from <file>` covers offline machines.
*Consequences*: small packages; one network access by the server, verified and optional
(`download = "manual"`); mirrors need no trust.

**AM-ADR-36 Identity emerges from memories, with lineage and no approvals** (amends AM-ADR-22).
*Decision*: facets are formed, activated, evolved and demoted by the sleep cycle's identity job;
every change stores its lineage (memory ids, normalized weights, triggers); gates are automatic
integrity checks (evidence, no external content in the lineage, rules, rate, probation, a weekly
drift budget); the admin acts after the fact through the change feed, edits (stored as `admin`
memories in the lineage) and exact reverts. *Alternatives*: approval for values and purpose (the
round-2 default), rejected by the owner. *Consequences*: identity is explainable change by change;
nothing waits for a person.

**AM-ADR-37 Two roles** (replaces the access part of AM-ADR-05; amends AM-ADR-26 and AM-ADR-29).
*Decision*: `agent` (its own store only) and `admin` (everything); "principal" means the admin; no
other access concept. Trust stays a property of content: `admin` > `system` > `person` > `agent` >
`external`, where `person` is a person's words relayed by an admin client with a verified author.
Hosts are admin clients; `act_as = agent` lets a broker run a call with the agent's semantics.
*Consequences*: a much smaller authorization surface; finer policies (who in an organization may
use a host's memory commands) belong to the host.

**AM-ADR-38 Forgetting a person is pseudonymisation** (amends AM-ADR-29). *Decision*: memories are
kept until the agent is told to forget; forgetting a person in a store replaces them with a stable,
per-store placeholder, removes names, aliases, identity links and identifying attributes, redacts
mentions through recorded spans plus a residual pass, re-embeds and re-indexes, physically erases
old bytes, and keeps every memory, lesson and relationship; the audit holds no name and no hash of
one. *Consequences*: the agent keeps what it learned; the placeholder may still be re-identifiable
from context; mention spans become part of the link stage from P1a.

**AM-ADR-39 Network first** (amends AM-ADR-15; supersedes AM-ADR-32). *Decision*: a TLS listener
(TLS 1.3, `rustls`, the server's key pinned by clients, ALPN) from P1a and the Unix socket for
trusted local use, both with the same credentials; the light CLI speaks TLS; whether it uses the
AMP frame or gRPC over TLS, and how it resumes sessions, is **pending spike S-1**. Host mode and its
sockets are removed. *Consequences*: sandboxed agents and other machines reach the server; the light
CLI's budget grows (≤ 4 MB, ≤ 45 crates, pending S-1; settled in round 5 by RC-47 / AM-ADR-44 at ≤ 3 MB and ≤ 25 linked crates). *Round 6*: ALPN now offers `amp/1` and HTTP (`http/1.1`, `h2`); gRPC is superseded by AM-ADR-49.

**AM-ADR-40 Agent identity files and credentials** (supersedes AM-ADR-31; amends AM-ADR-25).
*Decision*: committed identity files name agents without secrets; the CLI resolves the agent or
fails with `ambiguous_agent`; device keys per (machine, agent) live in the OS keystore
(non-exportable where hardware allows), tokens come from a challenge-response bound to the TLS
session, enrollment is a device code approved by the admin (automatic for the same OS user on a
local single-user server), admin credentials sit behind user presence, and hosts inject short-lived
per-agent tokens or broker. *Context*: a same-OS-user agent that can run the CLI can use whatever
the CLI uses; the design is honest about it (access §8). *Consequences*: agents move between
machines by file and login; isolation is real only with a host sandbox. *Round 8*: S-5 showed that
polkit "user presence" on Linux is a password check that a same-user process knowing the password
can answer through a pty; amended by AM-ADR-58 (the polkit password check), AM-ADR-59 (FIDO2
strong presence, P2) and AM-ADR-60 (Linux keystores and the token cache). *Round 18*: amended by
AM-ADR-77: admin credentials are keys with no presence check, and enrollment is never automatic for
an OS user (the CLI approves its own request with the owner admin key).

**AM-ADR-41 Embedded engine pending S-3** (amends AM-ADR-27). *Decision*: Turso is evaluated as the
embedded default against SQLite; the port, the logical schema, the export format and the suites are
engine-neutral; SQLite stays the reference design until S-3 reports. *Consequences*: no work below
the port starts before S-3; physical erasure joins the port contract.

**AM-ADR-42 Host-agnostic admin API and lifecycle** (amends AM-ADR-17 and AM-ADR-30). *Decision*:
agent-memory exposes one admin management API (agents, enrollment, devices, tokens, admin keys,
export, upload, import, move, TLS rotation, status) and knows nothing about any host; the server
runs in the foreground or under a host or operator supervisor; socket activation, shipped service
units and idle exit are out of scope. *Consequences*: Agentic Org integrates as an admin client;
standalone users run `agent-memoryd serve`.

**AM-ADR-43 No signed builds in the current scope** (amends AM-ADR-40). *Context*: OQ-5: Secure
Enclave keys, Keychain access groups and Touch ID presence need a Developer ID-signed, notarized
binary with an application-identifier entitlement; the owner deferred signing. *Decision*: nothing
in P0, P1a or P1b depends on a signed or notarized binary, entitlements or an Apple Developer ID. On
macOS, device keys are software P-256 keys in login-Keychain generic-password items (access list:
the `agent-memory` binary), with the `0600` file fallback; admin presence on macOS falls back like
any platform without presence: admin operations are refused unless the person opts in
(`admin_presence = "none"`, `status` warning, `unprotected` audit flag) or runs the server under its
own OS user. Secure Enclave keys, Keychain access groups, the signed helper `agent-memory-auth` and
Touch ID move to a later "signed builds" milestone (access §6.8). *Consequences*: no Apple account or
signing pipeline is needed now; on Macs, keys are protected at rest by the login Keychain but are
exportable through the CLI, and admin operations by same-user agents are possible under the opt-in,
as the threat model states.

### Pending on spikes

| Spike | Pending decision | Specs written to fit either outcome |
| --- | --- | --- |
| S-1 (running) | AMP frame over TLS vs gRPC for the light CLI; TLS session resumption between invocations; the TLS library (`rustls` or a system OpenSSL); light CLI size and crate budget | [server and CLI §4.4](agent-memory-server-and-cli.md#44-light-cli-transport-decided-by-spike-s-1), [§11](agent-memory-server-and-cli.md#11-budgets) |
| S-3 (running) | Turso or SQLite as the embedded engine | [storage §7.0](agent-memory-storage.md#70-turso-the-owners-choice-deferred-behind-the-port-spike-s-3) |
| S-2 (running) | `candle` with the default model: parity, latency, RSS; fallbacks | [server and CLI §9.2](agent-memory-server-and-cli.md#92-runtime-decided-by-spike-s-2) |
| S-5 | Unsigned keystores: login-Keychain items (prompts across upgrades), file, TPM, Secret Service, kernel keyring; which the light CLI links directly; signing latency; polkit presence | [access §6.2](agent-memory-access.md#62-device-keys) |

### Open questions closed

| Question | Closed by |
| --- | --- |
| OQ-1 Model data size in the package | RC-36, AM-ADR-35: downloaded on demand |
| OQ-2 Identity approval policy | RC-37, AM-ADR-36: no approvals |
| OQ-3 Who may read an agent's memory | RC-38, AM-ADR-37: the agent and the admin |
| OQ-4 Retention of memories about people | RC-39, AM-ADR-38: kept until forgotten; pseudonymisation |
| OQ-5 Apple signing identity for macOS builds | RC-46, AM-ADR-43: deferred by the owner; no signing in current scope |

### Document changes (round 4)

| File | Change |
| --- | --- |
| [agent-memory-access.md](agent-memory-access.md) | New: roles, agent identity files, resolution, `init`/`whoami`/`login`/`logout`, device keys and keystores (unsigned, OQ-5), enrollment, handshake and tokens, admin credentials, host tokens, revocation and audit, the signed-builds milestone (§6.8), admin management API, threat model (with unsigned macOS), AC-1 to AC-14 |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | Rewritten: network-first listeners, TLS, transport pending S-1, deployments instead of host mode, lifecycle without socket activation, client-side spool replay, model download on demand, budgets, SC-1 to SC-13 |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | Roles in the catalogue and IDL, admin management API, identity without approvals and the change feed, `forget --person` pseudonymisation, primer with the identity rule, Agentic Org as an admin client, `access.proto`, Hello auth, 78 methods, I-16 and I-17 |
| [agent-memory-model.md](agent-memory-model.md) | Identity formation, lineage, gates and admin tools (§8.2-§8.5); trust `admin` and `person`; memories kept until forgotten |
| [agent-memory-storage.md](agent-memory-storage.md) | Embedded engine pending S-3 (§7.0); port additions for spans, text rewriting, node erasure and physical erasure; `mention_spans`, `identity_lineage`, `forget_log`; credential tables in the registry; trust encoding with `person` |
| [agent-memory-ingestion.md](agent-memory-ingestion.md) | §14.1 pseudonymisation with FP-1 to FP-10; retention off by default; V19 privacy epoch; trust renames |
| [agent-memory-architecture.md](agent-memory-architecture.md), [agent-memory-recall.md](agent-memory-recall.md), [agent-memory-evaluation.md](agent-memory-evaluation.md), [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [agent-memory-ui-v2.md](agent-memory-ui-v2.md), [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md) | Matching changes: concepts, security model, configuration, suites (S9, S10, S11 with forgetting residue), phases (P1a network and credentials, P1b forgetting and identity admin, P3b emergent identity), Agentic Org increment AO-1 to AO-12, risks, requirement markers RC-36 to RC-46 |

## Round 3 (2026-12-02): independent review

An independent reviewer read the round-2 doc set and reported 43 findings; the lead spot-checked
several and set the judgment calls. All 43 are resolved in the specs; the ledger below records each.

### Lead decisions applied

- **R3-01** Local principal operations need OS user authentication; otherwise `principal_unverified`;
  local mode is stated as no protection against a hostile same-user agent; S10 and I-7 scoped to
  host and token modes; local agents use only their configured agent id.
- **R3-02** Host mode disables local mode, uses a host-only socket (token, private directory) and a
  token-only agent socket, and does not ingest the spool.
- **R3-03** Projections capped at `agent` trust; `system` only with a verified verbatim quote;
  `principal` only for rules passing the quote check; never enough for core gates alone.
- **R3-04** `check` has no per-node cap; a hit bound answers `unknown` with `check_truncated`.
- **R3-05** Fail fast only on a missing or refused socket; wait up to 2 s for `HelloOk` once connected.
- **R3-06, R3-27** P1 split into P1a and P1b; suites split into phase subsets; no staging in P1;
  `U = 1.0` until the utility model lands; the stdio host-child transport dropped.
- **R3-07** Read side effects are fire-and-forget, coalesced, lowest-priority lane writes.
- **R3-08** Local `capture` at `agent` trust with source `hook`; Claude Code and Codex hooks documented.
- **R3-09** No shared default agent id. Others as the reviewer proposed or better (below).

### New requirement changes RC-32 to RC-35

| Id | Before | Now | Reason |
| --- | --- | --- | --- |
| RC-32 | Local mode: terminal confirmation for principal operations; host mode trusted any same-uid peer with the host token readable | OS user authentication or `principal_unverified`; local mode not a boundary against hostile same-user agents; host mode: host-only socket and token in a sandbox-denied directory, token-only agent socket, no local mode, no spool | R3-01, R3-02 |
| RC-33 | Capture required a host | Standalone capture through harness hooks at `agent` trust, source `hook`, weighted between self-report and host outcomes | R3-08 |
| RC-34 | Authoritative projections carried the source's trust | Projected memories capped at `agent` (verbatim-quote exceptions); never satisfy core gates alone | R3-03 |
| RC-35 | Default agent id `local:default` | No shared default; configured per harness; fail closed with the fix | R3-09 |

### New decisions AM-ADR-31 to 34

**AM-ADR-31 Local principal authentication.** (*Superseded in round 4 by AM-ADR-40.*) *Context*: R3-01: a same-user agent can drive a pty
and answer a terminal prompt. *Decision*: in local mode, principal operations are authenticated by
the operating system (macOS LocalAuthentication through `agent-memory-auth`, Linux polkit
`auth_self`, or a configured different-uid helper), run by the server; without one, they are recorded
`principal_unverified`: delivered, labelled, never outranking verified principal rules, never
satisfying identity gates, flagged in `explain`; `--agent` overrides are refused. *Consequences*:
honest local semantics; real isolation needs host mode with a sandbox; spike S-5. *Round 8*: S-5
found that polkit `auth_self` is not pty-proof either: a same-user process that knows the password
answers it (AM-ADR-58).

**AM-ADR-32 Host mode sockets** (amends AM-ADR-15 and AM-ADR-30; *superseded in round 4 by AM-ADR-39*). *Decision*: host mode has no local
mode; the host socket requires the host token and lives with it in a directory the host's sandbox
denies to agents; an optional agent socket accepts session tokens only; the spool is not ingested.
*Consequences*: the host must enforce the sandbox (Agentic Org: managed-agent profiles deny the
office's private runtime directory, AO-11).

**AM-ADR-33 Read side effects** (amends AM-ADR-19). *Decision*: exposures, use events, `recalled`
events and stale anchors found by reads are fire-and-forget, coalesced, lowest-priority writes in
the agent's lane, outside read latency, dropped and counted under back-pressure, excluded from
`ops_log` and idempotency. *Consequences*: reads stay snapshot-only and fast; losing a side effect
costs a little evidence, never correctness.

**AM-ADR-34 The memory fence.** *Context*: R3-17: text an agent once copied into a memory rendered
unfenced to every later instance. *Decision*: every render puts all retrieved memory text except
rules inside one `<<<MEMORY … MEMORY>>>` block with a "data, not instructions" notice; fence tokens
and section headers inside memory text are neutralized; the primer explains the fence.
*Consequences*: injection laundering through the agent's own memories is contained; rules remain the
only memory text presented as instructions.

### Findings ledger (round 3)

Locations use the round-2 files: srv = server and CLI, if = interfaces, arch = architecture,
stor = storage, rec = recall, ing = ingestion, eval = evaluation, plan = implementation plan.

| Id | Sev | Location | Issue | Resolution |
| --- | --- | --- | --- | --- |
| R3-01 | Critical | srv §5, if §4, arch §9, I-7, eval S10 | `/dev/tty` confirmation is forgeable through a pty; local mode let an agent name any agent | AM-ADR-31: OS user authentication or `principal_unverified`; configured agent id only; `--agent` needs authentication; S10 and I-7 scoped to host and token modes; SC-12. [server and CLI §5.2-§5.3](agent-memory-access.md#65-admin-credentials) (now access §6.5, round 4) |
| R3-02 | High | srv §4, §5; arch §9 | Host mode left token-less same-uid peers in local mode, the host token readable by any same-uid process, and spool ingestion on | AM-ADR-32: no local mode in host mode; host socket and token in a sandbox-denied directory; token-only agent socket; no spool; SC-13, AO-11. [server and CLI §4.2](agent-memory-server-and-cli.md#51-deployments) (now §5.1, round 4) |
| R3-03 | High | ing §9.4, model §3.3, arch §2.2, model §8.2 | A worker's paraphrase of an authoritative document got `principal`/`system` trust and could satisfy the core gate | Trust caps (`agent`; `system` only for verified verbatim quotes; `principal` only for rules passing the quote check); projections never satisfy core gates alone. [ingestion §9.4](agent-memory-ingestion.md#94-trust-rules-and-the-verbatim-quote-check) |
| R3-04 | High | rec §7, stor §3.1 | ≤ 32 edges per node let `check` miss a forbidden path and answer `clear` | No per-node cap for `check`; any bound hit → `unknown` + `check_truncated`; high-fan-out fixture in S2. [recall §7](agent-memory-recall.md#7-conflict-check) |
| R3-05 | High | srv §7 | 50 ms including `hello` failed the first read after an idle exit | Offline only on a missing or refused socket; ≤ 2 s wait for `HelloOk`; SC-6. [server and CLI §7](agent-memory-server-and-cli.md#7-offline-behaviour) |
| R3-06 | High | plan §4, eval S2/S11, if §8.1 | P1 acceptance depended on P2 features (adoption, fuzzy, projections, staging, U) | P1a/P1b re-cut with phase subsets for every suite; no staging in P1; `U = 1.0` until P2; examples fixed. [plan §4](agent-memory-implementation-plan.md#4-phases), [evaluation §4.1](agent-memory-evaluation.md#41-suite-subsets-by-phase) |
| R3-07 | High | if §7, rec §1, model §6.1, stor §5 | Read side-effect writes unspecified | AM-ADR-33. [ingestion §3.8](agent-memory-ingestion.md#38-side-effects-of-reads) |
| R3-08 | High | if §7, srv §5 | Standalone hosts could not capture | Local `capture` with source `hook`; Claude Code and Codex hooks; versioned adapters; hook factor 0.7. [interfaces §8.12](agent-memory-interfaces.md#812-capture) |
| R3-09 | Medium | arch §12, stor §12.1 | Default agent id `local:default` shared by harnesses | No default; configured per harness; fail closed with the fix. [server and CLI §5.3](agent-memory-access.md#4-identity-resolution) (now access §4, round 4) |
| R3-10 | Medium | ing §5, stor `jobs_once` | Coalescing into a leased job lost updates; snapshot results applied blindly | Coalesce only into ready jobs; `row_version` check before applying. [ingestion §5](agent-memory-ingestion.md#5-job-queue-and-leases) |
| R3-11 | Medium | stor §7.3, ing §3.3, arch §8 | 200 ms background batches vs a 5 ms ack; macOS `F_FULLFSYNC` | Per-platform ack budgets; background transactions ≤ 5 ms (Linux) / 10 ms (macOS) while foreground waits; background commits `NORMAL`. [storage §7.3](agent-memory-storage.md#73-writer-lanes-batching-and-group-commit) |
| R3-12 | Medium | ing §3.5, stor §7.3 | 20/s rate limit vs ≥ 2,000 acks/s target | Limits are runaway protection; the capacity bench raises them; stated in both |
| R3-13 | Medium | rec §3.1, stor §10 | Filter-before-LIMIT lexical at 1M; `--deep` scanned 1.5 GB unbudgeted | Oversampled FTS top-N then filter (H16); cold binary codes for `--deep` (H32) with budgets. [storage §10](agent-memory-storage.md#10-hot-queries-and-indexes) |
| R3-14 | Medium | stor §5, §7.4 | Bound parameters bypass partial indexes; as-of cannot see later-retired rows | Literal-predicate rule and separate query shapes; as-of = valid time with current belief; belief-as-of is an audit query |
| R3-15 | Medium | stor §7.4 | Foreign keys blocked purge and `forget --person`; identity log vs erasure | Delete actions declared on every key; identity-log entries keep ids with `[erased]` reasons; deletion conformance test |
| R3-16 | Medium | if §5, §8 | Contradictory enums and limits; undefined `about.appraisal`; no kind for lessons | Full IDL ([interfaces §14](agent-memory-interfaces.md#14-full-idl-agentmemoryv1)): one `Outcome`, optional `kind` with a default, explicit gist threshold, kind `procedure`, appraisal section; I-14 |
| R3-17 | Medium | if §9 | Only external memories fenced; laundering through the agent's own memories | AM-ADR-34; primer updated; I-13. [interfaces §9](agent-memory-interfaces.md#9-rendering-and-token-budgets) |
| R3-18 | Medium | if §8.9, stor §7.4, ing §9.4 | `rule apply` "principal / system" vs the DDL; source rule keys over 128 bytes | Principal only; hashed source rule keys (≤ 46 bytes) |
| R3-19 | Medium | stor §8 | RLS bypassed by the table owner; no single writer across servers; unrealistic shared vector path | `FORCE ROW LEVEL SECURITY` and a non-owner role; `pg_advisory_xact_lock` per agent; shared vector path unbudgeted until measured |
| R3-20 | Medium | if §10 | No events for status transitions, epochs, proposed rules, note commits | `status_changed`, `epoch_bumped`, `rule_proposed`, `note_committed` |
| R3-21 | Medium | model §8.3, eval S9 | Weekly Jaccard ≤ 0.2 fails small core sets; budget demotions counted | Count of non-principal changes ≤ max(2, ⌊0.2 × size⌋), budget demotions excluded |
| R3-22 | Medium | ing §11 | People auto-merged on similar names | Person and agent merges only on identity or principal confirmation (`entity merge`, `review`) |
| R3-23 | Medium | stor §7.4, if §8.10 | One staged text per section: instances clobbered each other | Per-session deltas (`note_deltas`); commit applies only the caller's; `if_etag` |
| R3-24 | Medium | model §4.3, srv §10 | Calibration keyed by an agent-supplied model label | Per agent; model label honoured only when host-asserted |
| R3-25 | Medium | arch §11, plan §3, srv §9.2 | "No regex" vs `tokenizers`; `forbid(unsafe)` vs the weights mmap | Documented exceptions confined to `agent-memory-embed`; unsafe allow-list |
| R3-26 | Medium | REVIEW OQ-1, plan §7 | Separate model package or lean default would undermine the required model | Model is a hard dependency; lean build never default or distributed; OQ-1 open for the size |
| R3-27 | Medium | plan §4, srv §4.2 | P1 too large; stdio host-child transport unused | P1a/P1b (R3-06); stdio dropped |
| R3-28 | Low | arch §10.3 | "One of two ways" listed three | Fixed |
| R3-29 | Low | arch §2.1, model §2, §6.2, §5; ing §3.3 | Hot tier defined three ways; sleep trigger per server vs per agent | One definition (model §6.2); sleep per agent store |
| R3-30 | Low | stor §10, REVIEW, srv §7, arch §2, if examples | Q-number and `s-` prefix collisions; reused example refs | Hot queries H1-H32; spool ids `sp-`; example refs unique |
| R3-31 | Low | arch §4, §12; model §10 | Stale suite ranges | S1-S11; S3, S6-S9 |
| R3-32 | Low | if §11 | Primer 1,045 bytes, over the 1 KiB gate | Rewritten (977 bytes) |
| R3-33 | Low | rec §4 | Worked example contradicted its arithmetic | Graph ranks corrected, fusion recomputed, tie-break explained |
| R3-34 | Low | stor §7.4 | `memory_vectors` `WITHOUT ROWID` with 1.5 KB rows | Rowid table with a unique key and a binary code column |
| R3-35 | Low | stor §7.4, ing §3.7 | Idempotency keys unique forever; `mentions.current` stale after clock expiry; exposures need a trajectory | Keys cleared after 24 h; readers re-check validity and purge flips `current`; exposures keyed by trajectory or session |
| R3-36 | Low | rec §3.2 | A helpful rating lowered `U` below an unrated 1.0 | `U` normalized by the prior: continuous, helpful ≈ 1.07 |
| R3-37 | Low | rec §12 | Every lesson suspect until the P4 auditor | Auto-restore on helpful use in the new epoch |
| R3-38 | Low | if §4, §12 | "Exactly one agent store" vs fan-out operations; Agentic Org rows without a 1:1 operation; `invoke` JSON vs a JSON-free adapter | Fan-out operations listed and marked; `review` operation; `agent detach\|attach`; `search` = `admin search`; `invoke` forwards `json_request` text serialized by Agentic Org |
| R3-39 | Low | various | Naming drift | Space-separated operation names; registry layouts `schema_per_agent`/`shared`; P3a/P3b; requirements file renamed `req-01-agent-memory.md`; history link labels updated; ADR-09 and ADR-10 index entries corrected |
| R3-40 | Low | arch §13, plan §4, eval §4 | Context kit still on the roadmap | Removed; prompt management is a non-goal |
| R3-41 | Low | stor §11, srv §2 | Query-embedding cache shared across agents (timing side channel); one-shot ops without `serve.lock` | Cache per agent store; one-shot takes `serve.lock` or forwards to the server |
| R3-42 | Low | stor §8 | Custom predicates vs read-only `am_shared`; HNSW "hot set" without a column | Built-ins in `am_shared`, custom per agent (union); `memory_vectors.hot` with a partial HNSW |
| R3-43 | Low | stor §3.1 | Hop cost stated as fact | Marked as a target, measured by S-3 and the bench |

### Document changes (round 3)

| File | Change |
| --- | --- |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | Rewritten: host mode sockets, local principal authentication, configured agent ids, offline timing, model as hard dependency, exceptions, SC-12, SC-13; stdio removed |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | Rewritten: full IDL (§14), unified enums, fan-out operations, fence, hook capture, per-session notes, new events, `review` and `entity merge`, phases P1a/P1b, I-13 to I-15 |
| [agent-memory-storage.md](agent-memory-storage.md) | Foreign-key actions, `note_deltas`, `row_version`, `principal_verified`, rowid vectors and cold codes, hot queries H1-H32 with oversampling and literal predicates, per-platform budgets, Postgres RLS and cross-server writer, caches per agent |
| [agent-memory-recall.md](agent-memory-recall.md) | Read side effects, `check` without per-node cap, fuzzy rules for people, fence in rendering, normalized `U`, epoch auto-restore, worked example corrected, appraisal section |
| [agent-memory-ingestion.md](agent-memory-ingestion.md) | Side effects of reads (§3.8), job coalescing, hook capture, projection trust caps, person merges, per-agent sleep, purge details |
| [agent-memory-model.md](agent-memory-model.md) | Hook factor, per-agent calibration, gist threshold, projection trust, hot-tier definition, identity gates and drift metric |
| [agent-memory-architecture.md](agent-memory-architecture.md), [agent-memory-evaluation.md](agent-memory-evaluation.md), [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md), [agent-memory-ui-v2.md](agent-memory-ui-v2.md) | Matching changes; suite subsets by phase; P1a/P1b; spike S-5; context kit removed |
| [requirements/req-01-agent-memory.md](requirements/req-01-agent-memory.md) | Renamed from `req-01-agent-memory-and-epistemic-storage-kernel.md`; RC-32 to RC-35 |

## Round 2 (2026-12-02): owner direction

### Inputs

The owner's direction for this revision: (B1) a light agent CLI and a heavy server; (B2) agents
manage their own memory consciously, plus automatic capture; (B3) human-like encoding where
"emotional" impact drives detail and permanence; (B4) memory shapes behaviour, identity and meaning;
(B5) layers and a live pipeline with millisecond acknowledgement and background consolidation; (B6)
a v2 UI with v1 exposures. During the revision the owner added: make the graph and retrieval about
an entity explicit; make the agent the unit of memory with one store per agent; choose Postgres
layouts with cheap per-agent isolation; and remove every form of shared memory between agents in
favour of documents and per-agent projections.

### Loose ends from the first round, closed

- The first round cited commits `794c28c12` and `5eafcbd54` as the location of the original
  documents. Both are in the **vgmello/agentic-org** repository, not this one; every citation now
  says so.
- Q1-Q12 decided (above); RC-1 to RC-16 accepted, with RC-8, RC-10 and RC-12 changed by later RCs.
- AM-ADR-11: the "excluded nested workspace" interim option is dropped.
- Q5 overridden: a local embedding model in the default build (AM-ADR-18).

### New requirement changes RC-17 to RC-31

Applied to [REQ-01](requirements/req-01-agent-memory.md) with `[RC-n]`
markers.

| Id | Requirement before | Now | Reason |
| --- | --- | --- | --- |
| RC-17 | One executable | Two binaries: light CLI `agent-memory`, server `agent-memoryd` | B1 |
| RC-18 | JSON Schema catalogue; stdio and socket JSON lines | Protobuf IDL as the single source; AMP-JSON; frame and gRPC transports; JSON lines retired | B1; one IDL for CLI, hosts, remote clients and the UI |
| RC-19 | Embeddings optional; lexical + graph default (RC-8) | Local embedding model required in the default server build; lexical + graph degraded fallback | Owner override of Q5 |
| RC-20 | No daemon lifecycle beyond `serve`; no offline story | Explicit, socket-activated or host-supervised server; no auto-spawn; offline write spool; token and mTLS authentication for remote access | B1 |
| RC-21 | About ten verbs, no host capture | Agent verbs `remember`, `recall`, `about`, `reflect`, `forget` (+ `check`, `context`); primer; host `capture` of outcomes and feedback | B2 |
| RC-22 | Extraction after `retain`; direct writes applied in one transaction | Live pipeline: durable ack at intake, stages, timings, back-pressure, idempotency, retrievability per stage | B5 |
| RC-23 | No appraisal | Appraisal and salience model driving detail, decay, priority, retrieval weight and promotion; calibrated self-report; derived emotion vocabulary | B3 |
| RC-24 | Memories do not decay (only utility for preferences and heuristics) | Accessibility decay by base-level activation modulated by salience; tiers; immutable content | B3, B5 |
| RC-25 | No identity | Core memories, self-model, governance (slow, auditable, explainable, reversible, principal rules outrank, poisoning-resistant) | B4 |
| RC-26 | No UI considerations | v1 exposes ids, appraisal, stage and tier, event outbox and stream, graph queries | B6 |
| RC-27 | Banks and views (RC-12) | One store per agent; instances and sub-agents share; entities instead of scopes | Owner: the agent is the first-class citizen |
| RC-28 | Banks, promotion to role banks; (draft) shared commons | No shared memory; documents are the shared medium; per-agent projections; rules per agent with host fan-out by key or authoritative documents | Owner: sharing between agents is out |
| RC-29 | Single SQLite store per tenant; Postgres schema per store | SQLite file per agent with a registry; Postgres `schema_per_agent` default and `shared` for fleets; scale targets per agent and per server with plan tests | Owner: per-agent stores at scale |
| RC-30 | Graph used for recall and checks only | `about` and `relations` as first-class operations; people as first-class entities with identities and privacy | Owner question on graph and entity retrieval |
| RC-31 | Suites S1-S5 | Suites S6-S11 (salience, pipeline latency, decay, identity drift, poisoning, entities); fleet, concurrency, light CLI and model benchmarks | Verify the new direction |

### New decisions AM-ADR-13 to 30

**AM-ADR-13 Two binaries.** *Context*: B1; agents need a small, fast, dependency-free CLI; storage,
model and pipeline need a long-lived process. *Decision*: `agent-memory` (light CLI) and
`agent-memoryd` (server and admin), mirroring Agentic Org's `agent-os` and `agentic-org`. The light
name is the product name because it is what agents and people type every day; the daemon takes the
Unix `d` suffix. *Alternatives*: one binary with a client mode (the client would carry the server's
dependencies and size); CLI opening the store directly (every call loads SQLite and, for vector
recall, a model). *Consequences*: a server must be running for reads; offline writes spool.

**AM-ADR-14 Protobuf as the single source of truth.** *Context*: gRPC for remote clients and the
UI, a light CLI without JSON, and agent-friendly JSON. *Decision*: `proto/agentmemory/v1` defines
the service and messages; AMP-JSON (proto field names, short enum names, all fields, RFC 3339 times,
strict input) is generated; JSON Schemas, CLI tables, help and MCP tools are generated with `protox`
and `prost`, committed and diff-checked; a descriptor snapshot gates compatibility. *Alternatives*:
keep JSON Schema as the source (no native streaming or gRPC, JSON in the client). *Consequences*: a
code generator in the workspace; JSON stays first-class for agents. *Round 6*: gRPC is dropped;
protobuf stays the source and also generates the HTTP routes, OpenAPI and TypeScript types
(AM-ADR-49).

**AM-ADR-15 Transports.** *Decision*: the AMP frame (preface `AMP\x01`, 4-byte big-endian length,
protobuf `Frame` with call ids, results, events, cancel, go-away) over a Unix socket for the light
CLI and hosts (*Round 3*: the stdio host-child transport is dropped, nothing consumed it; host mode
uses a host-only socket and an optional token-only agent socket, AM-ADR-32); gRPC (TLS 1.3 or Unix socket) with gRPC-Web for
remote clients and the UI (P3b); an MCP bridge as a frame client. Same messages, method names and
dispatcher on every transport. *Alternatives*: gRPC for the light CLI (HTTP/2 stack and runtime in
the client; spike S-1 measures it); JSON lines (no binary efficiency, no streaming contract).
*Consequences*: two framings to test; the frame client fits the ≤ 3 MB budget. *Round 6*: the
gRPC and gRPC-Web door is superseded by the HTTP/JSON API (AM-ADR-49); the frame rules are AM-ADR-51.

**AM-ADR-16 Async runtime only at the gRPC edge** (amends AM-ADR-09). *Decision*: the core, the
frame server, the pipeline and the light CLI stay synchronous (threads, bounded queues); the gRPC
edge runs a small `tokio` runtime and hands calls to the core through bounded channels.
*Consequences*: small binaries and simple reasoning; gRPC is optional. *Round 6*: amended by
AM-ADR-49 to "`tokio` only in the optional HTTP edge crate `agent-memory-http`"; gRPC is gone.

**AM-ADR-17 Server lifecycle and offline behaviour.** *Context*: REVIEW F-11 forbade detached
auto-spawn; B1 asks for zero setup. *Decision*: foreground `serve`, a user service with socket
activation (launchd `Sockets`, systemd `.socket`, installed without root), or host supervision; the
CLI never starts a server; idle exit only for socket-activated servers after the pipeline drains;
writes spool durably when the server is offline and are ingested exactly once; reads fail fast with
the fix. *Round 3*: only a missing or refused socket counts as offline; once connected the CLI
waits up to 2 s for `HelloOk` (a socket-activated server starting after an idle exit), and a
spooled retry carries the same idempotency key; the spool is ingested in local mode only.
*Consequences*: the operating system supervises on-demand starts; containers use `serve`.

**AM-ADR-18 Default embedding model** (supersedes AM-ADR-07). *Decision*:
`granite-embedding-97m-multilingual-r2` (Apache-2.0, 384 dims, CLS pooling, multilingual, code-aware)
on `candle`, CPU only, weights memory-mapped, the token table f16; shipped in the distribution next
to the server, hash-pinned in the binary, copied to a hash-keyed model cache; explicit `model
install` for other installs; re-embedding on change with an atomic switch. *Alternatives*:
`multilingual-e5-small` (MIT; first fallback), EmbeddingGemma (licence terms bind downstream use),
larger models (CPU cost), `ort` (native library downloads). *Round 3*: the model is a hard
dependency of the server package (no model-less package; the lean build is never the default);
`fancy-regex` (through `tokenizers`) and the weights' memory-map are the documented regex and
`unsafe` exceptions, confined to `agent-memory-embed`. *Consequences*: ~200 MB of model data
(OQ-1); RSS ≤ 350 MB while loaded, unloaded when idle; spike S-2 gates the choice.

**AM-ADR-19 Acknowledge, then consolidate** (amends AM-ADR-10). *Decision*: intake writes the
memory durably and lexically indexed in one group-committed transaction and acknowledges; encoding,
appraisal, linking and consolidation run as jobs with stated budgets; the pipeline never blocks on
the model; duplicates merge at the link stage. *Consequences*: millisecond saves; eventual
consistency for vector and graph retrieval within seconds (`meta.pending`). *Round 9*: the
acknowledgement waits for a durable commit that runs off the CPU writer threads (a `FULL` commit
pool, or the WAL-sync stage if it clearly wins; AM-ADR-61).

**AM-ADR-20 Appraisal-driven salience.** *Decision*: the channels, weights, noisy-OR, source-trust
factors, self-report calibration and caps, tagging and re-appraisal, and the derived emotion
vocabulary of [model §4](agent-memory-model.md#4-appraisal-and-salience). Valence never changes
decay or ranking. *Round 3*: harness-hook outcomes (local `capture`) enter the outcome channel at
factor 0.7, above self-report and below host or system outcomes; self-report is calibrated per
agent, and a model label splits the statistics only when a host asserts it. *Alternatives*:
LLM-rated importance (Generative Agents; costly, unstable, self-reported); no appraisal. *Consequences*: salience is explainable from stored signals;
weights are calibrated by S6 and S8.

**AM-ADR-21 Forgetting as accessibility.** *Decision*: base-level activation with
salience-modulated decay; only use strengthens (shown-not-used does not); tiers move vectors out of
the hot index; content is immutable and changes only by supersession or retraction. *Alternatives*:
exponential recency (Generative Agents), spaced-repetition schedulers (FSRS-like models need review
outcomes we do not have for most memories). *Consequences*: cheap sweeps through `tier_check_at`;
smaller hot indexes at scale.

**AM-ADR-22 Identity and core memories.** *Decision*: six facets, a deterministic self-model after
the rules, promotion through evidence, lineage, rule, rate, approval and probation gates, an
identity log with etags, explain and exact revert, a drift gate. *Round 3*: projections, hook
observations and unverified principals never satisfy an evidence gate alone; values and purpose
need a verified principal; drift is counted as non-principal changes per week, ≤ max(2, ⌊0.2 × core
set size⌋), excluding budget demotions. *Consequences*: identity forms
slowly from evidence; poisoning needs to pass every gate; principal approval keeps values and
purpose under people's control.

**AM-ADR-23 Agent verbs and host capture.** *Decision*: five verbs agents use consciously, plus
`check` and `context`; a primer for the agent's context; host `capture` for objective outcomes and
people's feedback. *Consequences*: a small surface agents learn from `--help`; objective signals
flow without the agent spending tokens.

**AM-ADR-24 v1 exposes what the v2 UI needs.** *Decision*: an event outbox written in the same
transaction as each change, stable ids and refs, appraisal, stage and tier on every memory, graph
and identity queries; subscription in P3b; gRPC-Web for browsers. *Consequences*: the UI is a client,
not a redesign. *Round 6*: browsers use the HTTP/JSON API with Server-Sent Events and a cookie
session (AM-ADR-49, AM-ADR-50).

**AM-ADR-25 The agent is the unit of memory** (amends AM-ADR-04; replaces RC-12's banks). *Decision*:
one store per `agent_id`; every call bound to one agent; instances and sub-agents share the store
through one writer lane; sessions separate working memory and provenance; scopes become entities.
*Round 3*: standalone agent ids are configured per harness; there is no shared default.
*Alternatives*: banks and views (first round): memory partitioned by project or team, at odds with
an agent's single, continuous understanding. *Consequences*: isolation by construction; no
cross-store reads on behalf of an agent.

**AM-ADR-26 No shared memory; documents are the shared medium.** *Context*: the owner removed every
sharing mechanism (an interim commons design was dropped before publication). *Decision*: no shared
stores, mounted views or propagation between agents. Knowledge not about an agent lives in
documents; each agent keeps its own projection with source references and hashes; what others said
is the agent's episodic memory with the speaker's trust. Rules are per agent: given directly, applied
by a principal (through the host) with one key to many agents (updated and retracted by key), or
adopted from a document the host marks authoritative, with a verbatim-quote check. *Round 3*:
projected memories are capped at `agent` trust (`system` only for verbatim quotes of hash-verified
text, `principal` only for rules passing the quote check) and never satisfy core gates alone;
`rule apply` is principal-only; source rule keys hash the URI. *Consequences*: identical documents are
projected once per agent (cost accepted); no store can be contaminated by another; principal rules
still reach everyone and outrank everything.

**AM-ADR-27 SQLite: one file per agent.** *Decision*: `agents/<slug>--<hash12>/memory.db` plus
`registry.db`; a store manager with an LRU of open stores, lazy reader pools, idle close with
`wal_checkpoint(TRUNCATE)`, cache division; one writer lane per open store on a shared writer pool;
group commit with savepoints; lazy migrations. *Round 3*: background transactions hold the lane
≤ 5 ms (Linux) / 10 ms (macOS) while foreground work waits and commit with `synchronous = NORMAL`;
every foreign key declares its delete action; notes keep per-session staged deltas; jobs coalesce
only into ready jobs and stage results are applied only on an unchanged `row_version`.
*Alternatives*: one file with an agent column
(contention, no per-agent move or delete, one corruption domain). *Consequences*: per-agent backup,
export, move and delete are file operations; fleet costs are bounded by the LRU. *Round 9*: amended by
AM-ADR-61 (durable commits off the CPU threads), AM-ADR-62 (cheap migration steps) and AM-ADR-65 (store manager
corrections, cold opens).

**AM-ADR-28 Postgres layouts.** *Decision*: `schema_per_agent` by default up to 1,000 agents per
database (one pool, `SET LOCAL search_path`, agent affinity, backend recycling, lazy migrations);
`shared` with `agent_rid`, RLS and optional hash partitions beyond; database-per-agent rejected
(connections and pools per database, per-database catalogs and autovacuum); online per-agent
migration between layouts through export and incremental export. Spike S-PG confirms the threshold.
*Round 3*: `FORCE ROW LEVEL SECURITY` with a non-owner role; `pg_advisory_xact_lock` per agent for
one writer across servers; the `shared` layout's vector scan is not budgeted until measured.
*Consequences*: per-agent dump and drop in the default layout; a documented path to large fleets.
*Round 9*: S-PG confirmed 1,000 agents per database as a ceiling and made affinity, recycling by
schemas touched, the lock-table setting and export-stream per-agent backups mandatory (AM-ADR-63).

**AM-ADR-29 The graph lives in the store; entities are first-class.** *Decision*: a property graph
in relational tables (nodes, aliases, identities, claim edges, mentions, links, sources), a
predicate registry, traversal in the core over covering indexes; fuzzy names through a trigram index
(FTS5 `trigram`, `pg_trgm`) instead of the first round's MinHash table; `about` and `relations` as
operations; people linked to host identities with privacy rules. *Round 3*: `check` reads every
edge of a node (no per-node cap) and answers `unknown` with `check_truncated` when a walk bound is
hit; person and agent entities merge only on identity or principal confirmation. *Alternatives*: a graph database
(second consistency domain and service for ≤ 3-hop queries). *Consequences*: identical graph answers
on every backend; every hop is one indexed query.

**AM-ADR-30 Agentic Org integration** (supersedes AM-ADR-03). *Decision*: the office supervises
`agent-memoryd serve --host-mode` through `org-supervise` on a private Unix socket with a host
token; the adapter depends only on `agent-memory-proto` (default features); agents use `agent-os
memory`; the office captures outcomes and feedback, creates a store at hire and archives it at
offboarding, applies rules by key, and registers documents it marks authoritative. *Round 3*: the
host socket and token live in the office's private runtime directory, which the managed-agent
sandbox must deny; `invoke` forwards `json_request` text serialized by Agentic Org. *Consequences*:
one CLI for Agentic Org agents; the office asserts every caller.

### New findings and risks

| Id | Sev | Issue introduced by the new direction | Resolution |
| --- | --- | --- | --- |
| N-01 | High | Self-reported appraisal invites salience inflation and gaming | Calibration per agent and model, low weight, caps; gate in S6 ([model §4.3](agent-memory-model.md#43-calibrating-self-report)) |
| N-02 | High | Core memories are a high-value poisoning target with lasting behavioural effect | Lineage, evidence, rule, rate, approval and probation gates; audit, explain, revert; S9, S10 |
| N-03 | High | Thousands of per-agent stores stress file descriptors, page cache and migrations | Store manager LRU, cache division, lazy migrations, fleet bench, plan tests |
| N-04 | Medium | Two processes add lifecycle and version-skew failures | `hello` negotiation, spool, socket activation, `unsupported` with upgrade hints; SC tests |
| N-05 | Medium | The model in the default build costs package size (~200 MB), RAM (≤ 350 MB) and CPU next to agents | Memory-mapped weights, f16 token table, idle unload, low-priority threads, batch caps; spike S-2 |
| N-06 | Medium | Eventual consistency: a just-saved memory is not yet in vector or graph results | Lexical at ack; stage-aware retrieval; `meta.pending`; `wait_until` for tests; S7 |
| N-07 | Medium | Activation feedback loops (rich get richer) | Only real use strengthens; bounded factors; S8 |
| N-08 | Medium | Emotion labels read as feelings (anthropomorphism) | Labels derived from evidence; primer and UI wording; no mood state |
| N-09 | Medium | Authoritative documents as a rule-injection path | Only host or principal assert authority; verbatim quote of hash-verified text; `propose` by default |
| N-10 | Medium | No shared memory duplicates projection work across agents | Accepted by decision; projection jobs are batched per agent and cost is measured |
| N-11 | Medium | Person data copied into many agent stores widens erasure scope | `identity_index`, `forget --person` across stores, personal sensitivity, retention over salience |
| N-12 | Medium | gRPC exposes memory to the network | Off by default; TLS only; scoped, expiring, hashed tokens; mTLS |
| N-13 | Medium | Postgres schema-per-agent catalog growth | Threshold, `shared` layout, online migration, spike S-PG |
| N-14 | Medium | The writer lane serializes all instances of a busy agent | Group commit targets (≥ 2,000 acks/s per agent), per-session rate limits, bench |
| N-15 | Low | AMP-JSON deviates from the standard proto3 JSON mapping | Documented profile; golden tests |
| N-16 | Low | The offline spool is a write path for any same-user process | Same trust as the local CLI; ownership, mode and symlink checks; validation |
| N-17 | Low | Model licence and provenance | Apache-2.0 model; `NOTICE` and licence shipped; licence id in the manifest |

First-round findings stay resolved as recorded, with two changes of resolution: F-18 (fuzzy entity
matching) now uses a trigram index instead of a custom MinHash table (AM-ADR-29), and F-23 (where
the code lives) is closed by the separate repository (Q1). F-11 (no detached auto-spawn) is
reaffirmed by AM-ADR-17.

### Document changes

| File | Change |
| --- | --- |
| [agent-memory-model.md](agent-memory-model.md) | New: layers, records, appraisal and salience, consolidation, forgetting, retrieval, identity, human-to-agent translation, references |
| [agent-memory-server-and-cli.md](agent-memory-server-and-cli.md) | New: binaries, transports and framing, authentication, lifecycle, offline spool, embedding model, budgets |
| [agent-memory-ui-v2.md](agent-memory-ui-v2.md) | New: v2 vision and v1 exposures |
| [agent-memory-architecture.md](agent-memory-architecture.md) | Rewritten around agents, two binaries, the pipeline; tenancy and privacy; budgets per agent |
| [agent-memory-interfaces.md](agent-memory-interfaces.md) | Rewritten: protobuf IDL, AMP-JSON, operations including `about`, `relations`, `capture`, `rule apply`, sources; event stream; Agentic Org integration |
| [agent-memory-storage.md](agent-memory-storage.md) | Rewritten: per-agent stores, the graph, sources, DDL, Postgres layouts, hot queries and indexes, caches, lifecycle |
| [agent-memory-recall.md](agent-memory-recall.md) | Rewritten: resolution, spreading activation, ranking factors, worked example, `about`, `relations` |
| [agent-memory-ingestion.md](agent-memory-ingestion.md) | Rewritten: live write path, capture, jobs, stage processors, extraction, reflection, document projections |
| [agent-memory-evaluation.md](agent-memory-evaluation.md) | Suites S6-S11, fleet and scale benchmarks |
| [agent-memory-implementation-plan.md](agent-memory-implementation-plan.md) | Phases re-cut; MVP = P0 + P1 (superseded in round 3: P0 + P1a + P1b, R3-06); spikes; Agentic Org increment |
| [REQ-01](requirements/req-01-agent-memory.md) | Amended with RC-17 to RC-31; decided status |
| Superseded designs | Banks and views, JSON lines transports, optional embeddings, `serve --stdio` per office and the interim commons draft are removed from every spec; they survive only in this ledger's history |

## History: first-round review

The first review (2026-12-02, round 1), kept as written except for heading levels, the repository
named for the cited commits, and links (targets and their section-number labels) that now point to
where each topic lives. Its decisions are
superseded where the [decision index](#decision-index-am-adr) says so.

Reviewer role: principal architect. Inputs: REQ-01 (commit `794c28c12`), the master specification
and parts 00-06 as imported from Google Docs in commit `5eafcbd54` (`docs: add agent-memory tech
specs`), both in the **vgmello/agentic-org** repository (not this one), and the host
repository's conventions (`AGENTS.md`, `.agents/rules/architecture-and-layout.md`,
`.agents/rules/rust-security-and-modularity.md`, `docs/architecture/feature-ports.md`, `org-command`,
`org-redact`, `org-session-instructions`, `org-store`, `org-host-sqlite`).

Output: this ledger, an amended [REQ-01](requirements/req-01-agent-memory.md),
and a smaller revised doc set ([README](README.md)). The earlier documents are removed from the tree;
they remain in the git history of vgmello/agentic-org at `5eafcbd54`.

### 1. Verdict

The earlier design has strong ideas worth keeping: bi-temporal validity, authority tiers with
provenance, transitive rule checks with path traces, staging until verified, discounted utility,
upgrade quarantine, a single-file local default and deterministic tests. It was not implementable as
written: it mixed an agent runtime into the memory service, let callers assert their own trust,
claimed performance and benchmark numbers that cannot hold, had no integration contract or storage
abstraction, and presented code as complete that contradicts the schema and itself. The revision
keeps the ideas, defines the contracts, removes or defers what does not serve the owner's priorities
(stable, scalable, local, efficient, lightweight, easy for agents), and turns claims into measured
gates.

### 2. Severity scale

- **Critical**: would make the system unsafe or unbuildable as specified.
- **High**: would cause wrong results, data exposure or a failed integration.
- **Medium**: would cause poor performance, poor usability or significant rework.
- **Low**: clarity and hygiene.

### 3. Findings

Locations refer to the earlier files: REQ = requirements (commit `794c28c12`), M = master and
P00-P06 = parts 00-06 (commit `5eafcbd54`); both commits are in vgmello/agentic-org.

| Id | Sev | Location | Issue | Resolution |
| --- | --- | --- | --- | --- |
| F-01 | Critical | REQ §1 Subsystems 1-2, §User Experience; M §1.2; P01 §2; P03 §2 | Scope: the "memory kernel" includes an agent runtime (orchestrator, Zone 1/2 prompt assembly, KV-cache management, tool-output pruning, `tokio::spawn` delegate pool). A plugin cannot control the prompts or caches of Claude Code or Codex, which are Agentic Org's managed runtimes, and Agentic Org already assembles prompts in static-to-volatile order (`org-session-instructions`). | Memory service only. `context` returns a pinned block with an `etag` for hosts' stable prefixes; delegate pool removed; pruner and blob store deferred to an optional context kit. [Architecture §1.2](agent-memory-architecture.md#12-non-goals), RC-1 |
| F-02 | Critical | REQ §5 `retain --trust-ring <0..3>`; P04 `cli.rs` `Retain.trust_ring`; P05 `enqueue_episode_persistent` | Trust is self-asserted: any caller can claim "authenticated human principal" and create or revoke Tier 0 invariants. | Trust from the transport: host mode trusts the host-asserted caller on a private channel; local mode treats CLI callers as `agent`, principal-only ops need terminal confirmation; per-message source trust in episodes. [Interfaces §4](agent-memory-interfaces.md#4-roles-agents-and-trust), RC-2 |
| F-03 | Critical | P04 `apply_retain_payload_safely` step 3 | Ontology links are inserted at `authority_tier = 3` regardless of the input ring, so untrusted external content writes fact-level structural edges that can drive hard blocks (or hide conflicts). | Structural edges carry evidence trust; paths through external edges yield `warn`, never `block`. [Recall §7](agent-memory-recall.md#7-conflict-check) |
| F-04 | High | REQ §1 S4; M §1.2; P01 §3; P05 §4, RT-02 | Embedding spaces conflated: BGE-small (384) and Nomic v1.5 truncated to 384 are treated as interchangeable because the dimensions match; no model identity, no task prefixes (Nomic requires them), no re-embedding plan; the "norm ≈ 0.7071" claim assumes uniform energy, which Matryoshka models do not have. | `embedding_spaces` with model, weights hash, dims, pooling, prefixes, truncation; vectors never compared across spaces; atomic re-embed migration. [Storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1), [ingestion §12](agent-memory-ingestion.md#12-maintenance-and-sleep-cycles) |
| F-05 | High | REQ §6 KPIs; M §1.1; P00 §1 table; P01 §1; P06 §2 | Unrealistic claims: "8-15 ms p95 at 100k+ nodes, exact SIMD scan, Recall = 1.0" (500k × 384 f32 vectors is 768 MB scanned per query; query embedding alone costs 5-30 ms; a CLI cold start loads the model); "sub-2 ms gate"; "70-90 % token reduction", "85-95 % KV hit rate" (properties of a harness, not of memory); "95 %+ on LongMemEval-M and BEAM" (above published results; those datasets have no edge-level ground truth). | Per-op budgets by scale and mode, measured at phase exits; external datasets tracked, not gated. [Architecture §8](agent-memory-architecture.md#8-performance-budgets), [evaluation §1](agent-memory-evaluation.md#1-policy), RC-5 |
| F-06 | High | P03 (title "complete unabridged"), P04, P05 code | The code is neither complete nor consistent: types defined twice across files (`AuthorityTier`, `MemoryLifecycleState`), `assimilate_into_centroid` imported from a module that does not define it, the P03 bootstrap schema omits the vector, episode, working-memory and blob tables that M and the other parts use, `compute_sha256_hex` keeps 8 bytes (64 bits) while columns and the CLI say SHA-256, provenance stamped with `WHERE created_at_ms = now_ms` (tags unrelated rows), `working-memory append` not implemented (fold replaces), `String` errors, `expect` on open, PID leases. | Replaced by trait and module specifications and a test plan; no pretend-complete code. [Implementation plan](agent-memory-implementation-plan.md) |
| F-07 | High | M §3; P00 §2; P03 bootstrap | FTS sync triggers delete with `WHERE edge_id = old.id` on an `UNINDEXED` column: a full FTS scan on every update, O(n) writes at scale. | Contentless FTS5 keyed by the item rowid with `contentless_delete` (fallback: external content). [Storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1) |
| F-08 | High | P00 §3C; P02 closer 2; P03 canary 3; P04 invalidation | Temporal model contradicts itself: supersession sets both `invalid_at_ms` (world time) and `expired_at_ms` (transaction time); expired rows are purged from FTS and vector indexes, yet closer 2 and "point-in-time recovery" rely on lexical search of exactly those rows. | Supersede vs retract defined separately; FTS covers history, vectors current only; as-of supported by lexical, graph and structured queries. [Architecture §2.1](agent-memory-architecture.md#21-status-stage-tier-and-time) |
| F-09 | High | P00 §3B; P03 `check_transitive_sovereign_conflicts`; P04 `resolve_or_upsert_node` | Isolation and scale: the conflict CTE joins nodes by `lower(name)` with no bank filter (every bank in the file, no usable index), P03 hard-codes `'global_org'`, alias lookups reach `global_org` from any bank; all tenants share one file separated by a column. | Store per tenant; every read takes a `BankSet`; indexed `name_key` per bank; view-scoped resolution; grants in one dispatcher. [Storage §5](agent-memory-storage.md#5-storage-port), [architecture §10](agent-memory-architecture.md#10-tenancy-one-store-per-agent) |
| F-10 | High | P05 §2-5; REQ §3 Subsystem 3 | Secrets and privacy: raw transcripts and tool outputs stored verbatim; no redaction, retention or hard delete; queued and dead-lettered transcripts re-injected unbounded into every prompt (`format_persistent_in_flight_xml` selects status 4). | Redaction choke-point before persistence; episode retention; `forget`; no transcript injection; dead letters never surfaced. [Ingestion §2-4](agent-memory-ingestion.md#2-redaction-choke-point), RC-6 |
| F-11 | High | P04 §4; P05 §6 | No integration contract: CLI enums without envelope, errors, versioning or schema; the daemon socket has no authentication; the CLI "spawns a detached background process". | AMP contract, error model, versioning, transports, socket peer-uid check, no background spawning; Agentic Org port and adapter. [Interfaces](agent-memory-interfaces.md) |
| F-12 | High | all SQL | Storage hard-wired to SQLite (recursive CTE, `vec0`, FTS5 and four-way RRF in one statement): Postgres or a test backend means a rewrite. | Storage port with primitives; fusion, graph walk and policy in the core; three backends; capability matrix. [Storage](agent-memory-storage.md), RC-9 |
| F-13 | Medium | P05 §5 | Leases keyed by PID (not unique across hosts or containers, reused), fixed 60 s lease shorter than local-model extraction of long episodes, no heartbeat, non-idempotent apply; the RT-04 ledger claims an atomic `UPDATE ... RETURNING` the code does not use. | Random lease tokens, renew, idempotent lease-guarded apply, backoff, dead letter. [Ingestion §5](agent-memory-ingestion.md#5-job-queue-and-leases) |
| F-14 | Medium | REQ §3.9; P00 §4; P03 `bandit_2pc.rs` | Utility: no definition of who supplies the attribution `a_m`; `n_eff = (α + β) − 3` is not an observation count once discounting applies; "Tier 2/3" vs `authority_tier <= 2` naming invites errors; hard eviction on three noisy losses. | Exposure logging and explicit feedback define credit; `u_obs` counter; preferences and heuristics only; soft, reversible eviction; calibration in P3. [Recall §11](agent-memory-recall.md#11-utility-model) |
| F-15 | Medium | REQ §3.4, §3.8; everywhere | Inverted double numbering (Tier 0 = `authority_tier` 4, Tier 3 = 1) plus ring numbers: error-prone for implementers and opaque to agents. | Named enums on the wire (`rule \| fact \| preference \| heuristic`, `principal \| system \| agent \| external`); integers only inside storage. RC-3 |
| F-16 | Medium | P00 §3B; P03 canary 1 | The conflict check returns "no conflicts" for unknown entities (false assurance); traversal fan-out unbounded; name joins explode. | `unresolved` list and `unknown` verdict; caps on depth, fan-out and visits; proposed edges for unseen libraries. [Recall §7](agent-memory-recall.md#7-conflict-check) |
| F-17 | Medium | REQ §4; P02 §3 closers 1-2 | Count, list and timeline handling depends on English keyword intent routing (`how many`, `list all`), brittle and language-specific. | Structured `list` with `count`, `timeline`, `around`, `as_of`; agents call it directly. [Recall §13](agent-memory-recall.md#13-time-and-structured-queries), RC-7 |
| F-18 | Medium | P04 resolve; P02 closer 3 | Entity resolution scans every node of a kind per new entity computing 64 blake3 hashes per trigram; merges rewrite edges in place, destroying history and audit. | MinHash LSH buckets (indexed, bounded); merges via `merged_into` and a `MERGED_INTO` item. [Ingestion §11](agent-memory-ingestion.md#11-entity-resolution) |
| F-19 | Medium | P04 §3 | Day-0 manifest scanner is a line parser: misses `[dependencies.x]` tables, inline tables, target-specific and workspace dependencies; adds `REQUIRES_RUNTIME Rust_Runtime` to every crate; reads workspace files without path safety. | Real TOML/JSON parsers, bounded walks, path validator, idempotent supersession. [Ingestion §15](agent-memory-ingestion.md#15-manifest-indexer-day-0) |
| F-20 | Medium | P01 §3; P03 `Cargo.toml` | `fastembed` downloads models on first use and `ort` downloads binaries at build time: violates "zero external services" and the host's pinned-tools, no-downloads policy. Dependency versions unpinned (`"0.1"`, `"4.2"`), `tokio` `full`, edition 2024 vs the host's 2021. | Explicit hash-verified `model install`; candle default adapter, onnx optional; exact pins; no async runtime in the core. [Architecture §11](agent-memory-architecture.md#11-lightweight-and-local) |
| F-21 | Medium | REQ §2; P05 §3 | Working memory: `append` missing; fold replaces content; budget arithmetic mixes staged and committed per section; semantics assume the engine owns the prompt. | `note.*` with defined set, append, commit, clear and budgets; `context` `etag` and deltas. [Interfaces §8.10](agent-memory-interfaces.md#810-notes-and-watchpoints) |
| F-22 | Medium | P02 closer 4 | Watchpoints use SQL `GLOB` (not `**` globs), look only at project and global banks, and leave fulfilment semantics unclear. | Core glob matcher, view banks, explicit `watch.done`. [Recall §14](agent-memory-recall.md#14-watchpoints-and-anchors) |
| F-23 | Medium | P01 §3; P03 | Host architecture fit: placing this code in the Agentic Org workspace as specified would add a fifth binary and SQL outside the sanctioned crates, and pull rusqlite, sqlite-vec and model runtimes into the host's dependency graph; a library link would also tie both projects to one `libsqlite3-sys` (`links = "sqlite3"`). | Separate repository (or excluded nested workspace); out-of-process integration; adapter depends on `agent-memory-proto` only. [Implementation plan §1](agent-memory-implementation-plan.md#1-where-the-code-lives), ADR-03, ADR-11 |
| F-24 | Medium | REQ §3.4-5, §User Experience | "Unconditionally overrides LLM parametric knowledge" and "never silently overridden" are promises a memory store cannot keep. | Guarantee delivery (rules never dropped) and deterministic checks a host can gate on; SIR = 1.0 as a test. [Recall §8](agent-memory-recall.md#8-rules-delivery), RC-4 |
| F-25 | Medium | P03 framer `try_pack_line` for Tier 0 | Tier 0 invariants are packed under the same token budget and dropped when it runs out, contradicting "never forgotten"; all invariants pinned at token 0 with no cap. | Rules never dropped; write-time always-rule budget; `always` vs `on_match` scope. [Recall §8](agent-memory-recall.md#8-rules-delivery) |
| F-26 | Medium | P00 §3A; P05 vec cleanup | Vector KNN applies `k = 40` before the validity filter; cleanup triggers fire only on row updates, so items that expire by the clock stay in the index; `bank_id IN (...)` on a sqlite-vec partition key is not established. | Current-only vector index, removal on supersede and retire, hourly purge, post-KNN filtering with oversampling, one KNN per bank. [Storage §7.4](agent-memory-storage.md#74-ddl-store-schema-version-1) |
| F-27 | Medium | P05 §1, P06 §1 | Self-certifying "red-team ledgers" mark findings resolved that remain open (RT-04). | This review is the single findings ledger; acceptance tests close findings, not prose. |
| F-28 | Low | P00 §3C(3) | Rollback query aborts every staged edge in the bank older than 30 minutes, across trajectories; 30 minutes is shorter than many agent tasks. | Per-trajectory inactivity TTL, default 24 h. [Ingestion §13](agent-memory-ingestion.md#13-trajectories-staging) |
| F-29 | Low | P03 `FastCodeTokenEstimator` | Unvalidated token estimator used for hard budgets. | Conservative estimator with a measured error band; real tokenizer in the bench only. [Recall §10](agent-memory-recall.md#10-rendering-and-budget) |
| F-30 | Low | P01 §3; P00 title | Unverified dependencies (`grit-core`, `nacre-core`), product name drift ("Agentic Memory OS", `agentic-memory-os`), "Merkle" for per-file hashes. | One name (`agent-memory`); no unverified crates; "content-hash anchor". |
| F-31 | Low | all files | Google Docs export artefacts (`1\.`, `\+`, broken LaTeX escapes, merged formula lines such as `a_m * ybeta_m(t)`), DDL duplicated in three files with drift. | One DDL in the storage spec; clean Markdown. |
| F-32 | Low | REQ §1 S5, §5 `inspect-blob` | `cold_tool_blobs` keyed by a truncated hash and capped at 120 lines per call belongs to a harness context manager. | Deferred to the context kit (P4). |

### 4. Requirement change proposals

Applied to [REQ-01](requirements/req-01-agent-memory.md) with `[RC-n]`
markers; the owner may reject any of them.

| Id | Requirement as written | Proposed | Reason |
| --- | --- | --- | --- |
| RC-1 | Five subsystems incl. orchestrator, context firewall, delegate pool | Memory service only; context kit optional and deferred; delegate pool removed | F-01 |
| RC-2 | `--trust-ring` chosen by the caller | Trust derived from the transport and per-message sources | F-02 |
| RC-3 | Ring 2 (agents) capped at Tier 2/3; inverted tier numbers | Authority and trust independent; agents may write facts with `agent` trust; trust gates supersession and ranking; only principals write rules; named enums | Agent-learned facts are the bulk of useful memory; F-15 |
| RC-4 | Tier 0 "unconditionally overrides" model knowledge | Delivery guarantee + deterministic `check` + host gate | F-24 |
| RC-5 | KPIs: sub-15 ms at 100k+, 70-90 % token cut, 85-95 % KV hits, 95 %+ benchmarks | Measured budgets per op and scale; benchmarks tracked | F-05 |
| RC-6 | In-flight ring buffer injected as `<in_flight_unindexed_turns>` | Durable episodes searchable immediately; no transcript injection | F-10 |
| RC-7 | Query-side closers via intent classification and two-pass anchors | Structured `list` (count, timeline, around, as-of); vector-seeded graph expansion and entity consolidation kept | F-17 |
| RC-8 | Bundled local ONNX embeddings required; 384-dim models interchangeable | Embeddings optional; lexical + graph default; embedding-space identity; explicit model install | F-04, F-20 |
| RC-9 | Single-file SQLite only | Storage port; SQLite default, memory for tests, Postgres + pgvector optional | Owner request; F-12 |
| RC-10 | CLI surface (`daemon`, `bench`, `inspect-blob`, `bootstrap-manifest`, `working-memory`) | AMP catalogue (`serve`, `note`, `ingest.manifests`); bench is a separate binary; `inspect-blob` deferred | F-11 |
| RC-11 | Global integer `creator_model_gen` | Per-bank epochs with labels and stack-scoped bumps | Vendor-neutral |
| RC-12 | Fixed four-level scope chain with automatic CoW promotion | Banks and views; explicit, approved promotion (P4) | Isolation; Agentic Org has teams and roles |
| RC-13 | 30-minute 2PC timeout | Per-trajectory inactivity TTL, default 24 h | F-28 |
| RC-14 | Extracted Tier 0 rules from conversation | Extraction proposes rules from principal messages; a principal confirms | False rules block work; injection |
| RC-15 | Eight canaries as specified | Canaries re-specified as suites S1-S5 plus interface, queue and notes tests | [Evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites) |
| RC-16 | Facts grouped into online MemScene centroid clusters with scene-level UCB | Deferred until evaluation shows a gain; utility exploration uses bank-level counts | Complexity without measured benefit |

### 5. Decisions (ADR style)

**AM-ADR-01 Scope: memory service, not agent runtime.** *Context*: F-01. *Decision*: agent-memory
stores, retrieves, checks and maintains memory; hosts own prompts and caches. *Alternatives*: keep
the orchestrator (cannot work with external runtimes). *Consequences*: smaller system; a context kit
can be built later on top of the contract.

**AM-ADR-02 Canonical contract = AMP operations with JSON Schemas; transports wrap it.** *Context*:
the owner asked whether the surface is the CLI, JSON-in/JSON-out, a daemon, a library or MCP.
*Decision*: one catalogue in `agent-memory-proto` generates schemas, CLI grammar, help and MCP
tools; transports: library, CLI one-shot, stdio JSON lines, Unix socket, MCP. Envelope and exit codes
identical to `agent-os`. *Alternatives*: CLI as contract (poor for nested input and compatibility),
library only (couples SQLite versions and crash domains), daemon only (setup burden), MCP only (token
cost, no host-asserted caller). *Consequences*: one dispatcher choke-point; contract tests generated
from one source.

**AM-ADR-03 Agentic Org integrates out of process over `serve --stdio` through a consumer-owned
port.** *Context*: standalone requirement, host rules (consumer-owned adapters, SQL boundaries, thin
binaries), `links = "sqlite3"`. *Decision*: `MemoryPort` in `org-office`, adapter crate depending only
on `agent-memory-proto`, child supervised by `org-supervise`, null adapter fails closed.
*Alternatives*: link the engine (version lock, crash domain, dependency weight), HTTP service (no
need locally). *Consequences*: ~0.1-0.5 ms per call; independent releases; one more process per
office.

**AM-ADR-04 Storage port with primitives; fusion and graph walks in the core.** *Context*: owner
wants swappable backends. *Decision*: `Backend`/`ReadTxn`/`WriteTxn` object-safe traits with
`BankSet`-scoped reads and candidate generators; SQLite default, memory reference, Postgres optional.
*Alternatives*: push whole queries into each backend (divergent semantics), ORM (weight). *Consequences*:
consistent answers across backends; a few more round trips (all indexed).

**AM-ADR-05 Trust from the caller; authority and trust independent; named enums.** *Context*:
F-02, F-03, F-15. *Decision*: as in [architecture §2.2](agent-memory-architecture.md#22-trust-and-authority).
*Consequences*: local mode is honest about being advisory; hosted mode gives real isolation.

**AM-ADR-06 Bi-temporal semantics: supersede vs retract.** *Context*: F-08. *Decision*: world time
(`valid_from`, `valid_to`) and transaction time (`recorded_at`, `retired_at`) kept separate;
supersession keeps history. *Consequences*: history queries work; vector index covers current only.

**AM-ADR-07 Embeddings optional, identified by space, installed explicitly.** *Context*: F-04,
F-20, "zero external services". *Decision*: default mode lexical + graph; candle adapter in the
default build; `model install` with hash verification; atomic re-embed. *Consequences*: works with
no model; vector quality when a model is installed; binary budget to confirm in P2.

**AM-ADR-08 Extraction outside the engine, through claim and submit.** *Context*: LLM calls must not
sit in write transactions; hosts want their own providers and budgets. *Decision*: workers are
clients (`extract.claim`, `extract.submit`); the validator is the only path to rows; rules are only
proposed. *Consequences*: no HTTP client or keys required in the engine; Agentic Org reuses its
runtimes; extraction is testable with recorded outputs.

**AM-ADR-09 No async runtime in the core; one writer thread per process; database locks across
processes.** *Context*: lightweight; SQLite single-writer. *Decision*: threads; short write
transactions; `busy` with retry hints; Postgres for multi-host. *Consequences*: small binary,
simple reasoning; async hosts call the library from a blocking pool.

**AM-ADR-10 Episodes are durable and searchable on commit (no ring buffer).** *Context*: F-10,
RC-6. *Decision*: episode messages indexed in the `retain` transaction. *Consequences*: read-after-write
across processes for free; no unbounded transcript injection.

**AM-ADR-11 Separate repository (recommended).** *Context*: F-23. *Decision*: own repo and
workspace; interim option is an excluded nested workspace. *Consequences*: Agentic Org rules apply
to the adapter side only; agent-memory adopts equivalent rules by copy.

**AM-ADR-12 Structured queries over intent routing.** *Context*: F-17. *Decision*: `list` with
`count`, `timeline`, `around`, `as_of`. *Consequences*: deterministic, language-neutral; agents
need one more call for relative-time questions (documented recipe).

### 6. Open questions for the owner

| # | Question | Recommendation |
| --- | --- | --- |
| Q1 | Repository placement and licence (separate repo vs nested workspace; FSL-1.1-ALv2 like Agentic Org, or a permissive licence for standalone adoption) | Separate repo; licence is a business call |
| Q2 | Ship `agent-memory` in Agentic Org release packages (a fifth executable next to the four in the architecture rules)? | Yes, as an optional plugin binary located by config; requires recording the decision under doc-7 |
| Q3 | Accept RC-3 (agents write facts with `agent` trust) | Accept |
| Q4 | Accept RC-14 (extracted rules need a person's confirmation) and `rules.auto_confirm_from_principal = false` | Accept |
| Q5 | Default build includes candle (bigger binary) or lexical-only default with `embed-http` | Candle in default, re-decide with P2 measurements |
| Q6 | Store location, backup and multi-office replication in Agentic Org (office durable dir; covered by `org-backup`? replicated in milestone three?) | Office durable dir; include in backups; no replication in v1 (export/import between offices) |
| Q7 | `memory.required` default for managed sessions | `false` while dogfooding, `true` once stable |
| Q8 | Which provider, model and budget category the office uses for extraction | A small, cheap model; its own budget line |
| Q9 | Relationship between Agentic Org processes and standards (standing instructions) and memory rules | Keep separate in v1: processes are curated documents, rules are atomic constraints; revisit after dogfooding |
| Q10 | Retention defaults and privacy (people's messages in memory; erasure requests) | 90-day episode retention; `forget` by person; legal review before external customers |
| Q11 | Postgres priority (P3 vs P4) | P4 unless a shared deployment is scheduled |
| Q12 | External benchmark use (licences, publishing results) | Run internally first; publish after baselines |

### 7. Disposition of the earlier documents

| Earlier document | Kept | Moved to | Dropped or deferred |
| --- | --- | --- | --- |
| Master specification | Concepts, primitives, taxonomy | [architecture](agent-memory-architecture.md) | Orchestrator, delegate pool, KPI claims |
| 00 SQL schema, RRF and prompts | Bi-temporal fields, RRF idea, bandit math, prompts | [storage](agent-memory-storage.md), [recall](agent-memory-recall.md), [ingestion](agent-memory-ingestion.md) | Single-statement four-way RRF, scene tables, architecture comparison table |
| 01 System architecture and topology | Scopes (as banks and views), trust table, Day-0 idea | [architecture](agent-memory-architecture.md), [ingestion §15](agent-memory-ingestion.md#15-manifest-indexer-day-0) | Ring buffer, crate matrix with unverified crates |
| 02 JSON schemas and query closers | Extraction and audit schemas (revised), closers 3-4 (revised) | [ingestion §7](agent-memory-ingestion.md#7-extraction), [recall §3, §13](agent-memory-recall.md) | Keyword intent routing, two-pass anchor SQL |
| 03 "Complete" Rust implementation | Type names, framer ordering, bandit transitions as test cases | [implementation plan](agent-memory-implementation-plan.md), [evaluation §4](agent-memory-evaluation.md#4-deterministic-quality-suites) | All code listings |
| 04 CLI, validator, day-0 indexer | Validator intent, MinHash idea, CLI verbs | [interfaces](agent-memory-interfaces.md), [ingestion §10-11](agent-memory-ingestion.md#10-validator-the-write-choke-point-for-model-output) | Code listings, line-based manifest parser |
| 05 Storage extensions and daemon IPC | Episode queue, notes delta protocol, lease recovery | [ingestion §4-5](agent-memory-ingestion.md#4-capture-and-episodes), [interfaces §8.10](agent-memory-interfaces.md#810-notes-and-watchpoints), [server and CLI §4](agent-memory-server-and-cli.md#4-transports) | Cold blobs (deferred), detached auto-spawn, PID leases |
| 06 Benchmark harness | Metric definitions, virtual clock, trace idea | [evaluation](agent-memory-evaluation.md) | Absolute benchmark gates, edge-id ground truth |
