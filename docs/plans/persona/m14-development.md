# M14 · What changed during development

The four [sealed histories](m14-independent.sha256) played no part in
the choices below. The 32 histories available through M13 were
development inputs. Any improvement on them is a regression result,
with no claim about new users or other languages.

## First decision about the model

The [reproducible Rust trainer](../../../tools/m14/README.md)
compares an inflection rule, a rule that recognizes derived words,
logistic regression and an 8-bit version of the regression. I rebuilt
the trainer independently and reproduced the checked-in weights.

| Method | True supports | Misses | False supports | True rejections | µs/pair |
| --- | ---: | ---: | ---: | ---: | ---: |
| Inflections | 192 | 192 | 0 | 2,560 | 3.659 |
| With derivations | 336 | 48 | 0 | 2,560 | 4.370 |
| Float | 336 | 48 | 0 | 2,560 | 8.190 |
| Signed 8-bit | 336 | 48 | 0 | 2,560 | 6.840 |

These are synthetic pairs using different names, objects and verbs
from training. The last column is one local replay of 294,400 calls
per method under contention. See the trainer for another timing run.
The decision rests on the identical outputs across all 128
possible settings of the seven binary features. The quantized
verifier could not improve a single decision over the derivation rule.
Only the symbolic version is on the default read path. Granite continues
to supply embeddings when enabled.

The separate 48-pair challenge is a clearer warning. All four methods
accepted all 16 embedded denials and missed all 32 passive or
different-root paraphrases. That is why the reader must establish
who did what and check assertion status before comparing the words.
A future model will need more informative inputs.

## Why the first integration was revised

With `db9b0f2` the four histories introduced for M13 went from
139 to 155 passes out of 176. The other 28 went from 1,211 to 1,169
out of 1,232. Pooling them gave 1,324/1,408, with 28 recoveries
and 54 regressions. All 25 previously exposed negative queries in the
M13 group stopped showing evidence. Positive requests lost support
when the reader could not establish the requested role or relation.
The gains on four histories alone gave the wrong impression of
aggregate progress.

The first development evidence matrix also found 57 newly failed
checks relative to M13, split across 25 attribute, 22 interval and
10 order cases. This was an exploratory build assembled during
integration. It is excluded from all paired comparisons. Requiring
agreement on an event's actor had discarded shared subjects in
questions about two activities, and a field request could lose the
name of the field. The next revision retained both.

A second development run at `adc2c03` scored 172, 172, 164 and 173
on the four ordinary splits in fit, confirm, heldout and audit order.
Both stores scored 1,887/1,920 on the development matrix, with three
recoveries and one regression from M13. All 960 required abstentions
passed. The 33 remaining misses were property questions.
This exposed other distinctions worth checking in isolation.

* An initial “when” asks for time. An embedded “when” can introduce
  an essential condition.
* A person's own statement can use “my” where the question uses a
  third-person possessive. Preserve the author and the topic.
* The subject of a reported condition is distinct from its reporter.
  Swapping either one must invalidate the match.
* A report for a numbered event may describe what happened during
  it. Both reports still have to identify the same occurrence.
* Asking how to apply a preference is a different task from asking
  which value someone prefers under a specific condition.

The final source is selected before scoring either version on the
four new histories. The same binary and input digests are retained
for positive results and failures.
