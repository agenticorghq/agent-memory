# Many clients on 1M memories (2026-12-30)

"Before" is `main` at 7f8f527. "Now" lets waiting Recalls go in the order they came, picks the nearest codes in one pass, and has six connections for each store. "Now, four connections" is the same with four, as before.
Machine, models and settings as in the [README](README.md), `--clients 4,5,6,8`, 100 questions for one client and 95 for several. The builds took turns, and times and processor time are means of four rounds.
An unchecked answer costs less processor time, so a row with many of them looks cheaper.

## With the answer check, 4 cores

| Clients | Build | p50 ms | p95 ms | p99 ms | Unchecked in each round | Processor ms |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | before | 62 | 91 | 117 | 0, 0, 0, 0 | 135 |
| 1 | now, four connections | 57 | 82 | 97 | 0, 0, 0, 0 | 128 |
| 1 | now | 58 | 80 | 97 | 0, 0, 0, 0 | 128 |
| 4 | before | 146 | 216 | 242 | 0, 0, 0, 0 | 129 |
| 4 | now, four connections | 139 | 207 | 236 | 1, 0, 0, 0 | 122 |
| 4 | now | 128 | 178 | 209 | 0, 1, 0, 0 | 120 |
| 5 | before | 180 | 242 | 263 | 2, 3, 6, 3 | 124 |
| 5 | now, four connections | 172 | 230 | 257 | 1, 1, 2, 1 | 122 |
| 5 | now | 158 | 214 | 253 | 3, 5, 3, 2 | 121 |
| 6 | before | 212 | 264 | 312 | 12, 21, 16, 16 | 117 |
| 6 | now, four connections | 205 | 244 | 264 | 3, 5, 8, 4 | 117 |
| 6 | now | 184 | 237 | 266 | 3, 8, 13, 6 | 116 |
| 8 | before | 227 | 344 | 461 | 38, 41, 43, 36 | 101 |
| 8 | now, four connections | 228 | 257 | 310 | 24, 22, 37, 33 | 98 |
| 8 | now | 223 | 264 | 308 | 27, 26, 18, 24 | 106 |

## Without, 4 cores

"Before" with 1 client is not comparable: it ran first, when the file was not in memory yet. In the runs before, both took the same within 2 ms.

| Clients | Build | p50 ms | p95 ms | p99 ms | Unchecked in each round | Processor ms |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | before | 83 | 128 | 146 | – | 74 |
| 1 | now, four connections | 36 | 56 | 85 | – | 60 |
| 1 | now | 36 | 57 | 63 | – | 59 |
| 4 | before | 77 | 116 | 138 | – | 63 |
| 4 | now, four connections | 77 | 118 | 138 | – | 63 |
| 4 | now | 69 | 103 | 118 | – | 64 |
| 5 | before | 101 | 144 | 177 | – | 64 |
| 5 | now, four connections | 95 | 127 | 153 | – | 60 |
| 5 | now | 85 | 124 | 136 | – | 63 |
| 6 | before | 112 | 176 | 209 | – | 62 |
| 6 | now, four connections | 113 | 153 | 168 | – | 62 |
| 6 | now | 103 | 145 | 190 | – | 64 |
| 8 | before | 147 | 230 | 302 | – | 62 |
| 8 | now, four connections | 154 | 200 | 224 | – | 62 |
| 8 | now | 140 | 196 | 216 | – | 64 |

## Now, on fewer cores, with the answer check

The whole program was held to the first 2 or 3 cores with `taskset`. Two rounds.

| Cores | Clients | p50 ms | p95 ms | p99 ms | Unchecked in each round |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 2 | 1 | 70 | 98 | 117 | 0, 0 |
| 2 | 2 | 113 | 157 | 198 | 0, 0 |
| 2 | 3 | 164 | 239 | 276 | 1, 2 |
| 2 | 4 | 203 | 267 | 289 | 16, 21 |
| 3 | 1 | 60 | 81 | 89 | 0, 0 |
| 3 | 3 | 118 | 173 | 206 | 0, 0 |
| 3 | 4 | 155 | 214 | 251 | 2, 1 |
| 3 | 5 | 180 | 257 | 281 | 8, 12 |
| 3 | 6 | 204 | 260 | 287 | 18, 20 |

## Now, with a longer limit, 8 clients, 4 cores

| `--deadline-ms` | p50 ms | p95 ms | p99 ms | Unchecked |
| ---: | ---: | ---: | ---: | ---: |
| 300 | 233 | 302 | 316 | 9 |
| 300 | 230 | 289 | 315 | 6 |
| 350 | 247 | 336 | 356 | 4 |
| 350 | 233 | 290 | 353 | 4 |
| 5000 | 239 | 318 | 374 | 0 |
| 5000, before | 240 | 408 | 449 | 0 |

With 5000 the 200 answers of one client, with and without the check, are the same in both builds.

## Tried

8 clients, 4 cores, builds with the one-pass search, unless said otherwise. In these the waiting call that had to give up first was next, which for calls without a limit of their own is nearly the order they came.

| Connections | p50 ms | p95 ms | p99 ms | Unchecked in each round |
| ---: | ---: | ---: | ---: | ---: |
| 4 | 228 | 263 | 306 | 41, 32, 36, 34 |
| 5 | 228 | 258 | 289 | 36, 26, 27, 22 |
| 6 | 224 | 268 | 326 | 23, 25, 23, 20 |
| 8 | 213 | 276 | 306 | 34, 41, 30, 28 |
| 6, embedder with one thread | 223 | 261 | 307 | 27, 26, 14, 20 |

Two more rounds in turn:

| Setting | p50 ms | p95 ms | p99 ms | Unchecked in each round |
| ---: | ---: | ---: | ---: | ---: |
| 4 connections | 230 | 262 | 310 | 35, 42 |
| 6 connections | 228 | 274 | 309 | 26, 29 |
| 4, page cache of 16 MiB each | 230 | 260 | 341 | 33, 42 |
| 4, up to 2 GB of the file mapped | 232 | 266 | 313 | 35, 50 |

A first comparison of `main` and six connections had 39, 40, 44 against 17, 26, 20 unchecked. One round with one thread for the verifier, without the one-pass search, had 35 unchecked against 29, and took 84 ms p50 for one client.

## Why answers go out unchecked

In a traced run of "before" with 8 clients, 38 calls skipped the check. All had less than the 35 ms left that the check may need, and 19 had nothing left. None was turned away because the verifier was busy.

The search by meaning, p50 of four rows for each build: 10.1 to 10.6 ms before, 8.8 to 9.2 in one pass.

## Memory and a working day

Peak of the test program with 8 clients: 474 and 476 MiB before, 490 and 493 now. A server takes 143 MiB after the start with both. After 179 agents were used, up to 8 at a time, and 35 s of rest: 423 and 420 before, 418 and 426 now.
The first month of the [test over years](../../../../docs/plans/years-of-use.md): a working day takes 5.0 s before and 4.9 now, the peak while learning is 467 and 468 MiB. These were measured with the order of the section "Tried".
