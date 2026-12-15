# M16 passage relevance

This experiment ranks eligible passages for their likelihood of carrying
an answer to a question. Use the score for comparison. Source eligibility,
attribution, scope and evidence for a factual answer need independent checks.
Both learned cutoffs admit adversarial unanswerable questions.

## Reproduce

Run from the repository root with Python 3.11 or later and Rust on `PATH`.
Set `squad_dir` to a directory containing the pinned SQuAD 2.0 files.
The preprocessor checks both SHA-256 digests from the evaluation plan.
[SQuAD 2.0](https://rajpurkar.github.io/SQuAD-explorer/) · [Evaluation plan](../../docs/plans/persona/m16-plan.md)

```bash
set -euo pipefail
squad_dir=/path/to/downloads
m16_fit_dir=$(mktemp -d)
rustc --edition 2021 -O tools/m16/trainer.rs -o "$m16_fit_dir/trainer"
python3 tools/m16/prepare.py "$squad_dir/train-v2.0.json" train |
  "$m16_fit_dir/trainer" fit "$m16_fit_dir/weights.rs"
cmp "$m16_fit_dir/weights.rs" crates/agent-memory-core/src/read/recall/decision/relevance/weights.rs
python3 tools/m16/prepare.py "$squad_dir/dev-v2.0.json" dev |
  "$m16_fit_dir/trainer" eval "$m16_fit_dir/weights.fit"
rustc --edition 2021 --test tools/m16/trainer.rs -o "$m16_fit_dir/test"
"$m16_fit_dir/test"
"$m16_fit_dir/trainer" bench
```

The Python step uses simple sentence boundaries and writes grouped candidates
to a pipe. Each question gets all sentences within the byte limit in its
source paragraph. A sentence is positive when it contains an entire
annotated answer with matching offsets. All other sentences compete as
negatives. Questions with no in-bounds positive passage remain in the
retrieval denominator. The split uses the first eight bytes of SHA-256
over each article title, interpreted as a big-endian integer modulo five.
Bucket zero is reserved for calibration.

| Split | Articles | Questions | Answerable | Impossible | Candidate pairs | Positive pairs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fit | 346 | 99,653 | 67,061 | 32,592 | 488,117 | 65,112 |
| Calibration | 96 | 30,666 | 19,760 | 10,906 | 153,923 | 19,222 |
| External dev | 35 | 11,873 | 5,928 | 5,945 | 61,516 | 6,227 |

Article titles in the external dev set were disjoint from all 442 training
articles. We ran dev after fixing the coefficients and both operating points.
All features come from question and passage text. The fit uses no memory
readers, persona fixtures or benchmark questions.

## Model

The [shared feature extractor](../../crates/agent-memory-core/src/read/recall/decision/relevance.rs)
scores exact and lightly stemmed word coverage, coverage weighted by word
length, passage match density, order, local phrases, and the shortest window
containing the matched query words. Other features measure nearby novel
words, possible answer types, missing proper nouns and numbers, negation
disagreement, and input lengths in words. Products allow novelty to carry
different weight at different levels of coverage or order. The trainer fits
logistic regression over these 19 features with fixed full-batch Adam
updates and L2 regularization. Fit loss gives half of its total weight to
answer-bearing passages and one quarter each to negatives from answerable
and impossible questions, distributed evenly over represented questions
within each set.

The 20 f32 coefficients occupy 80 bytes. Scoring uses at most 384 question
bytes and 48 tokens, and 400 passage bytes and 120 tokens. Inputs beyond
the limits and pairs with no shared content stem score zero. Processing
never fetches a model or calls a remote service. An optimized run on an
AMD EPYC 9V74 took 2.59 µs per pair across 400,000 calls over two fictional
pairs. This measures the extractor and scorer in isolation.

## Operating points and comparisons

Exact and stem overlap are the fractions of content words in the question
that match within the passage. For top-one ranking, equal scores break by
sentence order. Each method uses its own training calibration cutoff.
The strict cutoff admits at most 5% of impossible questions in calibration.
The recall floor retains at least 95% of answer passages among the
calibration candidate pairs. A score at the cutoff passes. In particular,
the exact-overlap floor of zero admits every question with any valid
candidate.

| Calibration | Cutoff | Correct top passage accepted | Wrong top passage accepted | Impossible accepted | Positive passages retained |
| --- | ---: | ---: | ---: | ---: | ---: |
| Exact, strict | 0.8571429 | 2,182 | 117 | 485 | 2,192 |
| Stem, strict | 0.90000004 | 2,726 | 140 | 545 | 2,743 |
| Learned, strict | 0.93415076 | 2,657 | 138 | 545 | 2,671 |
| Exact, recall floor | 0.0 | 14,674 | 4,993 | 10,812 | 19,222 |
| Stem, recall floor | 0.14285715 | 14,903 | 4,510 | 10,602 | 18,347 |
| Learned, recall floor | 0.20339417 | 15,178 | 4,246 | 10,563 | 18,261 |

| External dev | Correct top passage accepted | Wrong top passage accepted | Impossible accepted | Positive passages retained |
| --- | ---: | ---: | ---: | ---: |
| Exact, strict | 844 | 24 | 396 | 850 |
| Stem, strict | 1,050 | 37 | 427 | 1,059 |
| Learned, strict | 964 | 43 | 403 | 983 |
| Exact, recall floor | 4,704 | 1,133 | 5,859 | 6,227 |
| Stem, recall floor | 4,734 | 1,040 | 5,789 | 5,896 |
| Learned, recall floor | 4,795 | 975 | 5,776 | 5,882 |

The two rightmost question outcomes have separate denominators. Wrong top
passages come from answerable questions. Impossible questions have no
annotated answer. On external dev the learned strict cutoff accepted
403/5,945 impossible questions (6.78%), above the 5% calibration target.
The recall floor retained 5,882/6,227 positive passages (94.46%) and accepted
5,776/5,945 impossible questions (97.16%). Applying the strict cutoff also
withheld more correct top results than the stem cutoff did on both splits.

| Ranking before cutoff | Exact | Stem | Learned |
| --- | ---: | ---: | ---: |
| Calibration correct top passage (19,760 answerable) | 14,674 | 14,948 | 15,220 |
| External dev correct top passage (5,928 answerable) | 4,704 | 4,742 | 4,806 |
| Calibration strict challenge wins (5,746 contested) | 0 | 744 | 1,790 |
| External dev strict challenge wins (1,366 contested) | 0 | 198 | 469 |

The challenge includes questions where at least one distractor has exact
coverage at least as high as every answer passage. A win requires a strictly
higher score on an answer passage than on every such distractor. On dev
the learned ranker retrieved 64 more correct top passages than stem
overlap and scored a correct passage strictly above the high-overlap
distractor on 271 more contested questions.

## Observed failure modes

Of 5,928 answerable dev questions, 5,726 had a complete annotated answer
in a sentence that reached the scorer. For another 134, none of those
answer passages shared a content stem with the question. A lexical scorer
can miss paraphrases, and sentence segmentation and size limits can
remove an answer before scoring.

For the fictional question *Where did Cora catalog the lanterns with Ada?*,
*Cora will catalog the lanterns with Ada at Harbor Annex* scored 0.97049
and *Cora did not catalog the lanterns with Ada at Harbor Annex* scored
0.94865. Both pass the strict cutoff. Even the direct past-tense answer
with *catalogued* scored only 0.90852. These scores illustrate why
future plans, negation, actor swaps and alternate spellings need checks
outside the ranker. SQuAD measures selection among encyclopedia sentences.
The results give no estimate of factual safety on personal histories.
