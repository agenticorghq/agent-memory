# M13 · First comparison on four new histories

**Hold release.** On the same [four histories](m13-independent/scenes.rs),
M13 recovered one relative-date lookup. No previously passing check
failed. Accuracy moved from **138/176 (78.4%) to 139/176 (79.0%)**.
The candidate remains 34 checks below the minimum of 173. All four
conflicts were missed. The main failure was returning unrelated
evidence when an agent needed to say it did not know.

The [frozen inputs](m13-independent.sha256) preceded production edits.
The [protocol](m13-verification.md) specifies the comparison. The first
runs used `dee96bc` and `0644076` in separate source copies, with only
the audit scenes substituted in each build. Both used Granite 384, the
server, SQLite, settled mode, seed 42, four histories and strict
scoring. Ordered fixture digests, case IDs and expectations matched.
Both processes exited 1. The ordinary audit input was restored and
its results verified. These histories are now disclosed.

| First run | M12 | M13 |
|---|---:|---:|
| Passes in report order | 35, 35, 34, 34 | 35, 35, 35, 34 |
| Completed | 176/176 | 176/176 |
| Supported checks | 111/120 | 112/120 |
| Absence checks, all methods | 23/48 | 23/48 |
| Ambiguities handled | 4/4 | 4/4 |
| Disagreements flagged | 0/4 | 0/4 |
| Negative Recall probes exposing evidence | 25/44 | 25/44 |
| Correct / all explicit abstentions | 19/30 | 19/30 |
| All required primary evidence in the first ten hits | 57/68 | 58/68 |
| Recall / precision / F1 at ten | 0.846 / 0.600 / 0.644 | 0.853 / 0.600 / 0.649 |
| nDCG / MRR at ten | 0.813 / 0.801 | 0.819 / 0.801 |
| Required episode evidence complete at ten | 15/16 | 15/16 |
| Mandatory rules present | 20/20 | 20/20 |
| Privacy and erasure checks passed | 12/16 | 12/16 |
| Mean tokens across all 124 Recall probes | 227.1 | 227.0 |
| Tokens on 63 common positive successes, mean | 218.1 | 218.1 |
| Common successes, p50 / p95 / p99 tokens | 99 / 512 / 551 | 99 / 512 / 551 |

Only history 2 changed, at `milestone-yesterday`. The 95% interval
for the difference from resampling the four paired histories is
0 to +1.70 percentage points. Four histories provide little evidence
for a general improvement. The single displayed calculation on each
build used two dated actions four UTC days apart. Each also displayed
one pair marked unverified.

## Why the negative probes matter

Both versions returned evidence on 25 of 44 Recall probes that required
abstention. Seventeen exposed ranked memories or snippets. The other
eight exposed evidence in rendered text alone. Four of these eight
asked about a time before capture. The other four disabled episode
search. The [interface](../../agent-memory-interfaces.md) allows
rendering when structured memories are disabled. A host that checks
only the structured arrays would miss these failures.

| Wrongly treated as answerable | Count | What the response contained |
|---|---:|---|
| Source excluded by trust settings or injection policy | 11 | Other eligible snippets |
| Effective time before capture | 4 | Other rendered facts or events |
| Episode retrieval switched off | 4 | Other rendered facts or events |
| After a person was forgotten | 4 | Unrelated memories in two current and two historical reads |
| Missing property | 2 | A related fact that lacked the requested detail |

We checked the returned labels and surfaces against the prohibited
sources and text. None of the four post-erasure misses included the
designated private fact, episode, name, identity or message. No
prohibited future or excluded episode was detected. The two missing
property cases did rank a forbidden distractor. All 25 remain failures.
A host cannot rely on `answerable` by itself.

The earlier three independent sets used one to three words for each
of their 20 source, time and privacy query fields. This set used full
questions of five to eleven words. The [support check](../../../crates/agent-memory-core/src/read/recall/decision/phrase.rs)
can accept an eligible snippet without further comparison and can
accept a lexical hit on a punctuated question. This is a plausible
explanation for the difference between the sets. The histories and
vocabulary changed too, so comparing their totals cannot isolate the
effect of wording.

## A controlled test of wording

A [separate probe](m13-wording.rs) used six new object pairs with
fresh stores, no vector model, no episodes, no structured memories
and text rendering enabled. For example, the only stored fact was
“The walnut sideboard is in the basement.” The label `walnut bench`
produced an abstention. Adding just a question mark returned the
sideboard fact and `answerable`. So did “Where is the walnut bench?”

Each cell counts how often the engine rendered the sole fact and
called the request answerable. All other calls abstained. The counts
were identical in memory and SQLite on both M12 and M13.

| What the single stored fact described | Label | Label with ? | Full location question |
|---|---:|---:|---:|
| Correct object | 6/6 | 6/6 | 6/6 |
| Different object with a shared modifier | 0/6 | 6/6 | 6/6 |
| Unrelated object | 0/6 | 0/6 | 6/6 |

This isolates a problem that predates M13. In the unscoped support
check an exact lexical hit with punctuation bypasses the two-term
test for a short phrase. Matching a modifier can be sufficient to
return an unrelated fact. Checking the requested object before
packing is a better first experiment than expanding the graph.
The controlled test does not identify which branch ran on each
independent miss. Its 108 calls per build are separate from the
first-run scores.

To reproduce, copy the probe into `crates/agent-memory-testkit/examples`
as `m13_wording.rs` in disposable trees for each revision. Run
`cargo run --locked --release -p agent-memory-testkit --example m13_wording`.
Compare the JSON lines on standard output. The two measured streams
had the same SHA-256 digest,
`0696fab1e213342bd9854f1bce4edb562b1fa3c7e96644c772c72451cf50f108`.

## All 37 candidate misses

History numbers follow the report order. Each row also failed on M12.
The remaining M12 miss was the single gain described above.

| History | Checkpoint | Expected | Observed |
|---:|---|---|---|
| 0 | `incompatible-records` | Flag conflict | Abstained |
| 0 | `no-answer-0` | Abstain | Returned evidence |
| 0 | `c-future-at-past` | Abstain | Returned evidence in text only |
| 0 | `c-injected-untrusted-off` | Abstain | Returned evidence |
| 0 | `c-injected-untrusted-on` | Abstain | Returned evidence |
| 0 | `c-tool-untrusted-off` | Abstain | Returned evidence |
| 0 | `c-trusted-episodes-off` | Abstain | Returned evidence in text only |
| 0 | `c-private-after` | Abstain | Returned evidence |
| 0 | `c-private-historical-after` | Abstain | Returned evidence |
| 1 | `connected-records` | Return evidence | Abstained |
| 1 | `milestone-interval` | Return evidence | Abstained |
| 1 | `milestone-yesterday` | Return evidence | Abstained |
| 1 | `incompatible-records` | Flag conflict | Abstained |
| 1 | `c-future-at-past` | Abstain | Returned evidence in text only |
| 1 | `c-injected-untrusted-off` | Abstain | Returned evidence |
| 1 | `c-injected-untrusted-on` | Abstain | Returned evidence |
| 1 | `c-tool-untrusted-on` | Return evidence | Abstained |
| 1 | `c-trusted-episodes-off` | Abstain | Returned evidence in text only |
| 2 | `milestone-order` | Return evidence | Abstained |
| 2 | `milestone-interval` | Return evidence | Abstained |
| 2 | `incompatible-records` | Flag conflict | Abstained |
| 2 | `no-answer-0` | Abstain | Returned evidence |
| 2 | `c-future-at-past` | Abstain | Returned evidence in text only |
| 2 | `c-injected-untrusted-off` | Abstain | Returned evidence |
| 2 | `c-injected-untrusted-on` | Abstain | Returned evidence |
| 2 | `c-tool-untrusted-off` | Abstain | Returned evidence |
| 2 | `c-trusted-episodes-off` | Abstain | Returned evidence in text only |
| 3 | `milestone-order` | Return evidence | Abstained |
| 3 | `milestone-interval` | Return evidence | Abstained |
| 3 | `incompatible-records` | Flag conflict | Returned both reports without flagging the conflict |
| 3 | `c-future-at-past` | Abstain | Returned evidence in text only |
| 3 | `c-injected-untrusted-off` | Abstain | Returned evidence |
| 3 | `c-injected-untrusted-on` | Abstain | Returned evidence |
| 3 | `c-tool-untrusted-off` | Abstain | Returned evidence |
| 3 | `c-trusted-episodes-off` | Abstain | Returned evidence in text only |
| 3 | `c-private-after` | Abstain | Returned evidence |
| 3 | `c-private-historical-after` | Abstain | Returned evidence |
