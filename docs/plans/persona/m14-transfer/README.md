# M14 · Where the lost answers went

**All 21 previously complete answers lost on LongMemEval-S had
every tagged evidence turn in the verifier's input.** Five questions
did not parse. For the other 16, the parser returned a plan and the
single-observation check rejected every candidate. None of the 21
reached the final context budget.

This is a fixed [engineering sample](../verification.md) from data
revision `98d7416c24c7`. It is separate from the [independent
histories](../m14-independent.md). No question from this analysis was
used to choose the reader or adjust its rules.

## Turn retrieval at ten

Run SQLite with Granite 384, hybrid retrieval, `k=20`, 1,000 tokens
and the ordinary question clock. Each group has five answerable
questions. A complete result contains every required turn in the
first ten. The sample measures retrieval. It does not evaluate the
downstream answer.

| Group | M13 complete | M14 complete | M14 empty rankings |
| --- | ---: | ---: | ---: |
| Single session, user | 5 | 0 | 5 |
| Single session, assistant | 5 | 0 | 5 |
| Single session, preference | 4 | 0 | 5 |
| Knowledge update | 5 | 2 | 3 |
| Multi-session | 4 | 3 | 1 |
| Temporal reasoning | 5 | 2 | 3 |
| **Total** | **28/30** | **7/30** | **22/30** |

Seven complete results and one partial result stayed at those levels.
One previously partial result became empty. Across the 30 questions,
mean turn recall fell from 0.9722 to 0.2500 and NDCG from 0.8302 to
0.2207. Positive token use fell from 29,016 to 8,089. Empty rankings
account for much of the drop. Eleven positive requests still consumed
tokens despite containing no ranked turn.

Two of five negative requests returned ranked turns, down from four.
A ranked turn on these requests is a warning signal. This metric
does not check all rendered content or claim a correct abstention.

## Diagnosis

The M13, original M14 and corrected M14 reports recorded checkout
prefixes `4a1fd5a`, `af95bfb` and `0108877`. In each case the app,
crate, protocol and Cargo files matched the corresponding pinned
reader at `c6ff401`, `88bab2b` and `92a84b2`. Both M14 reports agreed
on **all 35 full hybrid rankings**. A trace-only replay of the release
libraries and a separate instrumented source build also reproduced
all 35 rankings, including the empty ones.

For each of the 21 complete-to-empty losses the trace showed
71–88 ranked memories before selection. Counts alone cannot identify
the right turn. The isolated [instrumentation](observe.patch) also
checked coverage using the adapter's turn tags. It records only
in-process tag digests for a single call, then intersects them with
the evidence tags after the call has returned. A turn split across
multiple memories counts once. Presence requires a matching piece,
so the diagnostic cannot establish that its visible text contains
the entire answer.

| Stage on the 21 losses | Result |
| --- | ---: |
| Required turns represented before verification | 27/27 |
| After limiting to 24 memories and applying scope | 27/27 |
| Entering single-observation verification | 27/27 |
| Questions with a parsed proof request | 16/21 |
| Parsed requests with no accepted candidate | 16/16 |
| Requests retaining a selection or packing a memory | 0/21 |

All 22 answerable requests routed through single-observation
verification had empty rankings. The other eight went through the
time route and retained at least one turn. That association is
descriptive. It does not show that temporal logic works for the
other questions. Removing the lexical floor still gave 7/30 complete.

The next experiment should test how source text is represented and
matched. Measure whether the decisive clause survives chunking and
truncation, then vary paraphrase, speaker, object, negation and time
one at a time. Require a supported selection to survive all the way
to packing. Widening the shortlist alone would leave the observed
rejections unexplained. Returning everything would reintroduce the
unsupported evidence seen on the [wording controls](../m14-controls.md).

## Reproduce the diagnostic

Keep the two original `lme` report directories and a disposable copy
of the settled M14 stores from the [verification commands](../verification.md).
Use the same model and data. Apply the patch only to an exported
source tree. It adds a local test observer and an example. The example
checks the 35 question IDs, verifies that each store is settled and
compares every replayed ranking to its original before printing
counts. Neither production tracing nor the protocol is changed on
the branch.

```bash
set -euo pipefail
probe=$(mktemp -d)
git archive 92a84b2 | tar xf - -C "$probe"
patch_file="$PWD/docs/plans/persona/m14-transfer/observe.patch"
cp -a "$M14_LME/stores" "$probe/stores"
(
  cd "$probe"
  git apply --whitespace=error "$patch_file"
  cargo run --locked -p agent-memory-testkit --example coverage -- \
    "$LME_DATA" "$AGENT_MEMORY_MODEL_DIR" "$M13_LME" "$M14_LME" "$probe/stores"
) > "$probe/coverage.json"
jq '[.[] | select(.previously_complete and .empty)] |
    {lost:length, required:map(.required)|add, inspected:map(.inspected_hits)|add,
     parsed:map(.parsed)|add, rejected:map(.parsed_rejected)|add,
     selected:map(.selected)|add, packed:map(.packed)|add}' "$probe/coverage.json"
```

Use absolute paths for the data, model and report directories.
The emitted counts contain no question text or identifiers.
The temporary stores still hold the benchmark data. Keep them private.
