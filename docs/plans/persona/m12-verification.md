# M12 · Work order and release checks

The [design](m12-architecture.md) fixes the scope before development.
Use `55222ab` as the prior source, with the original benchmark artifacts
from engine `9ad0007`. Preserve M7, M8/M9 and M10/M11 manifests.

## Freeze and correctness

* Have an author isolated from the implementation and score reports
  provide four original histories under the existing audit interface.
  Check the 44-case shape and chronology in a disposable build. Freeze
  the new scene and original harness hashes before runtime changes.
  Hold new evaluation outputs until the combined candidate is frozen.
* Run fit, confirm, former held-out, original audit and both disclosed
  independent sets at iteration zero. Compare matching ordered fixture
  digests, checkpoints and expectations. Report each suite and every
  change. Repeats, immediate reads, alternate backends and reopened
  stores are separate controls. Run the existing 1,920-case matrix on
  both stores with projection checks. No change of scorer, expectations
  or inputs to accept a candidate.
* Repeat the first independent evaluation once per build in separate
  source copies. Substitute only the sealed scene in the audit slot.
  Pin the source revision, real Granite 384, server, SQLite, settled,
  four histories, seed 42, no preload and no reranker. Require **173
  of 176**, all executed, no missed rules, exposed private or erased
  records, ungrounded arithmetic or negative evidence. Preserve the
  strict process exits and list every miss. Do not select fixes against
  a newly disclosed evaluation.
* Show precision of explicit abstention, complete evidence at ten,
  retrieval metrics, negative rendered and structured packs, paired
  gains and losses and tokens on common successes. Separate refusals
  from unsupported answers. Keep uncertainty about the small number
  of independent histories explicit.

## Service and storage

* Use release builds and the shipping CLI on an otherwise idle
  benchmark worker. Alternate baseline/candidate, candidate/baseline,
  baseline/candidate. Use fresh copies of the same synthetic 100k store,
  pinned loopback TLS, warm model and index, eight client workers and
  scheduled starts every 40 ms. For each of seeds 42–44 shuffle 600
  Recall, 300 Context and 100 Capture operations. Repeat for the
  [two fixed query lists](m10-m11-performance.md). Keep k = 20 and the
  1,000-token Recall limit. Retain the original short workload as the
  primary comparison and use the longer workload as a reliability
  check. Neither can hide failures on the other.
* Keep all scheduled attempts. Report p50/p95/p99 from scheduled time,
  wait, reported server time, failures by operation, reader-specific
  errors, late/unavailable vectors, successful Recall with no reported
  vector degradation and peak daemon RSS per trial. Target zero failed
  attempts, Recall below 25 ms p50 and 75 ms p99, small Capture below
  15 ms p99 and at most 512 MiB daemon peak. Compare complete service
  and Context failures before judging any isolated change.
* Pair three 10 s runs per build of the default `capacity` workload
  on fresh stores with pool size 64. One agent with 16 clients must
  reach 2,000 acknowledgments/s and 100 agents with one writer each
  must reach 10,000/s, with zero busy or failed writes. Targets remain
  provisional on virtual storage. A separate pool-size sweep is
  diagnostic only. Check both reported rows and the exit code.
* Repeat serial CLI, lexical, fusion, rendered scale, reranking,
  Remember, fleet, corpus, dates, extraction, transfer and 1k/10k/100k
  persona archive tests with vectors both on and off as applicable.
  Separate the daemon from the process growing the archive.
* Run locked release workspace tests, code generation, model-required
  opt-ins, 50 forced kills and the [engineering suite](verification.md).
  Verify ordinary fixtures after any disposable build. Preserve missing
  data, inconclusive controls, unavailable hardware tests and failed
  jobs even when the process exits zero. A process kill does not prove
  physical power-loss safety.

The lead checks review findings, output hashes, source identity,
counting and remote branch state. Keep release on hold if a gate
is unresolved. Publish the evidence even when thresholds are missed.
