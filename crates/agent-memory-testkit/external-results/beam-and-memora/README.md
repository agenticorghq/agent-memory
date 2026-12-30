# Memora and BEAM: public tests of memory over many conversations

Both tests let invented people talk with an agent over many conversations, and then ask about what they said. We measure what memory returns
for each question. No language model answers or judges here, so **these numbers can't be compared with published ones**, where a model wrote an
answer and GPT-4o or another model judged it. They are for comparing two versions of this memory, and for finding what it lacks.

## How to run it

Everything runs on local models. Keep the data and the results outside this repository.

| Test | Data | Licence of the data |
| --- | --- | --- |
| Memora (arXiv:2604.20006) | `geniesinc/Memora` on GitHub | Apache 2.0 |
| BEAM (arXiv:2510.27246) | `Mohammadta/BEAM` on Hugging Face | **CC BY-SA 4.0**: only for measuring. None of its text may go into this repository, and nothing may be trained on it. |

1. Get the data:

   ```sh
   git clone --depth 1 https://github.com/geniesinc/Memora.git ~/data/memora
   curl -L --create-dirs -o ~/data/beam/100K.parquet \
     https://huggingface.co/datasets/Mohammadta/BEAM/resolve/main/data/100K-00000-of-00001.parquet
   python3 -m venv ~/venv && ~/venv/bin/pip install pyarrow
   ~/venv/bin/python -I tools/public-tests/beam.py ~/data/beam/100K.parquet ~/data/beam/chats/100K
   ```

   The longer chats (`500K`, `1M`) are other files of the same dataset, for the same two steps.

2. Get the four models (the embedder, `verifier-v5-multilingual`, `verifier-deep-v1`, `curator-0.5b-v3-q8`) as in the
   [deployment guide](../../../../docs/deployment-guide.md), and name their folders in `AGENT_MEMORY_MODEL_DIR`,
   `AGENT_MEMORY_VERIFIER_DIR`, `AGENT_MEMORY_DEEP_VERIFIER_DIR` and `AGENT_MEMORY_CURATOR_DIR`.
3. Run a few people or chats first (`--limit 2`), then all:

   ```sh
   cargo build --locked --release -p agent-memory-bench
   ./target/release/agent-memory-bench memora --data ~/data/memora --out ~/out/memora
   ./target/release/agent-memory-bench beam --data ~/data/beam --out ~/out/beam
   ```

   The rows of the tables below that differ only in how memory was asked come from the same stores. An answer check that is off, or messages saved
   as they are, need a folder of their own:

   ```sh
   W=20:1000,20:2000,50:4000,50:4000:0,100:4000
   ./target/release/agent-memory-bench memora --data ~/data/memora --out ~/out/memora --ask-again --workers 1 --recalls $W
   ./target/release/agent-memory-bench beam --data ~/data/beam --out ~/out/beam --ask-again --workers 1 --recalls $W
   mkdir ~/out/beam-unchecked && cp -r ~/out/beam/stores ~/out/beam-unchecked/
   ./target/release/agent-memory-bench beam --data ~/data/beam --out ~/out/beam-unchecked --unchecked --workers 1 --recalls $W
   ./target/release/agent-memory-bench memora --data ~/data/memora --out ~/out/memora-raw --raw
   ```

Each worker (`--workers`, 2 by default) needs about 1 GB and up to two cores. A run that was stopped goes on where it was: after the last
five conversations that it finished for a person. The engine starts anew every five conversations, also in a run that is never stopped, so
compare only runs of the same bench. Times are only right with `--workers 1` and nothing else running. `report.md` in the `--out` folder has the tables, and `wrong.txt` what was missing or outdated, with the texts.

| Option | What it does |
| --- | --- |
| `--raw` | saves the messages as they are and learns nothing; with BEAM both sides, with Memora only the person |
| `--parts monthly` or `--parts 500K` | longer lives (Memora: weekly, monthly, quarterly; BEAM: 100K, 500K, 1M) |
| `--ask-again` | asks the stores of the earlier run again: for a change in recall only. A change in learning needs a new `--out` |
| `--recalls 20:2000,100:4000` | also asks with these most memories and tokens; a third number is `min_score_ratio` |
| `--unchecked` | recall without the answer check |

## A branch next to main, in one command

To iterate on learning or recall. **A release decision needs the full run above.**

```sh
python3 -I tools/public-tests/memora_compare.py                 # main and your working tree, 2 people
python3 -I tools/public-tests/memora_compare.py --people 4      # adds 2 people, keeps what is done
python3 -I tools/public-tests/memora_compare.py --branch <commit>
```

It builds both, learns Memora weekly with each, and prints them side by side:

- documents written together that are there in a default recall, outdated facts closed, and finished to-dos closed, of those learned;
- how many memories were closed, ended in part, or merged as the same, and the texts of those that only one side closed or merged;
- the difference between the two `wrong.txt`.

It needs no network. It reads the data from `/opt/agent-memory-eval/memora` (`--data`) and the model archives from `/opt/agent-memory-models`
and `/opt/agent-memory-eval` (`--models`); the four `AGENT_MEMORY_..._DIR` variables above win over the archives. It keeps builds and results in
`$CARGO_TARGET_DIR/memora-compare`.

**It takes long**: with 2 people, about 40 minutes the first time on a busy 8-core office machine. An agent's command is stopped after 10 minutes:
give it that long, and run the same command again until it prints the numbers. It goes on where it was. Don't change the code in between, or
your side starts over; main's side is kept until main moves. Both commits need a bench that goes on after a cut-off, so rebase an older
branch first.

Two people have few of each thing, so one more or less closed to-do may be chance. Not covered: everything but Memora weekly, BEAM, and latency.

## How it counts

- **Memora: what should be there.** The test names a value for each thing (a task, an amount, a name), and mostly the conversation that told it.
  It is there if a returned memory or excerpt states the value: at least three quarters of its words, whatever their endings, or the same number. A number must come
  from the conversation that told it. Anything else may also come from another conversation, unless that one ended the thing. For documents that were written together the
  test names no conversation. A memory that is closed doesn't count.
- **Memora: outdated facts.** The test names each thing that no longer holds with the conversation that *ended* it. So only what was said before that conversation is outdated. (For events in the calendar that have passed it names no conversation, so any mention counts.) It
  "stays away" if none of it is returned. It "comes with its end" if the news that ended it is returned too, because then a reader can tell.
- **FAMA** is the test's own formula: the share that is there, less the share of outdated facts that came alone, weighted by how many there are.
- **BEAM.** The test names the messages that hold the answer. An exchange, which is a message with its reply, is there if something from it is returned. A question
  about the newest state needs only the update, not what held before; a question about two events or statements needs both.

## What others publish

Read on 30 December 2026. **None of these numbers can be put next to ours, and most not next to each other.** They say how good a *written answer* was: a memory gives its
passages to a language model, which writes the answer, and another model grades it. Ours say how much of what an answer needs came back. A strong model fills gaps with a good guess, and gets
lost in passages that hold everything, so neither kind of number follows from the other.

**BEAM**, average grade in percent. All but the last two rows come from the makers themselves:

| System | 100K | 500K | 1M | 10M | Setup, as far as it is told | Source |
| --- | ---: | ---: | ---: | ---: | --- | --- |
| past.dev | 92.1 | 89.6 | 90.7 | 85.0 | one model (`gpt-5.6-luna`) writes and grades; own run | [past.dev](https://past.dev/benchmarks/beam) |
| Mastra | 83.3 | – | 80.6 | 66.4 | Claude Opus 5.5 writes, Gemini 3 Flash grades, Gemini 3.8 Flash learns; own runs, mean of two. With Gemini 3.8 Flash as the writer: 78.4, 72.8 and 57.8 | [Mastra](https://mastra.ai/research/observational-memory-beam) |
| Hindsight | 73.4 | 71.1 | 73.9 | 64.1 | writer, grader and size of the context not told on the page; own run of April 2026 | [Hindsight](https://hindsight.ai/oss/blog/2026/04/02/beam-sota) |
| Exabase M-1 | 76.9 | – | 75.0 | 68.0 | Gemini 3 Flash writes; own run | [Exabase](https://exabase.io/blog/exabase-m1-achieves-state-of-the-art-on-beam-benchmark) |
| Honcho | 63.0 | 64.9 | 63.1 | 40.6 | Claude Haiku 4.5 searches in several steps and writes, a Gemini model learns; own run. Haiku 4.5 with the whole chat and no memory: 53 | [Plastic Labs](https://plasticlabs.ai/blog/research/Benchmarking-Honcho) |
| Mem0 | – | – | 64.1 | 48.6 | about 6,700 and 6,900 tokens for each question; writer and grader not told on the page; own run | [Mem0](https://mem0.ai/blog/ai-memory-benchmarks-in-2026) |
| LIGHT, the memory in the paper, with its best model | 35.8 | 35.9 | 33.6 | 26.6 | from the authors of the test | [arXiv:2510.27246](https://arxiv.org/pdf/2510.27246) |
| The five best passages, no memory system, same model | 32.3 | 33.0 | 30.7 | 24.9 | from the authors of the test | the same |

**Memora, weekly**, FAMA of the graded answers. The authors of the test ran all of them, with GPT-4o-mini as the writer and the majority of three models as the grader
([arXiv:2604.20006](https://arxiv.org/html/2604.20006v1), table 3):

| System | Remembering | Recommending | Reasoning |
| --- | ---: | ---: | ---: |
| A-Mem | 72 | 35 | 2 |
| LangMem | 71 | 49 | 30 |
| Nemori | 65 | 53 | 19 |
| MemoryOS | 52 | 63 | 21 |
| MemoBase | 44 | 69 | 18 |
| Mem0 | 40 | 53 | 16 |
| GPT-5.2 without a memory system | 26 | 53 | 5 |

How our runs differ from all of them:

- **No model writes and none grades.** We count returned passages with the rules above. FAMA is the same formula, but on what came back and not on what was answered.
- **A small context.** Our default recall is about 900 tokens. The only budget told above is Mem0's, 7 times as many. Our rows with 4,000 and 32,000 tokens are nearer to it.
- **Learning runs on the processor of the server** with a model of 0.5 billion parameters. Where others tell what learns, it is a hosted model.
- **Part of BEAM:** 12 of the 20 chats of the shortest size, and none of the longer ones.

Since 30 December we also have written and graded answers, on [the page for right answers](../right-answers/README.md).

## Excerpts of conversations next to the answer

A default recall looks at 50 candidates for each way of searching, and one of up to 100 memories at 100. The tables below suggest that this is what a default recall
lacks. It isn't: with 100 candidates, and all else the same, the share of what the answers of BEAM need grows by 1 to 2 points. Most of what was missing had been found and then **thrown away**. When
the answer check found the memories that answer, related memories stayed next to them, but every excerpt of a conversation that didn't answer alone was dropped. And never more than 3 excerpts were returned, in a fifth of the
tokens. Now those that are related follow the answer, as many of the 10 best as fit into 30 % of the tokens that the answer leaves
([AM-ADR-159](../../../../docs/REVIEW.md)). The check reads what it read before, so a recall costs the same time.

**BEAM**, the same 12 chats and 215 questions, with the answer check. The memories are those of 29 December, since only the asking changed. Before is `aff8272`. After is the merged version, which also has AM-ADR-158. The times were taken in one hour on the otherwise idle machine, shortly before the merge with that change:

| How memory was asked | Share of what the answer needs | All of it | Only the old value (22 questions) | Tokens | Time |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Default recall: 20 memories, 1,000 tokens** | **45 → 51 %** | **35 → 40 %** | 27 → 23 % | 903 → 951 | 107 → 94 ms |
| 20 memories, 2,000 tokens | 47 → 58 % | 36 → 47 % | 27 → 9 % | 910 → 1,391 | 105 → 96 ms |
| 50 memories, 4,000 tokens | 51 → 64 % | 39 → 53 % | 23 → 5 % | 1,399 → 2,417 | 104 → 94 ms |
| 100 memories, 4,000 tokens, never checked | 75 → 79 % | 56 → 63 % | 5 → 0 % | 3,816 → 3,839 | 29 → 27 ms |
| 200 memories, 32,000 tokens, never checked | 84 → 89 % | 67 → 74 % | 5 → 0 % | 7,158 → 8,074 | 34 → 35 ms |

Without the answer check (before: `803c6e8`, the tables below) a recall also returns more excerpts now, and has 48 → 51 % of what the answers need by default, 55 → 60 % with 2,000 tokens and 59 → 68 % with 50 memories and 4,000 tokens.

Known questions are declined as often as before (15 %), and unknown ones too (38 %): what answers is decided first, and excerpts only follow. For the same reason not one result changed on
the used-up blind sets 4 and 5 and on the 14 older persona sets, with and without the check. Those hold hardly any conversations, so they show that nothing got worse, not that something got better.

**Memora, weekly**, FAMA and its parts. The first rows are the 10 people as learned on 29 December, the others two people as `aff8272` learns, which keeps to-dos and likes:

| People | How memory was asked | What should be there is there | Outdated facts stay away | … or come with their end | FAMA |
| --- | --- | ---: | ---: | ---: | ---: |
| 10, learned on 29 December | **default recall** | **46 → 51 %** | **70 → 64 %** | 84 → 85 % | **44 → 48** |
| | 20 memories, 2,000 tokens | 47 → 58 % | 67 → 53 % | 85 → 85 % | 45 → 55 |
| | 50 memories, 4,000 tokens | 49 → 60 % | 64 → 49 % | 83 → 82 % | 47 → 56 |
| | 200 memories, 32,000 tokens | 59 → 66 % | 47 → 35 % | 88 → 84 % | 56 → 62 |
| 2, learned with `aff8272` | **default recall** | **66 → 68 %** | **58 → 56 %** | 75 → 73 % | **61 → 62** |
| | 20 memories, 2,000 tokens | 66 → 68 % | 58 → 48 % | 75 → 73 % | 61 → 63 |
| | 50 memories, 4,000 tokens | 75 → 78 % | 46 → 36 % | 70 → 67 % | 67 → 70 |
| | 200 memories, 32,000 tokens | 88 → 89 % | 31 → 21 % | 92 → 87 % | 86 → 86 |

**More outdated facts come back as well.** For the 10 people most of them come with the news that ended them. For the two people the share that comes alone grows by 2 to 5 points. FAMA rises or stays the same, so more is won than lost, and most is won where learning had left something out: with today's learning a default recall gains 2 points. An excerpt of something that no longer holds stood next to the new answer with only its date to tell. Since then [it says so](#what-is-over-in-an-excerpt).

What we tried and left out, on BEAM or Memora: 100 candidates; a larger share of the vector search; at most 3 or 6 excerpts; 40 % of the tokens, which gives 2 more points at 2,000 tokens and none at the other two; more than 20 memories
in 1,000 tokens, which changes nothing, because the cut at a quarter of the best score comes first; a gentler decay for several hits of one conversation, which gives 2 to 3 points on BEAM and which earlier runs of LongMemEval spoke
against; leaving out sentences that repeat a memory or that a closed memory came from, which removes no outdated facts for the 10 people of Memora and some for the two, but costs more than it wins (FAMA 1 to 2 lower). The last was tried again with today's learning, which hardly closes true expenses any more, and became a mark ([below](#what-is-over-in-an-excerpt)).
The 100 candidates, the vector search and the decay were tried without the answer check and with the old limits for excerpts.

**Questions that are declined although memory knows** (32 of 215) stay as they are. Half of those that need several conversations are among them, probably because no single memory answers. Reading the best two memories
as one text looked good here: of the declined questions, 15 of 32 with an answer would get one, and 1 of 9 without. On the used-up blind sets 4 and 5 it fails: 71 instead of 45 of 256 questions that memory can't answer get an answer, for 17 instead of
42 of 416 known ones declined. A stricter form (three memories, a surer check) fails on set 4 as well: 43 instead of 33 of 128, and 20 instead of 25 of 208. For such questions ask with `k` above 50.

## Results of 29 December 2026

Measured with `main` at `803c6e8` and the models `granite-embedding-97m-multilingual-r2`, `verifier-v5-multilingual`, `verifier-deep-v1` and
`curator-0.5b-v3-q8`, on 4 virtual processors of an Intel Xeon at 2.8 GHz. Times are medians of one recall after the other on the otherwise idle machine, where the same recall was up to a third faster or slower
at another hour. Each way of asking started with empty caches. The verifier remembers what it has read, so asking the same again takes about half the time.

### Memora, weekly: all 10 people, 1,551 conversations, 150 questions

| | What should be there is there | Outdated facts stay away | … or come with their end | FAMA |
| --- | ---: | ---: | ---: | ---: |
| **Learning in the background, default recall** | **46 %** | **70 %** | **84 %** | **44** |
| … recall of up to 200 memories and 32,000 tokens | 59 % | 47 % | 88 % | 56 |
| … all that memory holds, without excerpts of conversations | 53 % | 51 % | 87 % | 50 |
| Every message saved as it is, nothing learned, default recall | 60 % | 53 % | 77 % | 56 |
| … recall of up to 200 memories and 32,000 tokens | 93 % | 15 % | 81 % | 88 |
| … all that memory holds | 99 % | 2 % | 93 % | 96 |

**The outdated facts look better than they are.** Learning keeps them away mostly because it never learned them: of 252 facts that ended (231 different ones, each counted once for every question about it), 114 were learned when they were told, and only 7 of these were closed.
For 77 more a memory says that they ended, so a reader who gets both can tell.

**The largest gap is what learning leaves out.** 42 % of what the questions need is in no memory at all, before any recall, and 5 % more only in memories that were closed.
The next table counts, for all 10 people, of how many conversations at least one sentence with the news was kept. It comes from a look into the stores; the program doesn't print it.

| What was told | Kept by learning |
| --- | ---: |
| a new to-do ("I still have to book the dentist") | 1 of 122 |
| a to-do that is done or dropped | 50 of 92 |
| a like or dislike, said in passing ("speaking of films, I like westerns") | 66 of 159 |
| a like that changed into another ("I used to like westerns, now I prefer comedies") | 48 of 78 |
| a like that is over | 30 of 45 |
| a number of steps | 32 of 70 |
| an expense ("I just spent 4 dollars on coffee") | 137 of 224 |
| a new document, with its goals, people and budget | 77 of 77 |
| a change to a document | 24 of 48 |
| something taken out of a document | 46 of 53 |

(The examples are ours.) A linear read-out of the curator decides which sentences to keep. It was fitted on 587 sentences, in which there are nearly no to-dos and few
likes. We gave it sentences of our own, each alone and after two different lead-ins: it kept none of 6 to-dos in any of the three forms, 2 of the 18 forms of 6 likes, and 11 of the 12 forms of 4 expenses. So the cause is not the test's odd way of changing the subject.
The fit is in [`tools/train-keeper`](../../../../tools/train-keeper/README.md).

**A second fault closed things that happened as if they were states.** "I spent 5 dollars on coffee this morning" ended when the next coffee was told: 35 of the 137 expenses that were kept, and 4 of the 32 numbers of
steps, which is 39 of all 89 memories that were closed. Sums over a week come out too low then.

**Again with `main` at `d779138`,** which reads conversations in a new way and compares memories with newly trained weights: the first 4 people, 601 conversations and 60 questions. Hardly anything changes.

| | `803c6e8` | `d779138` |
| --- | ---: | ---: |
| what should be there is there, default recall | 39 % | 40 % |
| … recall of up to 200 memories and 32,000 tokens | 50 % | 51 % |
| … all that memory holds | 44 % | 45 % |
| outdated facts stay away, default recall | 70 % | 69 % |
| new to-dos kept, of 49 | 0 | 0 |
| new likes kept, of 61 | 22 | 22 |
| expenses closed by mistake, of the 48 kept | 13 | 10 |

### What is over in an excerpt

Memory often knows that a sentence in an excerpt no longer holds, because the memory that quotes it is closed. The excerpt now says so (AM-ADR-162): `Hi! [over since 2026-03-02, see m-1a2b3c4d5e: I live in Graz.] I like tea.` The answer is chosen
before that: `answer_status` is the same in all 600 recalls. The notes take tokens, so 4 of 713 excerpts of a default recall drop out, and 9 of 150 default recalls hold slightly other memories.

All 10 people of the weekly part, 1,551 conversations and 150 questions, learned with `main` at `a6a340f`. "Before" is Recall without excerpts next to the answer (before `db5f291`), "`main`" is `7f8f527`. A marked sentence counts as kept away here, and as not there if the
question needs it. Retrieval numbers, not comparable with published ones that a language model judged.

| How memory was asked | What should be there is there | Outdated facts stay away or are marked | … or come with their end | FAMA | Marks, all 150 recalls |
| --- | ---: | ---: | ---: | ---: | ---: |
| | before, `main`, now | before, `main`, now | before, `main`, now | before, `main`, now | now |
| **default recall** | 69, 70, **70 %** | 61, 58, **61 %** | 81, 80, **81 %** | 65, 66, **65** | 28 |
| 20 memories, 2,000 tokens | 70, 73, 72 % | 59, 49, 55 % | 82, 81, 84 % | 66, 69, 68 | 50 |
| 50 memories, 4,000 tokens | 74, 77, 76 % | 56, 46, 51 % | 82, 81, 84 % | 69, 72, 72 | 53 |
| 200 memories, 32,000 tokens | 87, 89, 88 % | 42, 34, 39 % | 88, 88, 89 % | 84, 86, 85 | 54 |

Of the 252 outdated facts, each counted once for every question about it (this counts facts, the table above averages over questions):

| How memory was asked | | Doesn't come back | Only marked, or as a closed memory | With the news that ended it | Alone |
| --- | --- | ---: | ---: | ---: | ---: |
| **default recall** | before | 69 % | – | 27 % | 3.6 % |
| | `main` | 67 % | – | 31 % | 2.0 % |
| | now | 68 % | 2 % | 28 % | 2.0 % |
| 20 memories, 2,000 tokens | before | 68 % | – | 29 % | 2.8 % |
| | `main` | 60 % | – | 38 % | 2.4 % |
| | now | 60 % | 5 % | 33 % | 2.4 % |
| 50 memories, 4,000 tokens | before | 64 % | – | 33 % | 2.8 % |
| | `main` | 56 % | – | 42 % | 2.0 % |
| | now | 56 % | 5 % | 37 % | 2.0 % |
| 200 memories, 32,000 tokens | before | 46 % | – | 52 % | 2.4 % |
| | `main` | 40 % | – | 58 % | 2.0 % |
| | now | 40 % | 5 % | 54 % | 2.0 % |

- **A default recall is where it was before the excerpts came back.** With more tokens 3 to 5 points more outdated facts than before are neither kept away nor marked. Nearly all of them come with the news that ended them.
- **Most of what comes back unmarked is a memory that learning didn't close:** 73 of 76 such facts in a default recall, 79 of 89 with 2,000 tokens. That is where the next gain is. Ending old likes by the words of the news [was tried and not taken](../../../../docs/plans/v2.2-likes-that-change.md). Of the 10 that only excerpts bring back with 2,000 tokens, 7 are the assistant's reply to
  such a fact ("Ah, Beyoncé! What is it about her music that resonates with you?"). A note on such replies was left out: a reply to an outdated remark can still say something true.
- **Leaving the sentence out keeps the same facts away**, tried on 3 of the 10 people. The mark tells more: for 12 of the 28 marks of a default recall the newer memory is known but isn't in the reply. For 4 more no newer one is known.
- **FAMA is 0 to 1 lower than on `main`,** since a marked sentence counts as not there. Up to 1 point of what still holds is marked, too, where learning closed a true memory, and 1 to 3 points for documents that were written together. We take that, because the words can still be read.
- BEAM gives the same shares as `main` at `7f8f527` for every way of asking: 52.5 % in a default recall, 61 % with 2,000 tokens, 68 % with 4,000.

### BEAM, 100K: 12 of the 20 chats, 1,565 exchanges, 240 questions

The first 11 chats and chat 13, which is what 3 hours were enough for. 215 of the questions have an answer whose source the test names, 24 have no answer, and for one the source is missing.

| How memory was asked | Some of what the answer needs | Share of it | All of it | Known ones declined | Unknown ones declined | Tokens | Time |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Default recall: 20 memories, 1,000 tokens** | **59 %** | **45 %** | **35 %** | **15 %** | **38 %** | **903** | **135 ms** |
| 20 memories, 2,000 tokens | 62 % | 47 % | 36 % | 15 % | 38 % | 910 | 131 ms |
| 50 memories, 4,000 tokens | 66 % | 51 % | 39 % | 15 % | 38 % | 1,399 | 126 ms |
| … also those below a quarter of the best score | 70 % | 54 % | 41 % | 15 % | 38 % | 2,019 | 125 ms |
| 100 memories, 4,000 tokens, never checked | 92 % | 75 % | 56 % | 0 % | 0 % | 3,816 | 43 ms |
| 200 memories, 32,000 tokens, never checked | 95 % | 84 % | 67 % | 0 % | 0 % | 7,158 | 51 ms |
| All that memory holds, without excerpts of conversations | 91 % | 79 % | 63 % | – | – | – | – |

The same with the answer check off (`verify_on_read = false`):

| How memory was asked | Some of what the answer needs | Share of it | All of it | Tokens | Time |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default recall: 20 memories, 1,000 tokens | 66 % | 48 % | 35 % | 949 | 37 ms |
| 20 memories, 2,000 tokens | 78 % | 55 % | 40 % | 1,232 | 33 ms |
| 50 memories, 4,000 tokens | 81 % | 59 % | 43 % | 1,804 | 37 ms |
| … also those below a quarter of the best score | 83 % | 61 % | 45 % | 2,429 | 36 ms |

**Here learning keeps enough, and the default recall doesn't return it.** Memory holds 79 % of what the answers need and a large recall returns 84 %, with the excerpts. A default one returns 45 %. What cuts it, in the order in
which it matters:

1. **How many memories it looks at and returns.** (Corrected on 30 December: it is how many it *returns*, and the excerpts it threw away, [see above](#excerpts-of-conversations-next-to-the-answer).) Up to 50 memories, each way of searching brings at most 50 candidates. Above 50, a recall is for reading and brings more. At the same 4,000 tokens and without the check, 100 memories
   have 75 % and 50 have 61 % (with those below a quarter of the best score), for 1,400 tokens and 6 ms more.
2. **The answer check.** It costs 3 to 8 points of the share, about 80 to 100 ms with texts as long as these, and declines 32 of the 215 questions that have an answer: half of those that need several sessions (12 of 24) and nearly half of the requests for a summary
   (11 of 24), probably because no single memory answers them. In return it declines 9 of the 24 questions without an answer. Without it none is declined.
3. **The token limit.** With the check on, 2,000 instead of 1,000 tokens add 2 points and 7 tokens, since other limits come first. With the check off they add 7 points for 280 tokens.
4. **The cut at a quarter of the best score** adds 2 to 3 points when it is taken away, for 600 tokens.

By kind of question, default recall next to the large one:

| Kind of question | Share of what the answer needs | Large recall | Declined |
| --- | ---: | ---: | ---: |
| standing instructions | 71 % | 98 % | 8 % |
| the newest state after an update | 62 % | 92 % | 0 % |
| two statements that disagree | 60 % | 90 % | 0 % |
| preferences | 56 % | 83 % | 8 % |
| time between two events | 52 % | 90 % | 8 % |
| one fact | 42 % | 83 % | 17 % |
| several sessions together | 29 % | 79 % | 50 % |
| order of many events | 28 % | 71 % | 0 % |
| summaries | 4 % | 70 % | 46 % |

An agent that asks for a summary or a list should therefore ask with `k` above 50. Of the 22 questions about the newest state whose old value the test names, 6 default recalls have only the old value (1 large one).

### What it costs

Learning took 7 s of processor time for each conversation of Memora, and 16 s for each exchange of BEAM (first 2 chats), where the replies are long. Other runs kept the machine busy meanwhile. Learning leaves about 230 memories for each
person of Memora. Saving every message leaves about 1,090.

### Limits

- **The numbers count words, not meaning.** Memora's things are looked for by their words. In the raw conversations, 1,037 of the 1,061 things that should be there are found this way. So a few can't be found at all, and a thing told in quite other words counts as missing.
- **Being there is not being answered.** For sums, all amounts have to be there, and a model still has to add them.
- One run each. 150 and 240 questions are few: differences of a few points may be chance.
- Of BEAM only the shortest chats were used, and 12 of 20. Exchange 49 of chat 4 has 349,000 characters. Memory takes at most 256 KB at once, so it was left out. In the run of chat 13, what was said in November and
  December 2023 was dated 1 January 2024 by mistake. The program is corrected, and the chat was not told again.
- BEAM was not run with messages saved as they are. In that run of Memora, 2 of about 10,900 messages could not be saved.
