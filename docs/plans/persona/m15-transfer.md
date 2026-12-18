# M15 · Conversation retrieval on the public sample

**One additional question retrieved its target turn.** The new result
carries `conversation_context_only`. The user had named a preferred
brand for a type of product. That is a relevant lead when asked about
a particular pair they own. It cannot establish the brand of that pair.
The number of complete rankings without this warning stayed at seven.

## Results

The [procedure](m15-verification.md) uses the same [35 previously
inspected questions](m14-transfer/README.md) at every revision. Each
version ingested the data afresh. With SQLite, Granite 384, hybrid
retrieval, `k=20` and 1,000 tokens, we counted how many questions had
every tagged target turn among the first ten. The sample measures
retrieval. It does not score answer correctness.

| Answerable questions | M14 `b819dde` | M15 `ae9e0d1` | M15 empty rankings |
| --- | ---: | ---: | ---: |
| Single session, user | 0/5 | 1/5 | 4 |
| Single session, assistant | 0/5 | 0/5 | 5 |
| Single session, preference | 0/5 | 0/5 | 5 |
| Knowledge update | 2/5 | 2/5 | 3 |
| Multi-session | 3/5 | 3/5 | 1 |
| Temporal reasoning | 2/5 | 2/5 | 3 |
| **Complete** | **7/30** | **8/30** | **21** |

* All 34 other rankings were identical, including the one partial
  multi-session result. Macro turn nDCG at ten moved from 0.2207 to
  0.2540. Tokens across the 30 positive requests went from 8,089 to
  8,211. The new result used 122 tokens.
* Two of five unanswerable requests still returned memories on each
  build. Neither had the context warning. A nonempty ranking is a
  reason to inspect those responses. It does not establish that the
  downstream agent would invent an answer.
* The first M15 pilot (`256aedd`) tied M14 on complete coverage.
  Subsequent pilots (`365b22d` and `a4ef046`) and the reviewed build
  each retrieved eight full sets. These questions informed development.
  The result cannot estimate performance on unseen conversations.

## Controls

Both stores scored 1,887/1,920 on the evidence matrix, identical case
by case to M14 after correcting the five development losses. All 192
requested date projections on each store were correct. The 108
[alternate wording checks](m13-wording.rs) were byte-identical to
M14. All 36 supported requests returned an answerable result.
All 72 unsupported requests abstained with no target displayed.

The fixed matrix and wording controls still leave 21 answerable public
requests with no target or distractor turn in the ranking. The biggest
gaps are assistant history and preferences. For either, inspect the
speaker, statement and missing relation at the verifier before
widening selection. A preference, a suggestion and an observed action
make different claims even when they use the same nouns.
