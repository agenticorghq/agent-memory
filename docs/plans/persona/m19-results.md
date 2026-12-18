# M19 · Release assessment

**Hold release.** M19 replaced closed lexical word tables in Recall
verification with a compiled Princeton WordNet 3.0 lexicon (`semantic.bin`,
`1,461,785` B static rodata) and a bounded Granite `SpanAligner`, **breaking
the five-milestone `~89%` (`156–158/176`) generalization ceiling on unseen
histories** while preserving every M18 Track 1 (memory) and Track 2
(latency and durable capacity) win. Disclosed quality climbed from
`2,142` to **`2,280 / 2,288` (`99.65%`, `+138 / −0`, `0/572` unsupported,
10 of 13 cohorts at `100%`)**. On the four sealed M19 independent
histories, frozen M19 (`a97b16e`) rose from **`157/176` (`89.2%`)** on
frozen M18 (`a416015`) to **`165/176` (`93.75%`, `+8 / −0`, `0/44`
unsupported, `4/4` conflicts, `12/12` preferences, `4/4` multi-hop)** —
retained unconditionally on first run, **`8` checks short of the `≥ 173/176`
(`98%`) release gate**.

[Architecture](m19-architecture.md) · [Plan and gates](m19-plan.md) ·
[Quality](m19-quality.md) · [Paired inputs and counts](m19-quality.json) ·
[Scheduled service & memory](m19-service.md) ·
[Verification](m19-verification.md) · [Scoreboard](m19-scoreboard.json)

## Memory quality

All quality comparisons use the frozen M18 (`a416015`) and M19 (`a97b16e`)
readers paired via `persona_pair` and `tools/m16/compare.py`. The sealed
independent M19 fixture (`docs/plans/persona/m19-independent/scenes.rs`,
pinned at `c54a1a0`, manifest `8/8 OK`) was scored **once** after binary
freeze and retained unconditionally.

| First iteration (`sqlite --server --vectors on`) | M18 | M19 |
| --- | ---: | ---: |
| Previously disclosed histories (13 groups, 52 histories) | 2,142/2,288 | **2,280/2,288 (+138, 0 losses)** |
| Supported Recall on those 52 histories | 812/936 | **929/936 (+117)** |
| Unsupported requests returning evidence (disclosed) | 0/572 | **0/572** |
| Disclosed abstention precision | 80.1% | **98.6%** |
| Sealed M19 independent histories (4 new histories) | 157/176 (89.2%) | **165/176 (93.75%, +8, 0 losses)** |
| Supported Recall on sealed M19 histories | 57/72 | **63/72 (+6)** |
| Unsupported returns on sealed M19 histories | 0/44 | **0/44** |
| Sealed M19 abstention precision | 69.8% | **80.0%** |
| Mean tokens per independent Recall | 90.56 | 94.56 |
| Tokens on 57 shared independent passes | 7,098 | **7,028 (−70)** |

M19 lifted disclosed `M18` from `157` to `176/176` (`+19`), `M15` from `139`
to `175/176` (`+36`), `M14` from `159` to `176/176` (`+17`), and reached
`100%` (`176/176`) on 10 of 13 disclosed cohorts with `0` regressions,
`1,887/1,920` on both `evidence_matrix` backends, and `108/108` on
`m13-wording`. On the four blind sealed M19 histories, **13 of 16
categories scored `100%`** (including `conflict 4/4`, `preference 12/12`,
and `multi_hop 4/4`), with **zero lexical-synonym misses**. All `11`
remaining misses were conservative abstentions across just three structural
patterns: `chronology/` compound-intro/imperative/anaphora parsing (`7`),
fronted-preposition `"At what ..."` ambiguity (`2`), and multi-clause
lead-in / container-subject direct recall (`2`). See
[M19 quality analysis](m19-quality.md) for the full post-freeze diagnosis.

## Speed and memory

All paired M18 (`a416015`) and M19 (`a97b16e`) Linux measurements ran on
the same isolated 2-vCPU ARM64 Linux 6.18.58 container (`8 GiB` RAM,
virtual overlayfs, Rust `1.100.1`, no AVX-512). Hardware differences vs the
bare-metal x86-64 AVX-512 NVMe reference runner are disclosed in
[verification](m19-verification.md). The first four rows pool `12,000`
scheduled operations (three alternating trials per schedule). Times are
p50 / p95 / p99 in milliseconds.

| Workload (paired 2-vCPU Linux ARM64) | M18 | M19 | Target |
| --- | ---: | ---: | --- |
| Short Recall (1,800 calls) | 21.08 / 34.46 / 50.89 | **20.50 / 32.24 / 43.80** | p50 <25, p99 <75 |
| Long Recall (1,800 calls) | 27.41 / 39.88 / 57.41 | **27.20 / 41.09 / 56.79** | p50 <25, p99 <75 |
| Late vectors (short / long, of 1,800 each) | 0 / 0 | **0 / 0** | 0 |
| Capture on short schedule (300 calls) | 3.98 / 6.36 / 10.78 | **3.71 / 5.91 / 10.90** | p99 <15 |
| Capture on long schedule (300 calls) | 3.86 / 5.82 / 11.12 | **4.01 / 5.54 / 7.69** | p99 <15 |
| Largest warm daemon, indexed 100k store | 336.4 MiB | **331.9 MiB** | ≤512 MiB |
| Full 100k archive with vectors (M19) | 297.5 MiB (M18 run) | **303.1 MiB** (0 resid tmp) | ≤512 MiB |
| Full 100k archive without vectors (M19) | 177.0 MiB (M18 run) | **181.7 MiB** (0 resid tmp) | ≤512 MiB |
| Durable writes/s, 1 / 100 agents (overlayfs) | — | **8,046 / 8,936** | 2,000 / 10,000 |
| Durable writes/s, 100 agents (`/dev/shm` ceiling) | — | **14,899** | 10,000 |

## Reliability and next work (M20)

Linux ARM64 verification passed **`1,194` workspace tests with zero
failures**, all `6` ignored tests separately (including `crash_loop_fifty`:
`50` forced `kill -9` cycles, `105,125` acknowledged writes, `187,043`
presence checks, `0` lost/duplicated; and `recall_latency_by_query_length`:
`0/6,000` late vectors), `persona_pair` (`2/2`), `engineering.rs` (`9/9`,
every non-generated `.rs` file `<= 800` lines, stripped Linux CLI
`1,446,720` B byte-identical to M17/M18), `agent-memory-codegen check`, and
all `8` trace suites (`7,238/0/61` ×3 standard plus `S7 82`, `S10 54` ×3,
`S11 122`). Open host checks (bare-metal x86-64 AVX-512 NVMe, `dmsetup`
blocklevel faults, `unshare -n`, LazyFS, external corpora) are listed in
[verification](m19-verification.md).

**Recommended M20 scope (closing the final `8` checks to `≥ 173/176`):**
1. **Chronology clause structure & cross-conjunct anaphora (`7/11` sealed
   misses):** Parse prepositional scope inside `"Which came first on
   <Scope>, A or B?"` and imperative `"Place <A> and <B> ... in date
   order"`, propagate object antecedents across coordinated VPs to resolve
   `"its"` possessives (`"brought the puppy ... and completed its intake
   exam"`), and align compound head-noun reductions (`"cloth"` ↔
   `"tablecloth"`) via the WordNet hypernym/compound graph.
2. **Fronted-preposition ambiguity queries (`2/11` sealed misses):** Strip
   leading spatial/temporal prepositions before interrogatives (`"At what
   distance/time did ..."`, `"In which ..."`, `"On what ..."`) in
   `decision/reports/ambiguity.rs`.
3. **Multi-clause lead-in & container-subject direct recall (`2/11` sealed
   misses):** Split declarative lead-ins before `; where/what/which ...`
   carrying the lead-in noun phrase into elliptical pronouns/labels (`"the
   spares"`), and parse container-subject queries (`"Which container ...
   holds <Obj>?"`) symmetrically with storage-verb clauses.
4. **Reference runner confirmation:** Confirm bare-metal x86-64 AVX-512
   long Recall median (`< 25 ms`) and dedicated NVMe 100-agent capacity
   (`≥ 10,000 acks/s`).
