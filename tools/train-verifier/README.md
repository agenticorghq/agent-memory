# Training the verifiers

Every verifier starts from a public language model and learns from data that anyone may use commercially, without
share-alike. So the weights can be released under Apache 2.0. The older ones (`verifier-v2` to `verifier-v4.5-multilingual`) can't
make that claim: see [where they come from](#the-older-verifiers).

1. `start.py` trains a first verifier from the bare language model. It learns the five classes (`absent`, `supports`,
   `contradicts`, `context_only`, `supersedes`) and one extra task: the pair `(query, "[intent]")` asks what kind of request
   the query is. Every pair has a label. There is no teacher.
2. `answerability.py` goes on from there. It teaches that a memory about the right thing that lacks what is asked for is no
   answer, and neither is one that says it about another thing of the same kind.
3. `average.py` takes the mean of several runs, which is better than each of them.
4. `distill.py` makes a thinner and faster copy.

```sh
python start.py --base <MiniLMv2-L6-H384-distilled-from-BERT-Large> --lang en --out <start>
python answerability.py --base <start> --lang en --out <a>        # and again with --seed
python average.py <mean> <a>/epoch-1 <b>/epoch-1 <c>/epoch-1
python distill.py --teacher <mean> --lang en --out <copy>
```

Leave out `--lang en` for a multilingual one, with `mMiniLMv2-L6-H384` as the base. All of it runs on 4 CPU cores and 8 to 12 GB
of memory; no GPU is needed.

In the multilingual runs, about a third of the questions are in another language than the statement. Without right
answers among those, the verifier declines about half of what memory knows when someone asks in another language.
About a quarter of the texts with a cut answer have two sentences, because a memory often names someone in the first
and goes on with "she" or "it".

**One run says little.** Two runs that differ only in `--seed` passed 1,732 and 1,755 of the 1,936 checks of the older
persona sets. Compare means of runs, and look at wrong answers and declined ones separately.

## The data

**Only what is in this table may go into a verifier**, also by way of a teacher: the answers of an older verifier carry over what it
learned from. Public data are in `open_data.py`.

| Part | Source | Licence |
| --- | --- | --- |
| The language models | `nreimers/MiniLMv2-L6-H384-distilled-from-BERT-Large` (English), `hotchpotch/mMiniLMv2-L6-H384` (multilingual), both by Microsoft | MIT |
| Statements with questions they answer and questions they only seem to answer | `answerability/{en,es,pt}.txt`, written for this | this repository's |
| The statements above in another language than their questions | `answerability/across.txt`, translated for this | this repository's |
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

`answerability/dev.txt`, `intent-dev.txt`, `phrases-dev.txt` and `banks-dev.txt` are for choosing between versions and are never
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
  `crates/agent-memory-testkit/tests/data/answerability`, which is sealed.
- `{N}` and `{M}` stand for names.
- Statement, then the questions it answers, then the questions it seems to answer but doesn't, separated by ` | `.
- In `intent.txt`, a new kind of wording needs a counterpart among the other kinds. When comparisons had two names in
  them and plain questions had one, every question with two names was read as a comparison.

## A thinner copy: `distill.py`

`distill.py` makes a verifier faster. It keeps all layers, removes attention heads and feed-forward neurons that the
others can best make up for, and trains what is left to give the answers of the model it started from.

```sh
python distill.py --teacher <verifier-v4.4-multilingual> --out <dir>
python distill.py --teacher <verifier-v4.4-multilingual> --start <dir> --seed 8 --out <second dir>
python distill.py --teacher <verifier-v4.2> --lang en --out <dir>
```

The first two make a multilingual copy from nothing. `verifier-v4.5-multilingual` took one step from the older thin copy instead,
`--start <verifier-v4.3-multilingual> --seed 9 --epochs 1`, 50 minutes and 12 GB of memory. The first 4,000 of its 8,879 steps copied
an earlier mean of runs, the rest v4.4.

`--checkpoint <file>` writes the state of the run every 1,000 steps and after each epoch. The same command goes on from there
after a restart.

It uses labels for one thing only. Shown a short phrase that names something ("folding bicycle"), v4.2 often misses the
statement about it, and sometimes finds support in one about something else. For the pairs made from
`answerability/phrases.txt`, written for this, the label counts and not the answer of v4.2. `phrases-dev.txt` only measures.

`transformers` can't load a model with fewer heads by itself; `thinned.py` can. **A thinner copy has its own weights, so it
needs its own read-out from [`tools/train-slots`](../train-slots/README.md).**
