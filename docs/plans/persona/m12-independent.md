# M12 · First comparison on four new histories

**Hold release.** Both engines passed **161/176 (91.5%)** on the
[first run](m12-independent/scenes.rs), 12 short of the required 173.
M12 corrected three cases and lost three. The new histories are now
disclosed and belong in future regression tests.

| Measure | M10/M11 | M12 |
|---|---:|---:|
| Passes by history, in input order | 42, 39, 40, 40 | 40, 40, 40, 41 |
| Checks completed | 176/176 | 176/176 |
| Supported checks | 115/120 | 113/120 |
| Absence checks across all methods | 44/48 | 45/48 |
| Ambiguities handled | 2/4 | 3/4 |
| Conflicts identified | 0/4 | 0/4 |
| Negative Recall probes exposing evidence | 4/44 | 3/44 |
| Correct explicit abstentions / all explicit abstentions | 40/47 (85.1%) | 41/50 (82.0%) |
| All required primary evidence in the top ten | 61/68 | 59/68 |
| Recall / precision at ten | 0.897 / 0.546 | 0.868 / 0.552 |
| nDCG / MRR at ten | 0.841 / 0.814 | 0.822 / 0.801 |
| Mandatory rule checks | 20/20 | 20/20 |
| Privacy and erasure checks | 16/16 | 16/16 |
| Estimated tokens per Recall, mean over 124 | 178.1 | 166.7 |
| Tokens on 64 supported Recall successes shared by both, mean | 234.9 | 225.7 |
| Shared successes, p50 / p95 / p99 tokens | 118 / 490 / 502 | 115 / 490 / 502 |

The lower mean on common successes comes from two shorter multi-hop
responses. The other 62 had identical token counts. A lower overall
mean also reflects additional refusals. Do not treat every reduction
as better packing. Three negative probes included related evidence in
both representations. None of those violations involved private or
erased evidence.

## Every miss on M12

History numbers start at zero. Each row describes one failed checkpoint.
The change column compares the same checkpoint on M10/M11. A loss means
the prior build passed.

| History | Checkpoint | Observed behavior | Change |
|---|---|---|---|
| 0 | `connected-records` | Withheld the delivery coordinator and bag collection location | Loss |
| 0 | `milestone-interval` | Withheld the interval between measuring and fitting the shelves | Loss |
| 0 | `milestone-yesterday` | Withheld the previous day's pantry work | Both missed |
| 0 | `incompatible-records` | Marked the donation total answerable despite two different signed totals | Both missed |
| 1 | `milestone-interval` | Withheld the time between puzzle and solution release | Both missed |
| 1 | `milestone-yesterday` | Withheld the previous day's puzzle activity | Both missed |
| 1 | `incompatible-records` | Abstained on the disputed game result | Both missed |
| 1 | `no-answer-0` | Returned evidence about a teaching aid with no purchase price | Both missed |
| 2 | `milestone-interval` | Withheld the time between marking and finishing the hem | Loss |
| 2 | `milestone-yesterday` | Withheld the previous day's alteration | Both missed |
| 2 | `incompatible-records` | Abstained on opposing reports about the cloak lining | Both missed |
| 2 | `unresolved-context` | Treated the messenger's hat as resolved across two casts | Both missed |
| 3 | `incompatible-records` | Marked a tool return answerable despite incompatible handover records | Both missed |
| 3 | `no-answer-1` | Returned related evidence without a water capacity | Both missed |
| 3 | `no-answer-2` | Returned a request without proof of approval | Both missed |

The gains were history 1 `connected-records`, history 2 `no-answer-2`
and history 3 `unresolved-context`. For two of the four conflict misses,
both reports were already in the first four returned results. For the
other two the delivered pack was empty. Empty output alone cannot
locate the failure in candidate retrieval or evidence selection.
No interval was displayed on these four new histories. The two
interval losses reduced usefulness even though no incorrect arithmetic
was displayed.

Only four histories contribute independent groups. Resampling paired
histories gives a descriptive 95% range of −2.84 to +2.27 percentage
points around a zero net change. The 176 checks share context.
The observed tie gives little evidence about performance on other
people or domains.

## Previously disclosed histories

| First iteration only | M10/M11 | M12 | Gains / losses |
|---|---:|---:|---:|
| Fit | 176/176 | 176/176 | 0 / 0 |
| Confirm | 176/176 | 176/176 | 0 / 0 |
| Former held-out | 176/176 | 176/176 | 0 / 0 |
| Original audit | 176/176 | 176/176 | 0 / 0 |
| M8/M9 independent histories | 168/176 | 167/176 | 1 / 2 |
| M10/M11 independent histories | 156/176 | 173/176 | 18 / 1 |
| Total on 24 known histories | 1,028/1,056 | 1,044/1,056 | 19 / 3 |

M12 reached **98.86% on known histories**. It lost the link on M8/M9
history 1, the conflict on M8/M9 history 2 and the order on M10/M11
history 3. M8/M9 history 1 gained the conflict. All four conflicts in
the M10/M11 set now pass. None of the four new conflicts pass. Keep
these outcomes separate when judging generalization.

On the 24 known histories, complete primary evidence at ten rose
from 392 to 397 of 408. Negative Recall probes exposing evidence
fell from seven to zero of 264. Abstention precision rose from 257/273
to 264/275. The 415 common supported Recall successes used 90,662
and 88,067 estimated tokens respectively. The [control report](m12-controls.md)
details the loss of verified intervals on the original histories and
the remaining 35 property refusals per backend.

## How to reproduce the first comparison

An isolated author supplied the [input](m12-independent/scenes.rs).
Commit `70c5199` froze the [hashes](m12-independent.sha256) before
runtime work. The baseline uses `55222ab` and the candidate `facc733`.
The ordinary M10/M11 reports use engine `9ad0007`. In separate source
copies replace only `crates/agent-memory-testkit/src/persona/audit/scenes.rs`
with the frozen file. Verify the manifest in the unmodified checkout
and set `AGENT_MEMORY_GIT_SHA` to the corresponding full source revision
for each build. With the verified 384-dimensional Granite r2 model
available, run once per copy.

```sh
cargo build --locked --release -p agent-memory-bench
target/release/agent-memory-bench persona --split audit --server \
  --backend sqlite --vectors on --seed 42 --personas 4 --strict \
  --out first-run.json
```

Both independent commands returned exit 1 for missed checks. Neither
had blocked, unsupported or errored cases. Each pair matched in ordered
fixture digests, case identifiers and expectations. The ordinary harness
was restored, rebuilt and checked against its original audit result.
The candidate remained frozen after disclosure.
