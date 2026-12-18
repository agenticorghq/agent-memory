# M18 · Release assessment

**Hold release.** Track 1 solved the 100k secure-deletion memory spike
(`736.9 → 297.5 MiB`, `214.5 MiB` below the `512 MiB` budget) with zero
residual scratch files. Track 2 cut scheduled Recall p99 by `61.5%`
(short) and `44.8%` (long), eliminated all `174` late vectors (`0/3,600`),
brought Capture p99 under `15 ms` on both schedules (`11.13 / 10.45 ms`),
and raised 100-agent durable throughput by `+21.3%` on container storage
(`10,574 acks/s` on `/dev/shm` tmpfs). Track 3 gained `+31` passes with
`0` losses across the 48 disclosed histories (`176/176` on disclosed M17),
**but transferred only `+1` (`156 → 157/176`, `0/44` unsupported) on the
four sealed M18 independent histories**, falling `16` checks short of the
`173/176` (`98%`) release gate.

[Architecture](m18-architecture.md) · [Plan and gates](m18-plan.md) ·
[Quality](m18-quality.md) · [Paired inputs and counts](m18-quality.json) ·
[Scheduled service](m18-service.md) · [Memory trace](m18-memory.md) ·
[Scale](m18-scale.md) · [Verification](m18-verification.md) ·
[Scoreboard](m18-scoreboard.json)

## Speed and memory

All paired M17 (`59fc8f2`, runtime-identical to `a490083`) and M18
(`a416015`) Linux measurements ran on the same isolated 2-vCPU ARM64
Linux 6.18.58 container (`8 GiB` RAM, virtual overlayfs, Rust `1.100.1`,
no AVX-512). Hardware differences vs the M17 bare-metal x86-64 AVX-512
NVMe reference runner are disclosed in [verification](m18-verification.md).
The first four rows pool 12,000 scheduled operations (three alternating
trials per schedule, including late vectors). Times are p50 / p95 / p99
in milliseconds.

| Workload (paired 2-vCPU Linux ARM64) | M17 | M18 | Target |
| --- | ---: | ---: | --- |
| Short Recall (1,800 calls) | 38.59 / 82.81 / 106.78 | 27.49 / 35.77 / 41.06 | p50 <25, p99 <75 |
| Long Recall (1,800 calls) | 48.90 / 90.66 / 106.99 | 34.10 / 45.44 / 59.10 | p50 <25, p99 <75 |
| Late vectors (short / long, of 1,800 each) | 52 / 122 | 0 / 0 | 0 |
| Capture on short schedule (300 calls) | 5.12 / 10.46 / 21.56 | 4.93 / 7.35 / 11.13 | p99 <15 |
| Capture on long schedule (300 calls) | 5.96 / 13.36 / 17.33 | 4.89 / 7.77 / 10.45 | p99 <15 |
| Largest warm daemon, indexed 100k store | 363.9 MiB | 334.0 MiB | ≤512 MiB |
| Full 100k archive with vectors | 736.9 MiB | 297.5 MiB | ≤512 MiB |
| Full 100k archive without vectors | 346.1 MiB | 177.0 MiB | ≤512 MiB |
| Durable writes/s, 1 agent / 100 agents (overlayfs) | 5,053 / 4,175 | 5,141 / 5,065 | 2,000 / 10,000 |
| Durable writes/s, 100 agents (`/dev/shm` CPU ceiling) | 7,241 | 10,574 | 10,000 |

* **Track 1 (Bounded secure deletion — PASS):** [Anonymous unlinked
  SQLite VFS](../../../crates/agent-memory-store-sqlite/src/store/anon_vfs.rs)
  backed by a dedicated maintenance `VACUUM` connection in
  [compaction](../../../crates/agent-memory-store-sqlite/src/store/vacuum.rs)
  cut 100k vector archive peak RSS from `736.9 MiB` (`RssAnon 720.0 MiB`)
  to `297.5 MiB` (`RssAnon 270.1 MiB`) and 100k lexical archive peak RSS
  from `346.1 MiB` to `177.0 MiB`. Every scratch file is opened with
  `O_TMPFILE` (or immediate unlink verified via `fstat().st_nlink == 0`)
  before byte 0 is written, failing closed on open/unlink/`ENOSPC` errors
  with zero residual files.
* **Track 2 (Latency & durable capacity — MAJOR WIN):**
  [Granite encoder](../../../crates/agent-memory-embed/src/granite.rs)
  single-arena BF16-pair SIMD projections + L1-tiled `fused_glu` +
  `embed_first = true` cut Recall p99 below `75 ms` on both schedules
  with `0/3,600` calls exceeding `75 ms` (M17 had `361/3,600`) and
  `0/3,600` late vectors (M17 had `174`). Lock-free `CommitPool` permits,
  inline foreground commits in `Lanes`, `StoreManager` `RwLock` + atomic
  hot paths, and cached `WriterSlot::sync_full` cut Capture p99 to
  `11.13 / 10.45 ms` (`< 15 ms` on both schedules) and raised 100-agent
  throughput to `5,065 acks/s` on virtual disk (`10,574 acks/s` on
  `/dev/shm`, proving CPU-side scaling exceeds `10,000 acks/s` on 2 vCPUs).
  Short/long Recall medians (`27.49 / 34.10 ms`) remain above `25 ms` on
  this 2-vCPU ARM64 container without AVX-512 and should be re-measured
  on the bare-metal x86-64 AVX-512 NVMe reference runner.

## Memory quality

All quality comparisons use the frozen M17 (`59fc8f2`) and M18 (`a416015`)
readers paired via `persona_pair` and `tools/m16/compare.py`. The sealed
independent M18 fixture (`docs/plans/persona/m18-independent/scenes.rs`,
pinned at `04caba3`, manifest `8/8 OK`) was scored **once** after binary
freeze and retained unconditionally.

| First iteration (`sqlite --server --vectors on`) | M17 | M18 |
| --- | ---: | ---: |
| Previously disclosed histories (12 groups, 48 histories) | 1,954/2,112 | 1,985/2,112 (+31, 0 losses) |
| Supported Recall on those 48 histories | 731/864 | 754/864 (+23) |
| Unsupported requests returning evidence (disclosed) | 0/528 | 0/528 |
| Sealed M18 independent histories (4 new histories) | 156/176 | 157/176 (+1, 0 losses) |
| Supported Recall on sealed M18 histories | 57/72 | 58/72 (+1) |
| Unsupported returns on sealed M18 histories | 0/44 | 0/44 |
| Independent abstention precision | 68.8% | 69.8% |
| Mean tokens per independent Recall | 93.14 | 93.51 |

M18 achieved `176/176` (`+18`) on the newly disclosed M17 histories and
gained across four earlier cohorts (`M16 +6`, `M14 +3`, `M12 +3`,
`M10 +1`) with zero regressions, `1,887/1,920` on both `evidence_matrix`
backends, and `108/108` on `m13-wording`. On the four unseen M18
histories, however, M18 missed `19` checks (all abstentions: `14`
answerable, `4` conflicts, `1` ambiguity), confirming an empirical
`~89%` ceiling for closed-vocabulary syntactic verification across
M14–M18. See [M18 quality analysis](m18-quality.md) for the complete
root-cause taxonomy of all 19 misses.

## Reliability and next work

Linux workspace verification passed **1,186 tests with zero failures**
(all six ignored tests passed separately), `agent-memory-codegen check`,
`persona_pair` (`2/2`), `engineering.rs` (`9/9`), all eight trace suites
(`7,238/0/61` ×3 standard plus `S7 82`, `S10 54` ×3, `S11 122`), and the
50-cycle `crash_loop_fifty` (`116,607` acknowledged writes across 9
agents, `0` lost, `0` duplicated). External corpora (`CORPORA_DIR`,
`LME_DATA`, `EXTRACT_CACHE`, `CALENDAR_CACHE`), `dmsetup`/loop block
faults, `unshare -n` namespace isolation, LazyFS power-loss testing, and
bare-metal x86-64 AVX-512 NVMe runs were unavailable on this host and
remain open checks.

1. **Replace closed lexical lists in Recall verification (M19 primary
   blocker):** Closed word tables (`location_verb`, `document`,
   `measured_unit`, `opposite`, `action` synonyms) consistently saturate
   near `~89%` on unseen phrasing (`156–158/176` across M16–M18) while
   driving disclosed scores near `100%`. M19 should replace ad-hoc
   lexical expansion with a structured clause/constituent parser paired
   with bounded local semantic/NLI verification (e.g., calibrated
   cross-encoder entailment/contradiction scoring over the already-scoped
   candidate pool), preserving `0/44` unsupported returns and `<75 ms`
   p99 latency.
2. **Re-validate Track 2 on bare-metal x86-64 AVX-512 NVMe:** Run the
   frozen M18 binary on the reference runner to confirm short/long
   Recall medians `<25 ms` with AVX-512 and 100-agent durable capacity
   `>= 10,000 acks/s` on dedicated NVMe, plus block-level, LazyFS,
   network-namespace, and external corpus checks (`BEIR NQ`,
   `LongMemEval-S`, extraction replay).
