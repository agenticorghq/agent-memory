# Training the verifiers

Every verifier starts from a public language model and learns from data that anyone may use commercially, without
share-alike. So the weights can be released under Apache 2.0. The older ones (`verifier-v2` to `verifier-v4.5-multilingual`) can't
make that claim: see [where they come from](#the-older-verifiers).

1. `start.py` trains a first verifier from the bare language model. It learns the five classes (`absent`, `supports`,
   `contradicts`, `context_only`, `supersedes`) and one extra task: the pair `(query, "[intent]")` asks what kind of request
   the query is. Every pair has a label. There is no teacher.
2. `contrast.py` goes on from there. It teaches that [a memory about the right thing can still lack the answer](#memories-that-lack-the-answer-contrastpy).
3. `average.py` takes the mean of several runs, which is better than each of them.
4. `distill.py` makes [a thinner and faster copy](#a-thinner-copy-distillpy). Only this copy is installed.
5. [`tools/train-slots`](../train-slots/README.md) trains what the verifier compares two memories with.

```sh
python start.py --base <MiniLMv2-L6-H384-distilled-from-BERT-Large> --lang en --out <start>
python contrast.py --base <start> --lang en --seed 41 --out <a>        # and again with seeds 42, 43 and 44
python average.py <mean> <start> <a> <b> <c> <d>
python distill.py --teacher <mean> --lang en --out <first>
python distill.py --teacher <mean> --lang en --start <first> --seed 8 --out <copy>
```

`answerability.py` holds the examples that all of them share, and how a verifier is measured.

[The deep verifier](#the-deep-verifier), which reads the best memories again, is trained by the same scripts.

Leave out `--lang en` for a multilingual one, with `mMiniLMv2-L6-H384` as the base. Its mean leaves out the start and
is a little less ready to answer, both chosen on the older persona sets: `average.py <mean> <a> <b> <c> <d> --supports -0.6`
([all commands](../../docs/plans/v2.2-contrast-multilingual.md#how-it-is-trained)). All of it runs on 4 CPU cores and 8 to 12 GB
of memory; no GPU is needed.

In the multilingual runs, about a third of the questions are in another language than the statement. Without right
answers among those, the verifier declines about half of what memory knows when someone asks in another language.
About a quarter of the texts with a cut answer have two sentences, because a memory often names someone in the first
and goes on with "she" or "it".

**One run says little.** Two runs that differ only in `--seed` passed 1,732 and 1,755 of the 1,936 checks of the older
persona sets. Compare means of runs, and look at wrong answers and declined ones separately.

## Memories that lack the answer: `contrast.py`

`contrast.py` continues from a finished verifier. It uses pairs that differ in one thing only, whether the answer
is there. `answerability/memories.txt` holds statements with questions that they answer and questions that they only seem to
answer, each of these with its answer: a sentence to add, the statement again with the answer in it, or an optional part of
the statement. A memory in training is a statement with some of those answers:

| Question | Memory | Label |
| --- | --- | --- |
| How big is the discount? | Ana promised Halvorsen a discount without asking. | absent |
| How big is the discount? | Ana promised Halvorsen a discount without asking. It is five percent. | supports |
| When did the pump stop? | The log shows that the pump stopped. | absent |
| When did the pump stop? | The log shows that the pump stopped at 03:40. | supports |

Both forms are needed. With added sentences only, a verifier learns to look for a second sentence and declines answers
that stand inside the first. Each open question must also come about as often with its answer as without it, or the kind
of question alone says "absent". Single sentences from the news, each with a question that it answers and one that the next
sentence answers, add more of the same.

The mean of the start and four such runs is better than each of them. On the older persona sets the English one passes 1,818 of 1,936 checks, seeds 41 and 42 pass 1,801 and 1,798.

People name a thing in full once and then in short. Public questions repeat the words of their text, so a verifier trained only
on them refuses "The course that Marek signed up for starts on Monday" for "When does the photography course start?". `mentions.txt` teaches
this: the same question with the short name, with the name of another thing of the kind, and with something else said about the right one.

People also ask in other words than the memory has, and say what they want the answer for: "We're choosing the cinema for tonight. What do we have to look
out for with Tom?" with "Tom only watches films with subtitles". The questions that a memory seems to answer differ from it in the same way, so without examples of
its own `contrast.py` teaches to decline both. `reworded.txt` and `reworded-auto.txt` hold such questions, each with a memory that answers it and one about the same that does not.
And a fifth of all questions, with an answer or without, get something around them that doesn't change the answer (`frames.txt`): "…, according to the club's list?", "I'm on
the phone with the dentist."

For Spanish and Portuguese there are `memories-across.txt`, 263 of the statements translated for this, and `memories-auto.txt`, the
others translated by machine; both also ask in one language about the statement in another. `memories-multi.txt` is `memories.txt` without
what comes too close to a sealed question across languages.

A run takes 5 to 10 minutes on 4 CPU cores. **More is worse here:** two passes over five times as many pairs from the same statements
learn them by heart. They answer fewer open questions then, but decline about twice as many of the known facts in the older
persona sets. `--checkpoint <file>` goes on after a restart. `answerability/banks-dev.txt` measures it the
way Recall asks: every question with every memory about its person. It is never trained on. [Results](../../docs/plans/v2.2-contrast.md).

## Questions that were asked before

`asked_before.py` makes memories in which every search was asked before, with or without a reply, and `count` says what Recall made of them. Run it for a new verifier or a change in how messages are read
([results](../../docs/plans/v2.2-asked-before.md)). `answerability/asked-before.txt` holds exchanges and 824 short talks in eight languages. Never train on it.

```sh
python asked_before.py same answerability/ways-dev.txt > set.json     # or unknown, goes-on, reply, unmarked; or: messages answerability/asked-before.txt first|second|talks
AGENT_MEMORY_PERSONA_SET=set.json AGENT_MEMORY_VERIFY_ON_READ=1 AGENT_MEMORY_VERIFIER_DIR=<verifier> AGENT_MEMORY_DEEP_VERIFIER_DIR=<verifier-deep-v1> \
  agent-memory-bench persona --backend sqlite --server --vectors on --split audit --personas <number of banks> --out report.json
python asked_before.py count report.json
```

## The deep verifier

Recall's second reader has twice the layers of the others and starts from the embedder, `ibm-granite/granite-embedding-97m-multilingual-r2`
([why, and results](../../docs/plans/v2.2-deep-verifier.md)). The word vectors never change, so the server takes them and the tokenizer from the embedder.

```sh
python people.py --models <translation models>                                  # once: notes and questions in three languages
python start.py --base <granite-embedding-97m-multilingual-r2> --scale 0.35 --epochs 1 --lr 8e-5 --out <first>
python start.py --base <first> --scale 0.65 --epochs 1 --lr 8e-5 --seed 6 --out <start>
python contrast.py --base <first> --people --copies 0.5 --questions 3000 --kept 0.1 --lr 6e-5 --out <a>
python contrast.py --base <start> --people --copies 0.5 --questions 3000 --kept 0.1 --lr 6e-5 --seed 21 --out <b>
python distill.py --teacher <a> <b> --people --scale 0.8 --epochs 1 --out <thin>
python contrast.py --base <thin> --people --copies 0.5 --questions 3000 --kept 0.1 --lr 4e-5 --seed 31 --out <thin 2>
python contrast.py --base <thin 2> --people --copies 0.5 --questions 3000 --kept 0.1 --lr 3e-5 --seed 32 --out <thin 3>
python average.py <mean> <thin> <thin 2> <thin 3>
python deep.py <mean> <out> --embedder <granite-embedding-97m-multilingual-r2>    # what the server installs
```

`people.py` has two sources. `answerability/people.txt` holds 474 people and teams with a few notes each, written for this: questions that a note answers, mostly in
other words, and questions that the notes only seem to answer, each with its answer. `answerability/cases.jsonl` holds 1,600 more, written by Granite 4.1 3B from the
examples in `memories.txt` and from single words. The same model with IBM's answerability adapter judged every question with every note, and
only its clear verdicts are used.

These examples helped the deep verifier most. The small one (6 layers) learned nothing lasting from them. The longer basic training did not make `<b>` better than `<a>`
(228 and 190 of 1,264 questions without an answer got one, with as many known ones declined), but the mean of their answers is better than both (164), so the thin copy learns
from both. The people and teams were written in steps, each for what the version before still got wrong: `<a>` learned from 192 of them, `<b>` from 379, `<thin 2>` from
433 and `<thin 3>` from all. The last two answer less without knowing, but decline more; the mean of the three keeps most of both.

That mean is `verifier-deep-v1`. A second version went on from it. **It is not in use**: by itself it was about level with the first one, and with the
reading rules made for it it answered more without knowing ([why, and results](../../docs/plans/v2.2-preferences.md)):

```sh
python people.py --models <translation models> --ways
python contrast.py --base <mean> --people --phrases 6000 --names 9000 --copies 0.5 --questions 3000 --kept 0.1 --lr 6e-5 --seed 42 --out <c>
python contrast.py --base <mean> --people --phrases 6000 --names 9000 --copies 0.5 --questions 3000 --kept 0.1 --lr 6e-5 --seed 43 --out <d>
python average.py <mean 2> <c> <d>
python deep.py <mean 2> <out> --embedder <granite-embedding-97m-multilingual-r2> --supports -0.4
```

The file that was tested was trained before a small correction in `contrast.py`: where a question and its memory share two names, `renamed` could draw the same name again for the other one. So these commands give nearly the
same examples, not exactly the same.

`--supports -0.4` makes it a little stricter. Without it, it declined 14 instead of 22 of 124 questions of `ways-dev.txt`, but answered 29 instead of 25 of 220 in `banks-dev.txt` without knowing.

Three things are new in it, each for a mistake of the first version:

- **What somebody likes answers what to do for them.** `answerability/ways.txt` (`people.py --ways`) has the form of `people.txt`: 149 people and teams with notes on how they want things, and
  questions of someone who acts on them ("Which wine do I put in front of Ida?"), next to notes about the same person that don't help with that.
- **Search words are judged like questions** (`--phrases`). Recall was to have them read when a memory has only some of them, so the examples have short search words with a note that is about all of
  them, with one that lacks the point, and with notes about something else.
- **A name decides** (`--names`). `task.NAMES` has 35 first names, and nothing in training had a name for a server or a project. So the same fact about another one
  passed for the answer: "Where is reticulum hosted?" with "pavo is hosted in Zurich". `answerability/named.txt` has 400 names of people, projects, servers and firms, and what one says about them. As many
  pairs come from the other parts: the name in an answering memory is replaced, which makes it no answer, or the name in both.

**`verifier-deep-v3` is no better than the first one either** ([results](../../docs/plans/v2.2-long-questions.md)). It has the whole width of the language model and learned from long questions. It starts from `<b>` above, the full-size model, and `--people` reads what `people.py --ways` wrote:

```sh
python documents.py                                               # once: RepLiQA, 75,211 long questions. `--without` below leaves 74,722 of them
python documents.py --models <translation models> --said 4000     # some of them in Spanish and Portuguese
D=~/.cache/verifier-data; L="--documents $D/documents.jsonl $D/documents-said.jsonl --judged answerability/long/judged.jsonl --without <lines to leave out> --people"
python contrast.py --base <b> $L --long 25000 --times 8 --share 0.45 --phrases 2000 --names 2500 --copies 0.4 --questions 1500 --kept 0.05 --lr 6e-5 --seed 82 --out <e>    # without documents-said.jsonl
python contrast.py --base <b> $L --long 25000 --times 8 --share 0.45 --phrases 2000 --names 2500 --copies 0.4 --questions 1500 --kept 0.05 --lr 6e-5 --seed 83 --out <f>
python contrast.py --base <b> $L --long 25000 --times 5 --share 0.3 --phrases 1500 --names 2000 --copies 0.3 --questions 1200 --kept 0.04 --lr 6e-5 --seed 84 --out <g>
python average.py <mean 3> <e> <f> <g>
python contrast.py --base <mean 3> $L --long 4000 --times 2 --share 0.6 --phrases 3000 --names 4000 --copies 0.3 --questions 1000 --kept 0.04 --lr 4e-5 --seed 85 --out <h>    # more short questions
python average.py <mean 4> <mean 3> <h>
python deep.py <mean 4> <out> --embedder <granite-embedding-97m-multilingual-r2> --check
```

Each `contrast.py` takes 25 to 40 minutes on 4 cores. When a sealed set waits, `python tools/blind-set/overlap.py <its files> --also tools/train-verifier/answerability --also <full path of a folder with only documents.jsonl and documents-said.jsonl> --drop 0.6 <lines to leave out>` writes the list for `--without`. The tested model was trained before a correction in `documents.py`: 365 of its 2,991 texts without
their date had kept a part of it, or two words had grown together. `--check` prints the numbers for `crates/agent-memory-embed/tests/deep.rs`.
The mean of trainings from the same start makes fewer mistakes than nearly each of them alone, for no cost at run time. Choose by the used-up blind sets and by `banks-dev.txt` **together**, and count how many versions were compared there: the best of about ten looked better than it was.

## The data

**Only what is in this table may go into a verifier**, also by way of a teacher: the answers of an older verifier carry over what it
learned from. Public data are in `open_data.py`.

| Part | Source | Licence |
| --- | --- | --- |
| The language models | `nreimers/MiniLMv2-L6-H384-distilled-from-BERT-Large` (English), `hotchpotch/mMiniLMv2-L6-H384` (multilingual), both by Microsoft | MIT |
| The deep verifier's language model | `ibm-granite/granite-embedding-97m-multilingual-r2`, the embedder | Apache 2.0 |
| Statements with questions they answer and questions they only seem to answer | `answerability/{en,es,pt}.txt`, written for this | this repository's |
| The statements above in another language than their questions | `answerability/across.txt`, translated for this | this repository's |
| Statements with open questions and the sentences that answer them | `answerability/memories.txt`, `memories-multi.txt`, `memories-across.txt`, written for this; `memories-auto.txt`, translated by models of Helsinki-NLP | this repository's; the models Apache 2.0 and CC BY 4.0 |
| Things named in full and then in short ("the photography course", "the course"), with what is said about each | `answerability/mentions.txt`, written for this | this repository's |
| Memories with questions in other words, and memories about the same without the answer | `answerability/reworded.txt`, written for this; `reworded-auto.txt`, its Spanish and Portuguese by models of Helsinki-NLP | this repository's; the models Apache 2.0 and CC BY 4.0 |
| People and teams with a few notes each, and questions about them | `answerability/people.txt`, written for this | this repository's |
| How people and teams want things, and questions about what to do for them | `answerability/ways.txt`, written for this | this repository's |
| Names of people, projects, servers and firms, and what is said about them | `answerability/named.txt`, written for this | this repository's |
| Small groups of notes with long, specific questions | `answerability/long/`, written for this, partly with a second verdict by `ibm-granite/granite-4.1-3b` with the answerability adapter of `ibm-granite/granitelib-rag-r1.0`; Spanish and Portuguese by models of Helsinki-NLP | this repository's; the models Apache 2.0 and CC BY 4.0 |
| Long questions that people wrote about invented documents, with the sentence that answers each | [RepLiQA](https://huggingface.co/datasets/ServiceNow/repliqa) by ServiceNow (`documents.py`); 4,000 of them also in Spanish and Portuguese by models of Helsinki-NLP | CC BY 4.0 |
| More of these | `answerability/cases.jsonl`, written by `ibm-granite/granite-4.1-3b` and judged by it with the answerability adapter of `ibm-granite/granitelib-rag-r1.0`; Spanish and Portuguese by models of Helsinki-NLP (`people.py`) | Apache 2.0; the translation models Apache 2.0 and CC BY 4.0 |
| What people put around a question ("for our records") | `answerability/frames.txt`, written for this | this repository's |
| Things of a kind, such as two rooms or two servers, with what is said about each | `answerability/siblings.txt`, `siblings-across.txt`, written for this | this repository's |
| Pairs of dated events with the names people give them | `answerability/events.txt`, written for this | this repository's |
| Queries of every kind, 14 languages | `answerability/intent.txt`, written for this | this repository's |
| Short phrases | `answerability/phrases.txt`, written for this | this repository's |
| Made-up memories, their corrections and conflicts | templates in `train.py`, written for this | this repository's |
| Questions about news, with the paragraph | [QAMR](https://github.com/uwnlp/qamr), only its Wikinews half | MIT, © 2017 Julian Michael |
| The paragraphs | Wikinews, copy `malteos/wikinews` | CC BY 2.5; public domain before 25 September 2005 |
| Questions about old children's stories | FairytaleQA, copy `WorkInTheDark/FairytaleQA` | Apache 2.0; the stories are in the public domain |
| Pairs of statements | MultiNLI without the genre `fiction` | OANC: free for any use |
| News questions and MultiNLI in up to 12 other languages | `translate.py`, with translation models of Helsinki-NLP | Apache 2.0; German and Portuguese CC BY 4.0 |

`answerability/dev.txt`, `intent-dev.txt`, `phrases-dev.txt`, `mentions-dev.txt`, `reworded-dev.txt`, `banks-dev.txt`, `ways-dev.txt`, `named-dev.txt`, `wishes-dev.txt` and `long/dev.txt` are for choosing between versions and are never
trained on. SQuAD v2 and XQuAD (both CC BY-SA 4.0) are only used to measure.

**Left out on purpose:** MS MARCO and XNLI (non-commercial), SQuAD, SQAC and everything made from Wikipedia (share-alike), also when a
copy has a freer label. The Spanish and Portuguese SQuADs are translations of SQuAD, so its licence comes first, whatever their cards say.
The questions of TyDi QA are Apache 2.0, but its texts are from Wikipedia. One book of MultiNLI's fiction is share-alike.

**Tried without success:** questions about other Wikinews sentences, written by Qwen2.5-1.5B-Instruct. About one in four was not answered by its
sentence, which teaches exactly the mistake that a verifier should not make.

### The older verifiers

Comparing weights shows it: the English `verifier-v4` was fine-tuned from `cross-encoder/ms-marco-MiniLM-L6-v2`, trained on MS MARCO,
which Microsoft offers for non-commercial research. The multilingual `verifier-v4.1` was trained on XNLI (CC BY-NC 4.0) and learned from `verifier-v4`.
Both also used SQuAD v2 and SQAC. Versions 4.2 to 4.5 continue from these two. **Don't use any of them as `--base` or `--teacher`.**

## Rules for new examples

- Write what teaches the general distinction. Don't copy a case from the persona histories or from
  `crates/agent-memory-testkit/tests/data/answerability`, which is sealed. Whoever writes can't look there, so compare new texts before anything is trained on them:
  `tools/blind-set/overlap.py` finds the closest pairs, and someone who doesn't write examples reads them.
- `{N}` and `{M}` stand for names.
- Statement, then the questions it answers, then the questions it seems to answer but doesn't, separated by ` | `.
- In `memories.txt`, a block of lines is about the same people. A statement must not answer the questions of another one in
  its block. The sentence after `=>` answers its question together with the statement, and no other open question. After
  `=>>` stands the whole statement with the answer in it, which still answers the questions of the second field.
- `{N} bought a< used> bicycle< for 180>. | … | Is {N}'s bicycle new or used?; What did {N}'s bicycle cost?` is shorter and
  gives more: the script puts in any of the `<parts>`, and each has its question, in order. The sentence must read well
  without them.
- In `intent.txt`, a new kind of wording needs a counterpart among the other kinds. When comparisons had two names in
  them and plain questions had one, every question with two names was read as a comparison.

## A thinner copy: `distill.py`

`distill.py` makes a verifier faster. It keeps all layers, removes attention heads and feed-forward neurons that the
others can best make up for, and trains what is left to give the answers of the model it started from.

```sh
python distill.py --teacher <mean> --out <dir>
python distill.py --teacher <mean> --start <dir> --seed 8 --out <second dir>
```

The second step trains the copy again on new pairs. Each takes about 50 minutes and up to 12 GB of memory.

`--checkpoint <file>` writes the state of the run every 1,000 steps and after each epoch. The same command goes on from there
after a restart.

It uses labels for one thing only. Shown a short phrase that names something ("folding bicycle"), a verifier often misses the
statement about it, and sometimes finds support in one about something else. For the pairs made from
`answerability/phrases.txt`, written for this, the label counts and not the answer of the teacher. `phrases-dev.txt` only measures.

`transformers` can't load a model with fewer heads by itself; `thinned.py` can. **A thinner copy has its own weights, so it
needs its own addition from [`tools/train-slots`](../train-slots/README.md).**

## Second-stage answerability checker: `second_stage.py` (T-A678)

`second_stage.py` trains a deeper, opt-in second-stage answerability checker as a runtime LoRA adapter + multi-layer CLS readout (`AM2C` v1 binary, ~0.9 MiB) over `ibm-granite/granite-embedding-97m-multilingual-r2` (the 12-layer ModernBERT search model every server already loads). At recall time it only re-reads the 1–3 candidates Stage 1 is about to return, adding zero base-model RAM and never mutating the shared embedding weights.

It supports CUDA (`bf16` on L4/A100, `fp16` + `GradScaler` on T4/V100), MPS, and CPU, optional Stage-1 hard-negative mining (`--stage1 <verifier-dir>`), and checkpoint resume (`--checkpoint <file>`):

```sh
python tools/train-verifier/second_stage.py \
    --out artifacts/second_stage_granite_r2.bin \
    --device cuda --dtype auto --epochs 3 --batch 64 --rank 16
```

Enable the exported adapter in `agent-memoryd` via `[recall]`:

```toml
[recall]
second_stage_check = true
second_stage_adapter = "/path/to/second_stage_granite_r2.bin"
second_stage_budget_ms = 25
```
