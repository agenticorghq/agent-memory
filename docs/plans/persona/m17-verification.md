# M17 · Verification procedure

[Architecture](m17-architecture.md) · [Plan and gates](m17-plan.md) ·
[Prior measurements](m16-results.md) · [Storage experiments](m17-memory.md)

## Sources and builds

The reviewed M17 build is `a490083`. Executable SHA-256 digests are
in [the quality report](m17-quality.json).

The M16 ordinary binaries are from `1737097`. The M16 reader for
the independent histories was built from `a93f745`. Verify there are
no changes to `apps`, `crates`, `proto`, `Cargo.toml` or `Cargo.lock`
between the two. The later revision includes the offline aggregation
script. M17's fixture and seven scoring inputs were pinned at
`f34bf56`. Check the manifest before building.

```sh
sha256sum --check docs/plans/persona/m17-independent.sha256
git diff --exit-code 1737097 a93f745 -- apps crates proto Cargo.toml Cargo.lock
cargo build --release --locked -p agent-memoryd -p agent-memory-bench \
  -p agent-memory-codegen --features agent-memoryd/embed
cargo build --profile cli --locked -p agent-memory
cargo build --release --locked -p agent-memory-bench --example persona_pair
cargo build --release --locked -p agent-memory-testkit --example evidence_matrix
```

Use the [engineering setup](verification.md) and [Granite 384
assets](m16-verification.md). In an export set `AGENT_MEMORY_GIT_SHA`
to its full revision. Use separate Cargo targets or invalidate the
workspace sources between builds. Compare the long string literals
from each substituted fixture against the corresponding executable.
A stale scenario in an otherwise current executable would invalidate
the comparison. The new x86-64 acceleration enables the locked
`pulp/x86-v4` and `bytemuck/avx512_simd` features. Detection is at
runtime. The measurements used Rust 1.100 on a two-CPU Linux worker
with AVX-512 support.

## Histories and disclosure

1. In a disposable M16 export replace only
   `crates/agent-memory-testkit/src/persona/audit/scenes.rs` with the
   independent fixture. For preflight only append
   [the setup check](audit-identity-preflight.rs) to
   `persona/audit/tests.rs`. Run `cargo test --release --locked -p
   agent-memory-testkit --lib persona::audit::tests`. All three checks
   must pass. Do not execute Recall on these inputs during development.
2. Follow the [M16 procedure](m16-verification.md) for the original
   ten groups and include [M16's four histories](m16-independent.sha256)
   once. Keep the existing M15 identity repair with SHA-256
   `79caede439db4fdcf00abf62a0134823e39537acceda7d6b1fecfddb011704c3`.
   Use iteration zero of each matched history, including fit. Verify
   the 176 unique completed cases in each of 11 groups. Retain the
   earlier reader's original reports and executable hashes.
3. On both stores repeat the 1,920-case evidence matrix, then compare
   the [108 alternate wordings](m13-wording.rs), immediate and reopened
   snapshots, memory and SQLite, direct and server modes, vectors on
   and off and the strict and invalid input controls. Compare all
   changed statuses, records, passages and delivery costs before scoring
   new histories. Rerun the same public sample from empty stores.
4. Freeze ordinary and substituted binaries and the reviewed results.
   Run the previously unseen histories against both frozen readers.
   Keep the first scoring run. Rebuild the ordinary audit and verify
   the original outcomes and delivered content again.

```sh
agent-memory-bench persona --backend sqlite --server --vectors on \
  --seed 42 --split audit --personas 4 --strict --out "$report"
python3 tools/m16/compare.py /path/to/persona_pair "$manifest"
```

Strict exit 1 can accompany a complete report with missed cases.
Check completion and hashes first. Use separate manifests for the
disclosed and independent groups. One entry has the form
`{"fit":{"M16":"before/fit.json","M17":"after/fit.json"}}`.

## Regression pass before freezing

On the first integrated build `e8fd246` the disclosed score fell from
1,781 to 1,779. Three answers improved, five previously passing cases
failed and one additional delivery changed without a pass/fail change.
Both evidence matrices fell from 1,887 to 1,886. The first run is
retained as a development result. It never scored the independent group.

The losses involved nominal activity labels, distinguishing a removed
object's mounting surface from a destination, a verb with a particle
and two reports of the same arrival time where one referred back to
the location. We tested the corrections on separate examples with
wrong directions, a different origin, a different actor, competing
places and mismatched dates. A second change uses a directed residence
record for a named field only if the delivered version also carries
the relevant value and scope. The known cases guided these changes.
Only the four reserved histories measure their transfer to new inputs.

## Performance and reliability

Use the [paired arrival schedules](m17-service.md) with the earlier
reader first in blocks one and three. Use a fresh copy of the indexed
100k store per trial, release CLI and loopback TLS. Keep all 12,000
scheduled attempts, including late vectors and failures. The
scheduled-arrival percentile index is `floor(n × q)`, zero-based.
Use the same 10-second capacity trials for each workload with pool
64, followed by five-second 100-agent trials at 4, 16, 32 and 64.
Keep unrelated builds and benchmark loads off this worker during
the timed runs.

Repeat [the archive and engine workloads](m16-scale.md) with real
vectors and without them at 1k, 10k and 100k. Report process high
water, sampled SQLite file sizes and separate daemon and CLI peaks.
The maximum across 31 Recall calls is the archive p99. Keep that
separate from scheduled latency. Use the [test commands](verification.md)
with `AGENT_MEMORY_REQUIRE_MODEL=1`, serial test threads, all six
ignored measurements, the three standard trace modes, extended
traces, saved replay, date, extraction, network and recovery checks.

## Repeating the scheduled trials

[arrivals.py](../../../tools/m17/arrivals.py) is a standalone Linux
replay of the measurement client. Use Python 3.12 and the standard
library. The [first 300 queries](../../../tools/m17/arrival_seed.txt)
are synthetic timing inputs. The program rebuilds and checks the
requested 1,000-line list from the [M5](m5-results.md) and
[M10](m10-m11-performance.md) protocols. Each trial consumes 600
queries. Seeds 42, 43 and 44 determine the operation order.

Prepare a disposable 100k fixture with `agent-memory-bench remember-e2e`
using `--sizes 100000 --calls 100 --work "$work"`, then stop the
fixture daemon. Use one fixed source directory for both builds.
The historical measurements used the stored M6 fixture. Rebuilding
it on another revision may change the document vocabulary and
timestamps. The runner copies the fixture into a private temporary
directory, issues a local test token and runs only on loopback.
Keep the original fixture private. It contains test credentials.

Use the release CLI and embed-enabled daemon for each revision.
For each schedule run the six trials in order, first M16 then M17
for trial 1, M17 then M16 for trial 2, and M16 then M17 for trial 3.
For example, with the paths and trial variables set, run

```sh
python3 tools/m17/arrivals.py --store "$work/n100000" \
  --cli "$cli" --daemon "$daemon" --model "$AGENT_MEMORY_MODEL_DIR" \
  --schedule "$schedule" --trial "$trial" > "$build-$schedule-$trial.json"
```

Each run emits one JSON report with all scheduled calls, the
daemon high-water mark in KiB and binary and query hashes. Failed
calls produce a nonzero exit after the report is written. Keep
those reports. A setup error yields no usable measurement.
[summarize.py](../../../tools/m17/summarize.py) checks the build,
query schedule and trial order before pooling. For example, run

```sh
python3 tools/m17/summarize.py m17-long-1.json m17-long-2.json m17-long-3.json
```

For the delay analysis, the zero-based index gives the due time
in 40 ms steps. An earlier call at index `i` was still pending at
index `j` when its `ms` exceeded `40 × (j − i)`. Each row has
`wait_ms` before launching the CLI and `elapsed` for timed engine
work in whole milliseconds. Subtract both from `ms` on that same
row to estimate the remaining overhead.

We checked the two query hashes, all 12,000 recorded operation
positions and the pooled summary against the original measurements.
An additional live validation used the rebuilt M17 store and the
second long schedule. All 1,000 calls completed with one late vector.
That trial is excluded from the three-pair comparison.
