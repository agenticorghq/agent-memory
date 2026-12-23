# Results on the third blind set

[The set and its rules](v22-blind-3/README.md) were committed as `1b530d9` and `74bffec` before the first run. One block per scored
build; each candidate is scored once. Add a finished candidate below the baseline, also when it is worse. Totals can't be compared
with the older sets: this one has far more questions without an answer.

**Baseline:** `74bffec`, whose engine is `main` at `2ae32c9`. Only `verifier-v4` and `verifier-v4.1-multilingual` can be installed today.
"No answer" counts questions answered although memory has no answer. "Found" counts known facts for which Recall returned the right memory.

| Verifier, verify on read | Passed of 352 | No answer, all 128 | Declined of 208 known | Ordinary, no answer (80) | Same language: found of 32, no answer of 16 | Another language: found of 64, declined, no answer of 32 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `verifier-v4` | 201 | 61 | 24 | 31 | 24, 12 | 12, 12, 18 |
| `verifier-v4.2` | 199 | 69 | 24 | 34 | 21, 11 | 17, 13, 24 |
| `verifier-v4.3` | 201 | 69 | 18 | 33 | 22, 12 | 17, 11, 24 |
| `verifier-v4.1-multilingual` | 184 | 94 | 26 | 58 | 25, 14 | 24, 18, 22 |
| `verifier-v4.2-multilingual` | **216** | 75 | 24 | 49 | 31, 9 | 28, 18, 17 |
| `verifier-v4.3-multilingual` | 212 | 74 | 29 | 51 | 31, 9 | 23, 21, 14 |
| none (verify on read off), any of the six | 192 to 195 | 128 | 0 | 80 | 31 or 32, 16 | 51 to 53, 0, 32 |

- **Ordinary questions without an answer are still answered often**: 31 to 34 of 80 with the English verifiers, 49 to 58 with the
  multilingual ones. The second set had only 24 such questions, of which v4.3 answered 7 and 14.
- **Multilingual v4.2 is better than v4.1 by the rule of this set**: 75 instead of 94 questions without an answer are answered and 32 more checks
  pass (49 won, 17 lost, which is not luck). For the ordinary ones alone 12 were won and 3 lost (luck gives that in 4 of 100 cases).
- **English v4.2 and v4.3 are not better than v4** here: they answer 8 more questions without an answer and pass as many checks. Most of that is
  questions across languages, which these verifiers were not made for; on the ordinary ones the gap of 2 to 3 is what luck gives. The second set also showed no fewer wrong
  answers for them. What they gain is fewer lost preferences.
- **The thinner v4.3 is as good as the v4.2 it copies**, for both kinds: every gap is one that luck gives.
- **Across languages Recall finds the right memory for 23 to 28 of 64 known facts** with the multilingual verifiers. Asked in the memory's own language,
  they find 25 to 31 of 32 of the same facts, so it is the language and not the question. About half of the loss is declined, the
  rest answered with other memories only.
- **The verifier is most of that loss, not all of it**: without it, 11 to 13 of the 64 are not found either, against at most 1 of 32 in the same language.
- **Limits:** gaps of a few checks can be luck, more so for single directions (16 checks each; `table.py` prints them).
  The texts are by language models, and no native speaker has read them.

The reports without texts are in the project's shared folder, `blind-set-3/base-74bffec`; `table.py` reads them, so a candidate can be compared
check by check. They can be made again: a build gives the same counts on every run.

## Related memories after the answer (AM-ADR-134)

`716245c`: the same verifiers, but a Recall that answers now returns the other candidates too, after the answer. Scored once, after the change was final.

| Verifier, verify on read | Passed of 352 | No answer, all 128 | Declined of 208 known | Ordinary, no answer (80) | Same language: found of 32, no answer of 16 | Another language: found of 64, declined, no answer of 32 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `verifier-v4.3` | 213 | 69 | 18 | 33 | 22, 12 | 24, 11, 24 |
| `verifier-v4.3-multilingual` | 229 | 74 | 29 | 51 | 31, 9 | 36, 21, 14 |

12 and 17 more checks pass and none is lost. Which questions are answered and which are declined did not change, only what comes with an
answer: 7 and 13 of the checks won are facts in another language, where the right memory was a candidate but not the one picked. More memories
make "found" easier to reach, so compare later candidates with these rows and not with the baseline. Verify on read off is unchanged.

## Multilingual verifiers trained across languages

`76c334c` with `main` at `1046518`: [`verifier-v4.4-multilingual` and its thinner copy v4.5](../v2.2-across-languages.md), which take the place of the
multilingual v4.2 and v4.3. Scored once, after all choices were made. The older two were run again on `1046518` for the comparison.

| Verifier, verify on read | Passed of 352 | No answer, all 128 | Declined of 208 known | Ordinary, no answer (80) | Same language: found of 32, no answer of 16 | Another language: found of 64, declined, no answer of 32 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `verifier-v4.2-multilingual` | 230 | 75 | 24 | 49 | 31, 9 | 39, 18, 17 |
| `verifier-v4.4-multilingual` | **235** | 73 | 17 | 38 | 30, 12 | 43, 12, 23 |
| `verifier-v4.3-multilingual` | 229 | 74 | 29 | 51 | 31, 9 | 36, 21, 14 |
| `verifier-v4.5-multilingual` | **235** | 75 | 16 | 41 | 29, 11 | 43, 11, 23 |
| the published ones and the English ones, again on this build: | | | | | | |
| `verifier-v4.1-multilingual` | 206 | 94 | 26 | 58 | 27, 14 | 35, 18, 22 |
| `verifier-v4` | 228 | 61 | 24 | 31 | 25, 12 | 33, 12, 18 |
| `verifier-v4.2` | 208 | 69 | 24 | 34 | 21, 11 | 22, 13, 24 |
| `verifier-v4.3` | 213 | 69 | 18 | 33 | 22, 12 | 24, 11, 24 |

- **Known facts asked in another language are declined about half as often** (21 to 11 for the thinner copy). In return more questions across languages get an answer
  although memory has none, now about as many as in the memory's own language.
- **Ordinary questions without an answer: 11 and 10 fewer get an answer** (12 won and 1 lost, 10 won and none lost), which is not luck.
- All 128 together did not get better, so by the rule of this set the gain is in what is known, not in fewer wrong answers.
- **Against the published `verifier-v4.1-multilingual`** 53 checks are won and 24 lost with the thinner copy, which is not luck.
- **The English v4.2 and v4.3 lost across languages against v4** (4 won and 21 lost, 7 won and 22 lost), and are level with it everywhere else. Who asks in several
  languages should take a multilingual one: v4.5 is level with v4.3 within one language and wins 29 and loses 9 across.
- The training examples were compared with this set before the last training run. None was too close; three mildly similar ones were
  removed, but one of the three averaged runs had already seen them.

## Verifiers from data that anyone may use

[`verifier-v5` and `verifier-v5-multilingual`](../v2.2-open-checkers.md), trained from the start again without data for non-commercial use. They replace all verifiers above.
Each was scored once, next to the one whose place it takes, in the same build: English on `0a78b6e`, the full-size multilingual one on `4ebfc50`, its thinner copy on `5c91ba7`.

| Verifier, verify on read | Passed of 352 | No answer, all 128 | Declined of 208 known | Ordinary, no answer (80) | Same language: found of 32, no answer of 16 | Another language: found of 64, declined, no answer of 32 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `verifier-v4.5-multilingual` | 235 | 75 | 16 | 41 | 29, 11 | 43, 11, 23 |
| `verifier-v5-multilingual` before it was made thinner | **252** | 52 | 18 | 29 | 29, 8 | 42, 10, 15 |
| `verifier-v5-multilingual` | **263** | **50** | 15 | 28 | 29, 8 | 45, 10, 14 |
| `verifier-v4.3` (English) | 213 | 69 | 18 | 33 | 22, 12 | 24, 11, 24 |
| `verifier-v5` (English) | 212 | 65 | 25 | 30 | 22, 14 | 21, 16, 21 |

Some training texts turned out to be close to questions of this set after a verifier had learned from them. So the results are counted three times: all checks, without the ones that a close
text touches, and also without the doubtful ones. Passed, answered without knowing, declined:

| Verifier | All: of 352, 128, 208 | Without close ones: of 336, 122, 199 | Without doubtful ones too: of 253, 95, 145 |
| --- | --- | --- | --- |
| `verifier-v4.5-multilingual` | 235, 75, 16 | 223, 73, 15 | 165, 59, 10 |
| `verifier-v5-multilingual` before it was made thinner | 252, 52, 18 | 240, 51, 16 | 172, 46, 12 |
| `verifier-v5-multilingual` | **263, 50, 15** | 251, 49, 13 | 183, 44, 11 |
| `verifier-v4.3` | 213, 69, 18 | 202, 68, 17 | 150, 52, 13 |
| `verifier-v5` | 212, 65, 25 | 203, 64, 22 | 150, 49, 16 |

- **The multilingual one is clearly better than v4.5** (41 won and 13 lost), with or without the questions that a training text comes close to. Ordinary questions without an answer: 41 to 28 of 80.
- **English v5 is level with v4.3** (35 won and 36 lost). By the rule set beforehand it misses the first place by one check. It is the English one all the same, because v4.3 can't be published.
- **The multilingual one is as good as the English one on English.** Leaving out the two groups about languages (208 checks), the multilingual v5 fails 45, the English v5 52 and v4.3 53.
