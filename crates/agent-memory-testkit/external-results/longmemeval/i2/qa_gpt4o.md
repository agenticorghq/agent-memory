# I2 QA confirmation with GPT-4o (reader and judge)

Run of 2026-12-03 on the same confirm half as I1 (252 questions), reader and judge
`gpt-4o-2024-08-06`, official template and judge, 95 % Wilson intervals. Cost about $11.83.

| Condition | Context | Overall | multi-session | temporal | preference | ss-user | ss-assistant | knowledge-update | abstention |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `i1_base` (E2 defaults) | 10 rounds, 6k | 79.0 | 71.6 | 71.6 | 60.0 | 94.3 | 93.1 | 87.2 | 93.3 |
| `i1_best` | 2 sessions + rounds, 16k | 83.3 | 73.1 | 82.1 | 66.7 | 97.1 | 93.1 | 89.7 | 86.7 |
| **`i2_best`** | dated facts + 2 sessions + rounds, 16k | **85.3** [80.4, 89.2] | **85.1** | 79.1 | 60.0 | 97.1 | 96.6 | 87.2 | 93.3 |
| `i2_facts` | dated facts only, about 1.4k | 67.1 [61.0, 72.6] | 70.1 | 64.2 | 60.0 | 88.6 | 34.5 | 74.4 | 80.0 |

Paired on the same questions (McNemar):

| Comparison | Fixed | Broke | Net | p |
| --- | ---: | ---: | ---: | ---: |
| `i2_best` vs `i1_best` | 22 | 17 | +5 (+2.0 pts) | 0.52 |
| `i2_best` vs `i1_base` | 28 | 12 | +16 (+6.3 pts) | **0.017** |

## Reading

- **Multi-session rose 12 points (73.1 to 85.1)**, above the 82 target: extracted facts let the reader
  combine and count across sessions. This was the I2 goal.
- **Temporal reasoning fell 3 points (82.1 to 79.1)**: about half the extracted events still carry
  the session date rather than the event date, and one block of dated notes at the top competes with
  the sessions' own dates. Preference (n = 15) and knowledge-update each lost one question; outdated
  and current facts both appear in the notes block when supersession did not link them.
- Overall **85.3 %** against 83.3 % for I1: +2.0 points, not significant on its own; against the E2
  defaults the cumulative gain of I1 + I2 is **+6.3 points, significant (p = 0.017)**.
- Facts alone are not enough (67.1 %): assistant-said questions need the raw sessions.
- Target of 88 % not reached. Next levers: event dating (prompt rule and validator check that an
  event's `valid_from` differs from the session date only when the text says so), per-fact items in
  chronological position instead of one block, supersession of outdated facts before packing, and a
  dedicated facts generator (the recall cap of 100 limits facts to about 52).
