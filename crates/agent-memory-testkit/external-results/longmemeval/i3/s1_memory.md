# agent-memory-bench: suite S1 on the memory backend

The real embedder ran: the vector generator is on.

Steps are counted once per mode; `unsupported` means an operation this engine milestone does not build yet (not a failure); `skipped` steps belong to a later phase.

| Suite | Pass | Fail | Unsupported | Skipped |
| --- | ---: | ---: | ---: | ---: |
| S1 | 89 | 0 | 0 | 0 |
| **All** | **89** | **0** | **0** | **0** |

| File | Modes | Pass | Fail | Unsupported | Skipped | Schema |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| s01_temporal | settle, no_settle | 89 | 0 | 0 | 0 | valid |

## Metrics (evaluation §3)

| File | Metric | Value | Baseline | Delta | Gate | Verdict |
| --- | --- | ---: | --- | --- | --- | --- |
| s01_temporal | recall@k | 1.000 | - | - | - | reported |
| s01_temporal | ndcg@k | 0.897 | - | - | - | reported |
| s01_temporal | contradiction_leakage | 0.000 | - | - | <= 0 | pass |
| s01_temporal | history_recall | 1.000 | - | - | - | reported |
| s01_temporal | recall_steps_without_vectors | 26.000 | - | - | - | reported |

Metrics without data (every step that feeds them is unsupported or skipped) are omitted.

## Gates (evaluation §4; E1 exit: A1a-2, A1a-3, E1-1)

| Gate | Value | Threshold | Verdict | Note |
| --- | ---: | --- | --- | --- |
| rule recall (S1-S4, S11) | - | >= 1 | n/a |  |
| contradiction leakage, settle mode | 0.000 | <= 0 | pass |  |
| conflict precision (S2) | - | >= 1 | n/a |  |
| conflict recall (S2) | - | >= 1 | n/a |  |
| unresolved honesty (S2) | - | >= 1 | n/a |  |
| check completeness (S2 high fan-out) | - | >= 1 | n/a |  |
| S3: binary-code recall@50 >= 0.95 of exact at 100k | - |  | n/a | not run: needs the 100k bench corpus (moved to A1a-8) |
| S3: frequent-term shape on the pinned BEIR NQ subset | - |  | n/a | not run: the NQ subset is rebuilt by script on the bench runner, not committed |

## Failing steps (0)

