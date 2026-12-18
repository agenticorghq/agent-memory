# Independent persona evaluation

**M6 and M7 both passed 144/176 checks (81.82%).** A score of 173/176
was needed to reach 98%. Both strict runs exited with status 1. Each ran
all 176 checks with zero errors, blocks or unsupported operations. No
mandatory rule was missing. These are the first results on this split.

## Comparison

An independent author prepared [four scenarios](../../../crates/agent-memory-testkit/src/persona/audit/scenes.rs)
without the candidate's retrieval implementation. Commit `a3d964f` froze
the [inputs and scorer](m7-audit.sha256) before this comparison. The
baseline uses `9dfa012` with that evaluation patch. The candidate is
`9b62362`. The [verification checkpoint](m7-results.md) at `4d35587`
preceded disclosure. Neither engine was tuned or run again on this set.

Both runs used the SQLite server adapter, settled mode, the same real
Granite embeddings, no reranker, no archive preload, seed 42 and one
iteration. All four fixture hashes and the embedding model matched. The
[scoreboard](m7-scoreboard.json) records the first report hashes, build
identifiers, individual failures, ranked source IDs, changed answers and
metrics. See [reproduction](m7-reproduction.md) for the commands.

| Measure | M6 | M7 |
|---|---:|---:|
| Checks passed per profile, out of 44 | 35, 35, 36, 38 | 36, 36, 35, 37 |
| Answerable checks passed | 113/120 | 112/120 |
| Absence checks passed | 27/48 | 28/48 |
| Ambiguous / conflicting cases passed | 2/4 and 2/4 | 2/4 and 2/4 |
| Complete primary evidence at 10 | 61/68 | 60/68 |
| Precision / Recall / F1 at 10 | .3162 / .8971 / .4160 | .3015 / .8824 / .4013 |
| NDCG / MRR at 10 | .8398 / .8146 | .8251 / .7999 |
| Complete snippet evidence at 10 | 16/16 | 16/16 |
| Correct / explicit abstentions | 23/30 (76.67%) | 24/32 (75.00%) |
| Empty positive packs | 7 | 8 |
| Recall tokens, mean / median / p95 over 124 calls | 265.22 / 264 / 495 | 261.57 / 256 / 495 |

A smaller pack can reflect missing evidence. The two builds were correct
on the same 142 checks and both failed 30. Two wins and two losses explain
the flat score. All 256 ordered resamples of the four paired profiles give
a descriptive central 95% range of −2.27 to +2.27 percentage points for
the difference. Four authored profiles share structure. Neither this range
nor a check-level confidence interval supports a population accuracy claim.

## Where the 32 failures came from

| Category | M6 passed | M7 passed | M7 failure |
|---|---:|---:|---|
| Missing attributes | 0/12 | 1/12 | Eleven records shared a topic without giving the requested detail. |
| Hook relevance | 0/4 | 0/4 | An unrelated query returned other facts in each profile. |
| Source eligibility | 20/24 | 20/24 | Three disabled-episode and one disabled-untrusted query returned other facts. |
| Future evidence | 7/8 | 7/8 | One past query still claimed an answer from unrelated text. |
| Temporal | 26/32 | 25/32 | Five address checks, one relative date and one interval lost evidence. |
| Knowledge revision | 3/4 | 3/4 | A request for the earlier address returned an empty pack. |
| Ambiguity | 2/4 | 2/4 | The system picked a single answer status for two plausible alternatives. |
| Conflict | 2/4 | 2/4 | Incompatible channel counts and mutually exclusive access reports went unflagged. |
| Remaining categories | 84/84 | 84/84 | No failures in these categories. |

The remaining checks covered pack capacity (24), privacy and erasure (16),
prospective memory (16), preferences (12), hydration (4), facts (4),
hook sanitization (4) and multi-hop evidence (4). All 20 checks that
required a mandatory rule received it.

### Why negative requests need a second count

Four of the 48 absence checks call Context. All four passed. Of the 44
negative Recall calls, the [frozen scorer](../../../crates/agent-memory-testkit/src/persona/score.rs)
counted a nonempty ranked list or snippet list on **16 M6 and 15 M7**
calls. Eleven M7 results included an explicitly forbidden source. All
eleven were topical distractors in the missing-attribute probes. For
example, a note about the size of an audio file cannot establish its codec.
The remaining four structured injections were unrelated results for hook
queries. None of those four returned the forbidden hook outcome.

Five further calls on each build requested no structured memory list
and returned no episode snippets. They still reported `answerable` and
rendered unrelated facts. A separate inspection of the saved text found
a populated FACTS list on **21/44 M6 and 20/44 M7** negative Recall calls.
Those five already failed the status check. This additional measure does
not change the strict score. Preserve the distinction when evaluating
hosts that insert rendered text directly into prompts.

No forbidden future, excluded tool, erased or private content was observed
in these cases. The failures show a support problem. They do not prove
that a privacy boundary failed or establish that all privacy risks are
covered.

### What changed on individual requests

- **Correct abstention.** A note located cable ties inside a recorder
  case. M7 withheld the unsupported lock combination.
- **Correct clarification.** Two temporary timetables put the evening
  transfer in different places. The evidence ranking stayed the same.
  M7 marked the request ambiguous.
- **Lost clarification.** Two interviews used different rooms. Both
  records kept their ranks, but M7 declared the question answerable.
  The verb “reserved” matches “reserve” more directly than “booked”.
  That wording appears to have outweighed the missing interview qualifier.
- **Lost interval.** M6 supplied two dates for a question about elapsed
  days between pouring and sealing tile panels. M7 withheld both. The
  property check can require the word “gap” in one source even though
  the two dates together support a calculation.
- One more negative changed from `ambiguous` to `answerable`. Both
  decisions failed. The saved results establish the output differences.
  They do not contain a per-branch trace.

## Implications for deployment

Do not allow this score to authorize unattended profile updates. A host
needs to verify the requested detail against a cited source and ask for
clarification when several records fit. A rank or an `answerable` label
alone is insufficient.

The next evaluation should separate properties that require one source
from comparisons that require two. Test paraphrased actions independently
from qualifiers such as which interview, and test conflicts expressed as
incompatible values without explicit negation. Include rendered-only facts
in negative probes. Keep all existing scores fixed and reserve a new,
independently authored comparison before making a generalization claim.
