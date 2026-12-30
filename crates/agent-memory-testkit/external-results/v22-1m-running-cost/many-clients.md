# Many clients on 1M memories (2026-12-30)

`main` is 7f8f527. `branch` adds the ordered queue for connections, six connections for each store instead of four, and the one-pass search over the codes. Machine, models and settings as in the [README](README.md),
`--clients 4,5,6,8`, 100 questions for one client and 95 for several. The builds took turns. Times and processor time are means of three rounds. An unchecked answer costs less processor time, so a row with many of them looks cheaper.

## With the answer check, 4 cores

| Build | Clients | p50 ms | p95 ms | p99 ms | Unchecked in each round | Processor ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| branch | 1 | 59 | 81 | 104 | 0, 0, 0 | 132 |
| main | 1 | 62 | 87 | 97 | 0, 0, 0 | 135 |
| branch | 4 | 138 | 186 | 219 | 0, 3, 0 | 130 |
| main | 4 | 149 | 223 | 241 | 1, 1, 1 | 132 |
| branch | 5 | 162 | 222 | 239 | 2, 7, 4 | 123 |
| main | 5 | 179 | 247 | 291 | 4, 1, 9 | 127 |
| branch | 6 | 185 | 241 | 267 | 7, 8, 9 | 118 |
| main | 6 | 210 | 279 | 333 | 11, 22, 20 | 118 |
| branch | 8 | 223 | 263 | 314 | 17, 26, 20 | 106 |
| main | 8 | 228 | 344 | 434 | 39, 40, 44 | 100 |

## Without, 4 cores

| Build | Clients | p50 ms | p95 ms | p99 ms | Unchecked in each round | Processor ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| branch | 1 | 37 | 53 | 69 | – | 61 |
| main | 1 | 39 | 53 | 67 | – | 62 |
| branch | 4 | 70 | 100 | 117 | – | 64 |
| main | 4 | 76 | 117 | 148 | – | 63 |
| branch | 5 | 88 | 123 | 148 | – | 66 |
| main | 5 | 98 | 144 | 174 | – | 63 |
| branch | 6 | 105 | 149 | 177 | – | 65 |
| main | 6 | 117 | 169 | 195 | – | 63 |
| branch | 8 | 143 | 190 | 231 | – | 66 |
| main | 8 | 155 | 246 | 324 | – | 65 |

## `branch` on fewer cores, with the answer check

The whole program was held to the first 2 or 3 cores with `taskset`. Two rounds.

| Cores | Clients | p50 ms | p95 ms | p99 ms | Unchecked in each round |
| --- | ---: | ---: | ---: | ---: | ---: |
| 2 | 1 | 72 | 98 | 103 | 0, 0 |
| 2 | 2 | 115 | 158 | 182 | 0, 0 |
| 2 | 3 | 170 | 241 | 264 | 2, 3 |
| 2 | 4 | 199 | 270 | 294 | 18, 18 |
| 3 | 1 | 60 | 81 | 87 | 0, 0 |
| 3 | 3 | 117 | 159 | 188 | 0, 0 |
| 3 | 4 | 158 | 214 | 241 | 0, 0 |
| 3 | 5 | 187 | 240 | 268 | 12, 9 |
| 3 | 6 | 209 | 257 | 278 | 16, 22 |

## `branch` with a longer limit, 8 clients, 4 cores

| `--deadline-ms` | p50 ms | p95 ms | p99 ms | Unchecked in each round |
| --- | ---: | ---: | ---: | ---: |
| 300 | 234 | 301 | 324 | 9, 10 |
| 350 | 240 | 301 | 343 | 3, 5 |
| 5000 (one round) | 254 | 326 | 404 | 0 |

With 5000 `main` takes 261 / 437 / 545 and 265 / 431 / 490 ms. The 200 answers of one client, with and without the check, are the same in both builds.

## How many connections, 8 clients, 4 cores

A build with the queue and the one-pass search, where the number could be set. Four rounds in turn.

| Connections | p50 ms | p95 ms | p99 ms | Unchecked in each round |
| --- | ---: | ---: | ---: | ---: |
| 4 | 228 | 263 | 306 | 41, 32, 36, 34 |
| 5 | 228 | 258 | 289 | 36, 26, 27, 22 |
| 6 | 224 | 268 | 326 | 23, 25, 23, 20 |
| 8 | 213 | 276 | 306 | 34, 41, 30, 28 |
| 6, embedder with one thread | 223 | 261 | 307 | 27, 26, 14, 20 |

## Memory

Peak of the test program with 8 clients: `main` 474 and 476 MiB, `branch` 490 and 493. A server with 179 agents, each used once by up to 8 at a time, after 35 s: `main` 423 and 420 MiB, `branch` 418 and 426.
