# M14 · Service performance and durable writes

**Longer queries regressed in all three trials.** At the scheduled
load, the M14 reader failed to acquire a read connection within
100 ms on 163 of 1,800 long Recall requests. M13 failed on 94.
M14 also had higher median and p99 latency on that list in every
pair. On shorter queries the pooled times and failure counts improved,
although the direction varied across trials.

## Matched service load

The [procedure](m14-verification.md) used the M13 and corrected M14
release binaries. Each trial started from a copy of the same 100k
store, with the index and Granite model warmed. The shipping CLI
connected to the daemon over loopback TLS. Eight workers received
25 scheduled arrivals per second for 40 seconds. Every trial mixed
600 Recall, 300 Context and 100 Capture operations. The two versions
used identical schedules within each pair. The trials alternated in
the order M13 then M14, M14 then M13, M13 then M14.

The two query lists have 10 and 20 whitespace-delimited words per
request. The measurements span 12,000 attempts. They include failures
and use the time from the scheduled arrival through CLI completion.
Each cell gives pooled p50 / p95 / p99 in milliseconds, using
zero-based sorted index `floor(n × q)`.

| List and operation | M13 | M14 |
| --- | ---: | ---: |
| Short Recall | 97.18 / 229.61 / 340.29 | 92.21 / 205.69 / 288.40 |
| Short Context | 12.81 / 73.23 / 126.36 | 12.24 / 66.11 / 117.58 |
| Short Capture | 18.02 / 96.87 / 234.63 | 16.86 / 88.26 / 184.44 |
| Long Recall | 150.01 / 405.76 / 490.64 | 166.09 / 469.99 / 640.54 |
| Long Context | 27.72 / 117.12 / 179.14 | 29.38 / 145.75 / 284.63 |
| Long Capture | 37.04 / 124.83 / 255.74 | 48.96 / 176.42 / 311.17 |

Neither version met Recall p50 below 25 ms, Recall p99 below 75 ms
or Capture p99 below 15 ms. On the candidate, 1,133 short and 1,764
long Recall attempts exceeded 75 ms. Queueing outside the daemon
contributes to the tail. For long Recall the p99 delay before CLI
launch was 61.73 ms on M13 and 88.74 ms on M14. The sampled percentiles
of separate stages cannot be added to reconstruct end-to-end p99.

| Trial | M13 Recall p50 / p99 | M14 Recall p50 / p99 | Busy, all operations M13 / M14 |
| --- | ---: | ---: | ---: |
| Short 1 | 88.58 / 245.81 | 93.75 / 308.28 | 0 / 1 |
| Short 2 | 96.51 / 519.64 | 78.70 / 298.07 | 4 / 3 |
| Short 3 | 110.45 / 325.65 | 102.74 / 285.24 | 2 / 0 |
| Long 1 | 179.76 / 501.91 | 185.57 / 671.39 | 41 / 66 |
| Long 2 | 142.46 / 542.63 | 161.10 / 632.38 | 34 / 45 |
| Long 3 | 139.96 / 474.13 | 150.94 / 607.78 | 20 / 53 |

## Reliability and memory

| Per list | M13 short | M14 short | M13 long | M14 long |
| --- | ---: | ---: | ---: | ---: |
| Busy out of 3,000 | 6 | 4 | 95 | 164 |
| Recall reader timeouts out of 1,800 | 6 | 3 | 94 | 163 |
| Recall flagged `vector_late` | 819 | 682 | 1,581 | 1,518 |
| Successful Recall without vector degradation | 975 | 1,115 | 125 | 119 |
| Peak daemon RSS, MiB | 504.4 | 496.1 | 482.5 | 450.7 |

All failed requests returned `busy`. The remaining three across the
four cells were Context calls. There were no Capture failures. The
decrease in late-vector counts on the long list came with **fewer**
successful requests without degradation. All peak daemon readings
were within 512 MiB. No archive ingestion, compilation or crash loop
ran alongside these trials.

These are fresh baseline measurements on a two-CPU worker. The M13
binary itself was substantially slower here than in the [previous
service run](m13-service.md). Use the alternating comparison protocol
above to assess M14. Absolute differences across workers cannot be
attributed to the reader.

## Durable acknowledgements per second

Use design A with a pool of 64, one ten-second measurement per case
per trial, on the same virtual disk. Values are ordered by paired
block. One agent has 16 clients. Each of 100 agents has one writer.

| Load | M13 trials | M14 trials | M13 median | M14 median | Target |
| --- | --- | --- | ---: | ---: | ---: |
| One agent | 1,462, 1,436, 1,433 | 1,076, 1,354, 1,378 | 1,436 | 1,354 | 2,000 |
| 100 agents | 494, 615, 810 | 580, 654, 901 | 615 | 654 | 10,000 |

All paired runs and sweeps had zero busy and failed acknowledgements.
The separate five-second 100-agent sweep gave the following rates.

| Pool size | 4 | 16 | 32 | 64 |
| --- | ---: | ---: | ---: | ---: |
| M13 | 750 | 1,156 | 861 | 847 |
| M14 | 687 | 921 | 917 | 1,012 |

The paired disk probes ranged from 0.83 to 3.82 ms at `fdatasync`
p95. The application write path and durability policy did not change.
The sweep does not justify changing the pool setting on a shared
disk. Repeat on the reference storage host.
