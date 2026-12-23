# Training the verifiers

- `train.py` trains the five classes (`absent`, `supports`, `contradicts`, `context_only`, `supersedes`)
  up to `verifier-v4` and `verifier-v4.1-multilingual`.
- `answerability.py` continues from those two and gives `verifier-v4.2` and `verifier-v4.4-multilingual`.
  It teaches one distinction and one extra task:
  - a memory about the right thing that lacks what is asked for is no answer, and neither is one that says it
    about another thing of the same kind;
  - the pair `(query, "[intent]")` asks what kind of request the query is.

  In the multilingual run, about a third of the questions are in another language than the statement. Without right
  answers among those, the verifier declines about half of what memory knows when someone asks in another language.
  About a quarter of the texts with a cut answer have two sentences, because a memory often names someone in the first
  and goes on with "she" or "it".

```sh
python answerability.py --base <verifier-v4.1-multilingual> --out <dir>
python answerability.py --base <verifier-v4> --lang en --out <dir>
python average.py <out dir> <dir>/epoch-1 <another run>/epoch-1...

# verifier-v4.4-multilingual is the mean of these three:
python answerability.py --base <verifier-v4.1-multilingual> --out <a>
python answerability.py --base <verifier-v4.2-multilingual> --lr 2e-5 --out <b>
python answerability.py --base <verifier-v4.2-multilingual> --known --out <c>
```

They take about 30 minutes on 4 CPU cores and 7 GB of memory; no GPU is needed. `verifier-v4.2` is the mean of three runs, because
one English run alone was no better than `verifier-v4`. The three differ in the version of the examples.
`verifier-v4.2-multilingual`, a step on the way that was never published, is one run without pairs across languages.
Results: [v2.2 answerability](../../docs/plans/v2.2-answerability-results.md) and
[across languages](../../docs/plans/v2.2-across-languages.md).

**One run says little.** Two runs that differ only in `--seed` passed 1,732 and 1,755 of the 1,936 checks of the older
persona sets. Compare means of runs, and look at wrong answers and declined ones separately.

## Memories that lack the answer: `contrast.py`

`contrast.py` continues from `verifier-v4.3` and gives `verifier-v4.6` (English). It uses pairs that differ in one thing
only, whether the answer is there. `answerability/memories.txt` holds statements with questions that they answer and
questions that they only seem to answer, each of these with its answer: a sentence to add, the statement again with the
answer in it, or an optional part of the statement. A memory in training is a statement with some of those answers:

| Question | Memory | Label |
| --- | --- | --- |
| How big is the discount? | Ana promised Halvorsen a discount without asking. | absent |
| How big is the discount? | Ana promised Halvorsen a discount without asking. It is five percent. | supports |
| When did the pump stop? | The log shows that the pump stopped. | absent |
| When did the pump stop? | The log shows that the pump stopped at 03:40. | supports |

Both forms are needed. With added sentences only, a verifier learns to look for a second sentence and declines answers
that stand inside the first. Each open question must also come about as often with its answer as without it, or the kind
of question alone says "absent". Single sentences from SQuAD, each with a question that it answers and one that the next
sentence answers, add more of the same.

```sh
python contrast.py --base <verifier-v4.3> --out <a>
python contrast.py --base <verifier-v4.3> --out <b> --seed 12
python average.py <out dir> <verifier-v4.3> <a> <b>
```

One run answers fewer questions without knowing but also declines a few more of the known ones. The mean with the verifier
that it started from keeps most of the gain and loses nothing.

About 20 minutes on 4 CPU cores. `--checkpoint <file>` goes on after a restart. `answerability/banks-dev.txt` measures it the way Recall asks: every question with every
memory about its person. It is never trained on. [Results](../../docs/plans/v2.2-contrast.md).

## The data of `answerability.py` and `contrast.py`

| Part | Source | Licence |
| --- | --- | --- |
| Statements with questions they answer and questions they only seem to answer | `answerability/{en,es,pt}.txt`, written for this | this repository's |
| Statements with open questions and the sentences that answer them (English) | `answerability/memories.txt`, written for this | this repository's |
| Things of a kind, such as two rooms or two servers, with what is said about each | `answerability/siblings.txt`, written for this | this repository's |
| Pairs of dated events with the names people give them | `answerability/events.txt`, written for this | this repository's |
| The statements above in another language than their questions | `answerability/across.txt`, translated for this | this repository's |
| Things of a kind in three languages at once | `answerability/siblings-across.txt`, written for this | this repository's |
| Queries of every kind, 14 languages | `answerability/intent.txt`, written for this | this repository's |
| Paragraphs with the answer cut out, with another name in it, and unanswerable questions | SQuAD v2 (English) | CC BY-SA 4.0 |
| | `nunorc/squad_v1_pt` (Portuguese) | MIT |
| | SQAC, copy `avacaondata/sqac_fixed` (Spanish) | CC BY-SA 4.0 |
| | TyDi QA (9 languages) | Apache 2.0 |
| The question of one SQuAD with the text of another, matched by id | the English and Portuguese ones above | as above |
| | `ccasimiro/squad_es` v2 (Spanish, translated by machine) | CC BY 4.0 |
| Older data, so that nothing already learned is lost | `train.py`: SQuAD v2, MultiNLI, templates | mixed, see their cards |

`answerability/dev.txt`, `banks-dev.txt` and `intent-dev.txt` are for choosing between versions and are never trained on.
XQuAD (CC BY-SA 4.0) is only used to measure.

**`train.py` used XNLI for the multilingual verifiers up to v4.1, and XNLI allows non-commercial use only
(CC BY-NC 4.0).** `answerability.py` adds no more of it, but the later multilingual ones start from v4.1.

## Rules for new examples

- Write what teaches the general distinction. Don't copy a case from the persona histories or from
  `crates/agent-memory-testkit/tests/data/answerability`, which is sealed.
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
