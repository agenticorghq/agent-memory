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

Each worker (`--workers`, 2 by default) needs about 1 GB and up to two cores. A run that was stopped goes on where it was, at the first
person who isn't done. Times are only right with `--workers 1` and nothing else running. `report.md` in the `--out` folder has the tables, and `wrong.txt` what was missing or outdated, with the texts.

| Option | What it does |
| --- | --- |
| `--raw` | saves the messages as they are and learns nothing; with BEAM both sides, with Memora only the person |
| `--parts monthly` or `--parts 500K` | longer lives (Memora: weekly, monthly, quarterly; BEAM: 100K, 500K, 1M) |
| `--ask-again` | asks the stores of the earlier run again: for a change in recall only. A change in learning needs a new `--out` |
| `--recalls 20:2000,100:4000` | also asks with these most memories and tokens; a third number is `min_score_ratio` |
| `--unchecked` | recall without the answer check |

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

1. **How many memories it looks at and returns.** Up to 50 memories, each way of searching brings at most 50 candidates. Above 50, a recall is for reading and brings more. At the same 4,000 tokens and without the check, 100 memories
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
