# I3: reader-context evidence coverage (16k cap, facts at most 4,000 tokens)

Retrieval-scored questions. Cell: share of questions whose context holds ALL evidence turns / ALL evidence sessions, by text or facts (the figure that matters for the reader); in brackets, by text only; then facts per question and mean prompt tokens. Packing S2f:16000 as in I2 (2 whole sessions plus rounds). No LLM call; computed from the engine's rankings and facts (`lme_i3_eval.py`).


## fit half

| type | n | i2_best (I2: one notes block) | i3_f2 (F2 only: per-fact items, I2 facts) | i3_best (F2 + F4: per-fact items) | i3_day (F2 + F4: one dated item per day) |
| --- | ---: | ---: | ---: | ---: | ---: |
| ALL | 208 | 99.0 / 99.0 (93.3); 54 facts; 16048 tok | 99.0 / 99.0 (91.8); 54 facts; 16047 tok | 99.0 / 99.0 (91.3); 81 facts; 16047 tok | 99.0 / 99.0 (91.3); 108 facts; 16040 tok |
| single-session-user | 32 | 100.0 / 100.0 (100.0); 50 facts; 16039 tok | 100.0 / 100.0 (100.0); 50 facts; 16035 tok | 100.0 / 100.0 (100.0); 81 facts; 16030 tok | 100.0 / 100.0 (100.0); 108 facts; 16026 tok |
| single-session-assistant | 2 | 100.0 / 100.0 (100.0); 50 facts; 16094 tok | 100.0 / 100.0 (100.0); 50 facts; 16104 tok | 100.0 / 100.0 (100.0); 79 facts; 16115 tok | 100.0 / 100.0 (100.0); 108 facts; 16082 tok |
| single-session-preference | 15 | 100.0 / 100.0 (100.0); 38 facts; 16032 tok | 100.0 / 100.0 (100.0); 38 facts; 16050 tok | 100.0 / 100.0 (93.3); 81 facts; 16053 tok | 100.0 / 100.0 (93.3); 102 facts; 16030 tok |
| multi-session | 60 | 98.3 / 98.3 (83.3); 55 facts; 16048 tok | 98.3 / 98.3 (80.0); 55 facts; 16053 tok | 98.3 / 98.3 (80.0); 81 facts; 16042 tok | 98.3 / 98.3 (80.0); 108 facts; 16038 tok |
| temporal-reasoning | 63 | 98.4 / 98.4 (93.7); 61 facts; 16048 tok | 98.4 / 98.4 (92.1); 61 facts; 16046 tok | 98.4 / 98.4 (92.1); 81 facts; 16053 tok | 98.4 / 98.4 (92.1); 111 facts; 16042 tok |
| knowledge-update | 36 | 100.0 / 100.0 (100.0); 50 facts; 16059 tok | 100.0 / 100.0 (100.0); 50 facts; 16045 tok | 100.0 / 100.0 (100.0); 81 facts; 16055 tok | 100.0 / 100.0 (100.0); 107 facts; 16053 tok |

## confirm half

| type | n | i2_best (I2: one notes block) | i3_f2 (F2 only: per-fact items, I2 facts) | i3_best (F2 + F4: per-fact items) | i3_day (F2 + F4: one dated item per day) |
| --- | ---: | ---: | ---: | ---: | ---: |
| ALL | 211 | 96.7 / 97.6 (91.0); 52 facts; 16043 tok | 96.2 / 97.2 (90.0); 52 facts; 16044 tok | 96.2 / 97.2 (89.1); 81 facts; 16043 tok | 96.7 / 97.6 (89.6); 108 facts; 16049 tok |
| single-session-user | 32 | 100.0 / 100.0 (100.0); 43 facts; 16038 tok | 100.0 / 100.0 (100.0); 43 facts; 16037 tok | 100.0 / 100.0 (100.0); 81 facts; 16044 tok | 100.0 / 100.0 (100.0); 107 facts; 16040 tok |
| single-session-assistant | 3 | 100.0 / 100.0 (100.0); 40 facts; 16076 tok | 100.0 / 100.0 (100.0); 40 facts; 16104 tok | 100.0 / 100.0 (100.0); 82 facts; 16105 tok | 100.0 / 100.0 (100.0); 106 facts; 16097 tok |
| single-session-preference | 15 | 93.3 / 93.3 (86.7); 36 facts; 16028 tok | 93.3 / 93.3 (86.7); 36 facts; 16047 tok | 93.3 / 93.3 (86.7); 81 facts; 16044 tok | 93.3 / 93.3 (86.7); 103 facts; 16056 tok |
| multi-session | 61 | 91.8 / 95.1 (80.3); 55 facts; 16041 tok | 91.8 / 95.1 (82.0); 55 facts; 16044 tok | 91.8 / 95.1 (78.7); 81 facts; 16037 tok | 93.4 / 96.7 (80.3); 108 facts; 16040 tok |
| temporal-reasoning | 64 | 98.4 / 98.4 (92.2); 60 facts; 16058 tok | 96.9 / 96.9 (87.5); 60 facts; 16054 tok | 96.9 / 96.9 (87.5); 81 facts; 16045 tok | 96.9 / 96.9 (87.5); 111 facts; 16059 tok |
| knowledge-update | 36 | 100.0 / 100.0 (100.0); 49 facts; 16030 tok | 100.0 / 100.0 (100.0); 49 facts; 16026 tok | 100.0 / 100.0 (100.0); 82 facts; 16044 tok | 100.0 / 100.0 (100.0); 106 facts; 16049 tok |

## Facts alone, every retrieved fact (no cap), fit half

Share of questions whose retrieved facts cite ALL / ANY evidence turn, and facts per question: the I2 engine (before) against the facts generator `fg=300` (F4, after).

| type | n | before: all / any; facts | after: all / any; facts |
| --- | ---: | ---: | ---: |
| ALL | 208 | 93.3 / 98.6; 54.1 | 93.8 / 98.6; 108.2 |
| single-session-user | 32 | 96.9 / 96.9; 50.4 | 96.9 / 96.9; 108.5 |
| single-session-assistant | 2 | 100.0 / 100.0; 49.5 | 100.0 / 100.0; 107.5 |
| single-session-preference | 15 | 80.0 / 100.0; 38.5 | 86.7 / 100.0; 102.3 |
| multi-session | 60 | 93.3 / 98.3; 54.8 | 93.3 / 98.3; 107.5 |
| temporal-reasoning | 63 | 95.2 / 98.4; 61.5 | 95.2 / 98.4; 110.7 |
| knowledge-update | 36 | 91.7 / 100.0; 49.9 | 91.7 / 100.0; 107.1 |

## Facts alone, every retrieved fact (no cap), confirm half

Share of questions whose retrieved facts cite ALL / ANY evidence turn, and facts per question: the I2 engine (before) against the facts generator `fg=300` (F4, after).

| type | n | before: all / any; facts | after: all / any; facts |
| --- | ---: | ---: | ---: |
| ALL | 211 | 89.1 / 96.7; 52.0 | 91.0 / 98.1; 107.8 |
| single-session-user | 32 | 90.6 / 90.6; 43.1 | 96.9 / 96.9; 106.6 |
| single-session-assistant | 3 | 100.0 / 100.0; 40.0 | 100.0 / 100.0; 105.7 |
| single-session-preference | 15 | 73.3 / 86.7; 35.8 | 73.3 / 86.7; 103.4 |
| multi-session | 61 | 86.9 / 100.0; 54.7 | 88.5 / 100.0; 107.7 |
| temporal-reasoning | 64 | 89.1 / 96.9; 60.1 | 90.6 / 98.4; 110.6 |
| knowledge-update | 36 | 97.2 / 100.0; 48.8 | 97.2 / 100.0; 106.2 |

## Facts cap and format sweep (ALL types; F2+F4 facts; by text or facts: all turns, with text-only in brackets)

| format, cap (tokens) | facts per question (fit) | fit | confirm |
| --- | ---: | ---: | ---: |
| 2000 items | 40 | 98.6 (92.8) | 95.7 (90.0) |
| 3000 items | 61 | 99.0 (91.3) | 95.7 (89.6) |
| 4000 items | 81 | 99.0 (91.3) | 96.2 (89.1) |
| 5000 items | 101 | 98.1 (90.4) | 96.2 (88.6) |
| 6000 items | 108 | 98.1 (89.9) | 96.7 (88.6) |
| 8000 items | 108 | 98.1 (89.9) | 96.7 (88.6) |
| 4000 day | 108 | 99.0 (91.3) | 96.7 (89.6) |
| 6000 day | 108 | 99.0 (91.3) | 96.7 (89.6) |
