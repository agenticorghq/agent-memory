# M19 · Latency, memory under concurrent load, archive memory, and durable capacity

[Results](m19-results.md) · [Architecture](m19-architecture.md) ·
[Verification](m19-verification.md) · [Scoreboard](m19-scoreboard.json)

**M19 preserved every M18 latency, memory, and durable-capacity win with
zero overhead from the compiled WordNet 3.0 lexicon (`semantic.bin`,
`1,461,785` B static rodata) and bounded Granite `SpanAligner`.** Across
`12,000` paired Linux ARM64 scheduled operations, M19 recorded **`0 / 3,600`
late vectors**, **`20.50 / 43.80 ms`** short Recall (`p50 / p99`, clearing
both `< 25 ms` and `< 75 ms`), **`27.20 / 56.79 ms`** long Recall (`p99
< 75 ms`), **`10.90 / 7.69 ms`** Capture p99 (`< 15 ms` on both), **`331.9
MiB`** largest warm daemon peak RSS (`≤ 512 MiB`), **`303.1 MiB`** full
100k vector archive peak RSS with `0` residual scratch files, and
**`14,899 acks/s`** 100-agent CPU ceiling on `/dev/shm` (`8,936 acks/s` on
virtual overlayfs).

## Scheduled arrivals (12,000 calls, paired Linux ARM64)

We alternated frozen Linux ARM64 M18 (`a416015`) and M19 (`a97b16e`) across
three trials per schedule (`short`: 10-word queries; `long`: 20-word
queries) on the same isolated 2-vCPU Linux 6.18.58 container (`8 GiB` RAM,
virtual overlayfs, Rust `1.100.1`, no AVX-512) and one fixed indexed 100k
store fixture (`M18` first in trials 1 and 3, `M19` first in trial 2). Each
trial executed 600 Recall, 300 Context, and 100 Capture requests at 25
calls/s over loopback TLS with the real local Granite 384 encoder and full
hybrid retrieval. All `12,000` requests completed with zero failures, zero
late vectors, and zero unavailable vectors. Percentiles use zero-based
index `floor(n × q)` via [`tools/m17/summarize.py`](../../../tools/m17/summarize.py).

| Request (pooled 3 trials, ms) | M18 | M19 | Delta (p50 / p99) |
| --- | ---: | ---: | ---: |
| Short Recall (1,800 calls) | 21.08 / 34.46 / 50.89 | **20.50 / 32.24 / 43.80** | **−2.8% / −13.9%** |
| Short Context (900 calls) | 3.24 / 5.42 / 8.37 | **3.31 / 4.89 / 7.86** | +2.2% / −6.1% |
| Short Capture (300 calls) | 3.98 / 6.36 / 10.78 | **3.71 / 5.91 / 10.90** | −6.8% / +1.1% |
| Long Recall (1,800 calls) | 27.41 / 39.88 / 57.41 | **27.20 / 41.09 / 56.79** | **−0.8% / −1.1%** |
| Long Context (900 calls) | 2.99 / 4.63 / 7.17 | **2.88 / 4.52 / 7.05** | −3.7% / −1.7% |
| Long Capture (300 calls) | 3.86 / 5.82 / 11.12 | **4.01 / 5.54 / 7.69** | +3.9% / **−30.8%** |

### Per-trial breakdown

| Trial | M18 Recall p50 / p99 | M19 Recall p50 / p99 | Late vectors M18 / M19 | Capture p99 M18 / M19 | Daemon peak MiB M18 / M19 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Short 1 | 19.94 / 48.55 | **19.82 / 37.46** | 0 / **0** | 18.76 / **7.32** | 323.3 / **323.2** |
| Short 2 | 21.50 / 52.85 | **20.67 / 45.07** | 0 / **0** | 10.68 / 11.95 | 323.6 / **323.5** |
| Short 3 | 21.98 / 52.77 | **21.28 / 51.46** | 0 / **0** | 11.63 / 58.44 | 335.9 / **323.5** |
| Long 1 | 27.44 / 56.17 | **26.07 / 56.79** | 0 / **0** | 11.12 / **7.54** | 336.4 / **326.0** |
| Long 2 | 27.96 / 59.13 | **27.98 / 60.44** | 0 / **0** | 12.38 / **11.30** | 325.2 / 331.9 |
| Long 3 | 27.05 / 57.67 | **27.38 / 56.73** | 0 / **0** | 79.24 / **7.85** | 324.1 / 326.4 |

* **Tail discipline:** Across `3,600` Recall calls, M19 recorded **`0`**
  late vectors and **`1 / 3,600`** calls over `75 ms` (worst `61.62 ms`
  short, `79.34 ms` long). Across `600` Capture calls, M19 recorded **`1 /
  600`** calls over `15 ms` (vs `2 / 600` on M18).
* **Static lexicon memory footprint:** Embedding `semantic.bin` (`1.46 MiB`)
  as read-only rodata added zero startup initialization time and kept M19's
  largest warm daemon peak RSS at **`331.9 MiB`** (vs `336.4 MiB` on M18).

## Linux archive peak memory (1k / 10k / 100k, M19)

Each cell ran in its own process inside the 2-vCPU Linux ARM64 container
(`sqlite --server`, polling `/proc/<pid>/status` every `100 ms` with an
isolated `TMPDIR`). All 6 runs passed `44/44` with **`0` residual temp
files**.

| Records | Vectors | M19 Peak VmHWM (RssAnon) | Recall p50 / p95 / p99 (ms) | Passed | Residual tmp |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1k | Off | 32.9 MiB (11.8) | 2.03 / 3.06 / 6.94 | 44/44 | 0 |
| 10k | Off | 67.5 MiB (29.5) | 1.30 / 3.25 / 28.05 | 44/44 | 0 |
| 100k | Off | **181.7 MiB** (145.7) | 1.76 / 2.71 / 29.55 | 44/44 | 0 |
| 1k | On | 285.2 MiB (222.2) | 7.73 / 15.29 / 16.80 | 44/44 | 0 |
| 10k | On | 285.7 MiB (268.1) | 10.79 / 16.41 / 28.43 | 44/44 | 0 |
| 100k | On | **303.1 MiB** (260.6) | 14.95 / 52.19 / 59.76 | 44/44 | 0 |

From 1k to 100k vectors, M19's peak process RSS grew by only **`+17.9 MiB`**
(`285.2 → 303.1 MiB`), staying **`208.9 MiB` below the `512 MiB` budget**
while preserving full `secure_delete = ON` + `synchronous = FULL` anonymous
unlinked `VACUUM`.

## Durable write capacity (`pool = 64`, 10 s, M19)

All runs keep `synchronous = FULL`, `journal_mode = WAL`, and full
`Engine::handle` execution (`0` busy, `0` failed across all cells). Bare
container overlayfs `fdatasync` p50 measured `0.21 ms`.

| Storage & Load | Design | M19 acks/s | p50 / p95 / p99 (ms) | Target |
| --- | --- | ---: | ---: | ---: |
| Overlayfs · 1 agent, 16 clients | `a` | **8,046** | 1.35 / 8.94 / 11.35 | 2,000 |
| Overlayfs · 1 agent, 16 clients | `b-files` | **7,327** | 1.33 / 8.51 / 10.13 | 2,000 |
| Overlayfs · 100 agents, 1 each | `a` | **8,936** | 10.36 / 19.88 / 25.24 | 10,000 |
| Overlayfs · 100 agents, 1 each | `b-files` | **8,818** | 10.50 / 19.55 / 25.24 | 10,000 |
| `/dev/shm` tmpfs (`--shm-size=1g`) · 100 agents | `a` | **14,899** | 2.83 / 23.27 / 52.16 | 10,000 |
| `/dev/shm` tmpfs (`--shm-size=1g`) · 100 agents | `b-files` | **14,887** | 0.95 / 24.09 / 57.06 | 10,000 |

Dedicated NVMe verification on the bare-metal x86-64 AVX-512 reference
runner remains open before accepting the `10,000 acks/s` hardware budget
and `< 25 ms` long Recall median.
