# One agent over years of use

`agent-memory-bench years` follows one invented agent for three years and asks at six ages: does memory still answer rightly, and what does it cost now?
It runs on `main` without a paid service, and no model judges the answers. This page says what it tests, how to run it, and has the first numbers of `main`.

## Result

**Age itself does little harm: what was told in the first month and is still true is found about as well after three years as after one month, and a Recall takes no longer. Change does the harm:
replaced facts stay in memory as if they were still true.** Main of 29 December 2026, seed 1. The three years were lived with 32a4971, and the questions asked with 62d78e2:

| | 1 month | 1 year | 3 years |
| --- | ---: | ---: | ---: |
| Right answers to what memory was told | 65 of 68 (96 %) | 176 of 279 (63 %) | 176 of 370 (**48 %**) |
| The right value, but an outdated one beside it | 0 | 79 (28 %) | 158 (**43 %**) |
| Neither: only something wrong or beside the point, or nothing | 3 (4 %) | 24 (9 %) | 36 (10 %) |
| Told in the first month and still true, right | 59 of 60 | 57 of 60 | **58 of 60** |
| Changed facts whose old value still counts as current | – | 82 of 114 | **214 of 264** |
| Questions that nobody ever answered, with memories all the same | 24 of 60 | 25 of 60 | **24 of 60** |
| Deleted for good, but still in an excerpt of a conversation | 1 of 1 | 8 of 8 | **8 of 8** |
| Recall, ms p50 / p95 | 70 / 127 | 52 / 77 | **57 / 93** |
| Processor time of a working day, s | 18.5 | 18.1 | **16.6** |
| Memory of the process, while asked / while it learns, MiB | 431 / 1,064 | 437 / 1,056 | **443 / 1,082** |
| Disk, MiB | 2.9 | 13.6 | **33.9** |

(4 shared vCPUs, Xeon with AVX-512, nothing else running. The differences in time between the ages are noise of the machine. Each age asks up to 60 questions of a kind,
and not all of them are the same at each age.)

What stands out:

1. **Changes are the weak side.** Of the changes told in the same sentence with another value, 77 of 82 leave the old value current, and 129 of 174 told in other words. So facts that changed are answered cleanly
   in 34 of 120 cases, those that went back to an earlier value in 4 of 56, and replaced instructions in 3 of 14. The total falls with age mostly because more of what is asked has changed by then.
   In 66 of the 158 mixed answers Recall says `answerable`, and in 92 `conflict` or `ambiguous`, so an agent is at least warned there.
   Since then [the later of two facts wins](v2.2-facts-that-change-again.md) if both models agree: after one year 73 of 114 changed facts keep the old value, 82 before. It is 49 with the [new comparison](v2.2-wrong-links.md#over-a-year-of-use), 51 on `main` at `c3bb49c`, and 47 there with the curator's new adapter. With the [comparison that knows rules](v2.2-wrong-links.md#a-new-rule-and-the-old-one) it is 46, and 50 without it on the same `main`, and 210 pairs count as a conflict instead of 296.
2. **The past suffers from the same:** "how was it in March?" is right in 33 of 60 cases. 16 answers mix in another value than that of March, 3 have only another one, and 8 don't find it although memory was told.
   Since [an earlier date is searched by meaning, too](v2.2-questions-about-the-past.md), the same stores give 36 of 60, and a new life 44 (39 without it).
3. **Four in ten questions without an answer get memories**, at every age, and nearly always the status `answerable`. The memories tell something else about the same person or thing, or the same of another one.
4. **Deleting removes the memory, not the conversation** it was told in: Recall with excerpts still shows the secret. Since [a permanent delete covers
   the conversation too](v2.2-really-forget.md) none of the 8 shows after a year, neither in a memory nor in an excerpt (first year lived again, nothing else worse).
5. **The store loses next to nothing:** of 590 plain facts and instructions that are true, 2 were never learned and none was closed wrongly. Recall still found nothing for 14 of 370 questions.
6. **Recall, saving and learning cost the same at every age, and most of a day is loading.** Loading the curator takes 5 to 6 s of processor time, for each of two conversations a day, against 1.4 s for learning from a short one: about 60 % of the day.
   Since then [loading takes a third of that](v2.2-running-cost.md#the-model-that-learns-loads-for-a-third-of-the-price), and a working day a little over half.
   Upkeep in the background grows from 0.4 to 1.8 s a day, and the disk to 34 MiB.
7. **Clutter grows:** 552 current memories repeat another one, and 1,652 pairs are marked as a conflict, for 590 known facts.

Asking the same stores with both builds gave the same outcome and status for all 1,762 questions. So did b4534b5, a later change in Recall, for the 430 after three years. Times vary more: that
run took 76 ms at p50 and 140 at p95 on the same shared machine. Compare times only between runs made one after the other.

## What happens in the three years

A script decides from a seed what is true and when. Only then it writes the sentences that tell it, so every question has an answer that is known beforehand.
Everything is invented: 40 people, 24 projects, 20 servers, 24 customers and one person who gives instructions.

- **A working day** has 2 conversations (one in eight is a long agent turn with tool output), 4 notes on the day's work and about 2 facts that the agent saves itself. Each
  conversation starts with a Recall. Half of all facts come through conversations and have to be learned from them.
- **Facts change** never, or about once a year, every four months or every six weeks. They change in the same sentence with another value ("Ines lives in Cork"), or in
  other words ("Ines moved from Graz to Cork"). Some go back to an earlier value, some end without a new one, and what stays true is told again now and then.
- **Instructions** replace each other, some with "This replaces what I said before", some without a hint.
- **Some things hold for a while**, until a date that is said. **Two people disagree**, and for half of these facts it is settled later. **People speak of themselves** as "I", with their name as the author of the message.
- **Threads:** 173 are opened and 148 of them used. They branch off the main conversation, start with a copy of its last talk and share its memory.
- **Secrets** are told, and two weeks later the agent looks them up and has them deleted for good (`forget --purge`).
- **Time** is a clock of its own, on which the server's scheduled work runs as on a real one: fading, clean-up, consolidation. Three years pass in about an hour.

The set-up is profile B of the [deployment guide](../deployment-guide.md): `verify_on_read = true` with `verifier-v5-multilingual` and `verifier-deep-v1`, and `curator-0.5b-v3-q8` learning from conversations.

## How answers are judged

Memory keeps sentences word for word, so each memory that comes back says a current value, an outdated one or neither.

| Outcome | Meaning |
| --- | --- |
| right | The current value and no outdated one. If a fact has ended, nothing is right too. If two people disagree, both values |
| the right value and an outdated one | Both come back as current memories. Each has its date, so a careful agent can still pick the newer one |
| only an outdated or disputed value | The agent would answer wrongly |
| something without the answer | Memories, but none of them answers |
| nothing, although it was told | Memory says it doesn't know |

An excerpt of a conversation is dated as something said back then. It counts when no memory has the answer, and an old one beside the right memory is no mistake.
A sentence with "I" answers only if the reply also tells who said it, by name or as the author of the excerpt.

Questions are asked by a fresh process on a copy of the store, so asking changes nothing in the life that goes on. Each group has at most 60 questions, and the same ones at every age as long as they still belong to it.

## Run it

```sh
export AGENT_MEMORY_MODEL_DIR=… AGENT_MEMORY_VERIFIER_DIR=… AGENT_MEMORY_DEEP_VERIFIER_DIR=… AGENT_MEMORY_CURATOR_DIR=…
cargo build --locked --release -p agent-memory-bench
target/release/agent-memory-bench years --out <dir>                 # three years
target/release/agent-memory-bench years --out <dir> --ages 30,182   # half a year
target/release/agent-memory-bench years --out <dir> --ask-again     # only the questions, on the stores of an earlier run
```

It writes `years.json` with every question and its outcome, and `years.md` with the tables below. `SHOW=1` prints every wrong answer with what had been told and what came back.

- **A change in Recall** needs only `--ask-again` on kept stores: 6 minutes for all six ages.
- **A change in learning or saving** needs a new life. What the curator read is kept in `read.jsonl`. With a copy of that file (`--read <file>`) the first year takes 7 minutes instead of 16, and all three years take about an hour without it (estimated).
  One in 50 kept answers is asked again, and the run stops if the curator now answers differently. Use a new file for a new curator or a new adapter of it.
- **Another life:** `--seed 2`. **More work in the same time:** `--pace 3`.
- Run nothing else while it asks, or the times are wrong. Counts don't depend on the machine.

## Limits

- One seed, English only, and sentences from templates. Real talk is less clear, so expect lower numbers there. Compare versions with it, don't quote it as the accuracy of memory.
- It is open: everybody can read its texts. Use a [blind set](persona/v22-blind-5-results.md) to choose between models.
- People are saved with the hint that they are people (`entity_kinds`), which few agents give. When these numbers were made, memory needed it to tell who "I" is. Since then it
  [remembers who said something](v2.2-who-said-it.md) without it, which these numbers don't show yet.
- The processor time of a working day is worked out from the measured parts. It assumes that the curator is loaded once for each conversation, because a server lets it go after 15 quiet minutes.

## All numbers

| Right answers, in % | 1 month | 3 months | 6 months | 1 year | 2 years | 3 years |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **all that memory was told** | 96 (65 of 68) | 81 (119 of 147) | 69 (137 of 198) | 63 (176 of 279) | 50 (171 of 340) | 48 (176 of 370) |
| told in the first month, still true | 98 (59 of 60) | 100 (60 of 60) | 92 (55 of 60) | 95 (57 of 60) | 93 (56 of 60) | 97 (58 of 60) |
| told in the last month | – | 100 (12 of 12) | 100 (10 of 10) | 100 (16 of 16) | 100 (10 of 10) | 100 (7 of 7) |
| changed once or twice | – | 44 (12 of 27) | 44 (14 of 32) | 39 (22 of 56) | 47 (28 of 60) | 37 (22 of 60) |
| changed three times or more | – | – | 7 (1 of 15) | 16 (4 of 25) | 8 (5 of 59) | 20 (12 of 60) |
| went back to an earlier value | – | 0 (0 of 2) | 25 (1 of 4) | 12 (2 of 16) | 9 (3 of 32) | 7 (4 of 56) |
| ended without a new value | – | 100 (1 of 1) | 0 (0 of 3) | 0 (0 of 3) | 57 (4 of 7) | 0 (0 of 8) |
| instructions that replace each other | 100 (5 of 5) | 71 (5 of 7) | 50 (5 of 10) | 50 (7 of 14) | 21 (3 of 14) | 21 (3 of 14) |
| was different for a while | – | – | – | 100 (5 of 5) | 80 (8 of 10) | 90 (9 of 10) |
| two people disagree | – | – | 100 (2 of 2) | 80 (4 of 5) | 57 (4 of 7) | 70 (7 of 10) |
| two people disagreed until it was settled | – | 100 (1 of 1) | 100 (3 of 3) | 86 (6 of 7) | 78 (7 of 9) | 92 (12 of 13) |
| said by a person of themselves, as "I" | 33 (1 of 3) | 62 (5 of 8) | 58 (7 of 12) | 75 (9 of 12) | 75 (9 of 12) | 75 (9 of 12) |
| how it was at an earlier time | – | 79 (23 of 29) | 83 (39 of 47) | 73 (44 of 60) | 57 (34 of 60) | 55 (33 of 60) |
| never told | 60 (36 of 60) | 58 (35 of 60) | 63 (38 of 60) | 58 (35 of 60) | 58 (35 of 60) | 60 (36 of 60) |

| How it went, questions | 1 month | 3 months | 6 months | 1 year | 2 years | 3 years |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| the right value and an outdated one | 0 of 68 | 19 of 147 | 42 of 198 | 79 of 279 | 136 of 340 | 158 of 370 |
| only an outdated or disputed value | 0 of 68 | 1 of 147 | 1 of 198 | 5 of 279 | 7 of 340 | 11 of 370 |
| something without the answer | 2 of 68 | 3 of 147 | 5 of 198 | 7 of 279 | 9 of 340 | 11 of 370 |
| nothing, although it was told | 1 of 68 | 5 of 147 | 13 of 198 | 12 of 279 | 17 of 340 | 14 of 370 |
| right only thanks to an excerpt of a conversation | 3 of 68 | 7 of 147 | 12 of 198 | 12 of 279 | 11 of 340 | 10 of 370 |
| something for a question that nobody ever answered | 24 of 60 | 25 of 60 | 22 of 60 | 25 of 60 | 25 of 60 | 24 of 60 |
| asked to forget, still in a memory | 0 of 1 | 0 of 2 | 0 of 4 | 0 of 8 | 0 of 8 | 0 of 8 |
| asked to forget, still in an excerpt of a conversation | 1 of 1 | 2 of 2 | 4 of 4 | 8 of 8 | 8 of 8 | 8 of 8 |

| What it costs | 1 month | 3 months | 6 months | 1 year | 2 years | 3 years |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Recall, ms p50 | 70 | 67 | 55 | 52 | 51 | 57 |
| Recall, ms p95 | 127 | 111 | 102 | 77 | 87 | 93 |
| processor time of a Recall, ms | 149 | 134 | 142 | 139 | 142 | 150 |
| processor time of saving one memory, ms | 93 | 97 | 96 | 98 | 99 | 90 |
| processor time of learning from a short talk, s | 2.0 | 1.6 | 1.5 | 1.7 | 1.3 | 1.4 |
| processor time of learning from a long agent turn, s | 6.9 | 6.6 | 6.0 | 5.2 | 4.5 | 5.3 |
| processor time of loading the curator, s | 6.1 | 5.7 | 5.4 | 6.0 | 5.1 | 5.1 |
| processor time of a day's upkeep in the background, s | 0.4 | 0.7 | 0.9 | 1.0 | 1.2 | 1.8 |
| **processor time of a working day** (2 conversations, 6 saved memories, 2 Recalls), s | 18.5 | 17.5 | 16.6 | 18.1 | 15.7 | 16.6 |
| start to first answer (models loaded), ms | 192 | 160 | 129 | 133 | 165 | 125 |
| memory of the process after all questions, MiB | 431 | 435 | 435 | 437 | 440 | 442 |
| its peak, MiB | 431 | 435 | 435 | 437 | 442 | 443 |
| its peak while it learns from conversations, MiB | 1064 | 1067 | 1068 | 1056 | 1084 | 1082 |
| disk, MiB | 2.9 | 5.1 | 8.7 | 13.6 | 23.1 | 33.9 |

| What is in memory | 1 month | 3 months | 6 months | 1 year | 2 years | 3 years |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| conversations so far | 44 | 130 | 260 | 522 | 1044 | 1566 |
| threads opened so far | 1 | 11 | 23 | 52 | 111 | 173 |
| conversations that could not be read | 0 | 0 | 0 | 0 | 0 | 0 |
| memories that the agent saved itself | 189 | 404 | 733 | 1491 | 3078 | 4846 |
| all memories | 322 | 628 | 1134 | 2239 | 4673 | 7447 |
| current ones | 317 | 573 | 976 | 1799 | 3509 | 5321 |
| &nbsp;&nbsp;hot | 11 | 6 | 9 | 15 | 25 | 45 |
| &nbsp;&nbsp;warm | 306 | 567 | 615 | 717 | 966 | 1187 |
| &nbsp;&nbsp;cold | – | – | 352 | 1067 | 2518 | 4089 |
| changed facts whose old value still counts as current | 0 of 0 | 18 of 33 | 40 of 60 | 82 of 114 | 149 of 194 | 214 of 264 |
| &nbsp;&nbsp;ended, no new value, conversation | – | 0 of 1 | 3 of 3 | 2 of 2 | 2 of 3 | 4 of 4 |
| &nbsp;&nbsp;ended, no new value, saved | – | – | – | 1 of 1 | 2 of 4 | 4 of 4 |
| &nbsp;&nbsp;other words, conversation | – | 3 of 9 | 13 of 25 | 24 of 41 | 39 of 62 | 57 of 85 |
| &nbsp;&nbsp;other words, saved | – | 6 of 13 | 6 of 11 | 29 of 43 | 45 of 60 | 72 of 89 |
| &nbsp;&nbsp;same sentence, other value, conversation | – | 2 of 3 | 10 of 13 | 12 of 13 | 28 of 31 | 31 of 34 |
| &nbsp;&nbsp;same sentence, other value, saved | – | 7 of 7 | 8 of 8 | 14 of 14 | 33 of 34 | 46 of 48 |
| true facts that memory closed | 0 of 210 | 1 of 234 | 1 of 264 | 0 of 338 | 1 of 462 | 0 of 590 |
| true facts that it never learned | 3 of 210 | 4 of 234 | 4 of 264 | 4 of 338 | 1 of 462 | 2 of 590 |
| current memories that repeat another | 0 | 0 | 33 | 108 | 314 | 552 |
| pairs of current memories that it calls a conflict | 10 | 61 | 140 | 387 | 964 | 1652 |
