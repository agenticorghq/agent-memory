# M4 · Retention, corrections and person removal

The implementation at `a70c7f2` uses the existing per-agent writer and pipeline. The
[design](m4-hygiene.md) describes additional experiments. A new queue, a new policy
service and a second copy of the archive were unnecessary for the changes below.

## What changed

**A correction can arrive years later.** The Link job looks up the affected subject and
predicate in its transaction. Up to 64 neighbors are eligible for comparison. Support needs
compatible values, authority, ownership, visibility and validity, with independent provenance.
A partial ancestry walk cannot prove independence. Replay still covers the recent window and
late outcomes. An exact typed duplicate preserves its references and citations without
counting as another witness. Legacy untyped re-encounters retain their first activation credit.

**Maintenance revisits protected rows.** Pins protect the summary and detail. Eligible important
facts receive protection, and independent corroboration can keep a summary warm. Checks
consider up to 16 supporting witnesses and exclude stale, hidden and contradictory evidence.
The 200-row sweep schedules protected items for another look within a day or at an earlier
expiry. Removed pins and missing evidence can change that decision. The sweep does not
proactively restore already archived details or cold rows with no pending check.

**A lease no longer suffices to write derived content.** The writer verifies expiry, token,
privacy generation and the applicable source snapshot. It rejects a result built from
superseded evidence. Reflection advances its watermark at completion and requires independent
sources. A corrected source can exclude a prior insight from automatic recall while leaving
the original evidence traceable. Drain outstanding workers before upgrading. An old claim
without sufficient evidence is rejected, and an older reflection watermark may already have
advanced past the evidence needed for a retry.

**Person removal covers merged identities.** A preview uses a read snapshot. Confirmation
fences the whole group during cleanup and invalidates cached material. Imports check
completed person-removal receipts against the target before applying any batch and recheck
the privacy generation in the write lane. This blocks an older export on that target even
with the overwrite policy. A new empty store cannot know which removals occurred after a
backup was taken. Keep a current removal ledger outside the backup and reconcile before
exposing a restored copy. Only import trusted exports. A stream hash detects corruption
and supplies no proof of origin. Pseudonymization leaves non-identifying history and
placeholders. Operators still own backups, offline copies and external processor retention.

**Immediate reads use explicit subject evidence.** Before entity linking finishes, an exact
subject phrase in an eligible pending assertion can establish attribution. A partial name
or an object alone does not establish it. This addresses five earlier failures per store
without waiting for a background job or changing the gold answers.

## Focused checks

All 96 tests in the focused release run passed. Two-store tests include support after 760
days, two decay sweeps at each of days 1, 30, 180 and 730, a queue larger than one batch,
shared ancestry, stale projection and reflection, lease expiry, merged identity removal,
and import of pre-removal and scrubbed snapshots. An expired fact with salience 0.189
crosses the cold threshold just before day 180. The test verifies that boundary separately
from active rules, approved identity and a watched preference.

The previously unsupported persona probe now claims an extraction job in a separate
worker-enabled store, confirms person removal and submits the old result. A pass requires
a stale-reference conflict, absence of the identifying evidence and successful independent
work. The other cases retain their original extraction settings.

Settled, vectors off, one persona per run. Both server backends passed 44/44. Both engine
adapters passed 42/42 executed. Two additional cases use server hook parsing and remain
unsupported on the direct engine. Keep these denominators separate.

## Persona results

Seed 42, four profiles per split, settled server, local Granite vectors, no cross-encoder.
The table counts only the first fit iteration. The second returned the same rankings and
pass counts on both backends. Confirmation ran once on SQLite. Development and confirmation
use generated fixtures. They do not measure performance on arbitrary conversations.

| Measure | M1 fit | M3 fit | M4 fit | M4 confirmation |
|---|---:|---:|---:|---:|
| Passed / executed | 100/160 | 172/172 | 176/176 | 176/176 |
| Unsupported | 12 | 4 | 0 | 0 |
| Complete primary evidence at 10 | 64/64 | 68/68 | 68/68 | 68/68 |
| Primary NDCG / MRR at 10 | .9466 / .9375 | .9603 / .9412 | .9603 / .9412 | .9494 / .9265 |
| Complete episode evidence at 10 | 16/16 | 16/16 | 16/16 | 16/16 |
| False factual injections | 40/44 | 0/44 | 0/44 | 0/44 |
| Stale extraction rejected with surviving control | — | — | 4/4 | 4/4 |

Abstention precision was 1.0 on the 44 factual abstentions per split. Four additional
absence checks concern reminders. With vectors off, a one-profile immediate run passed
44/44 on each backend, including the five previously failing cases. SQLite also passed
44/44 after reopen and 44/44 under `--strict`. The invalid size control exited 2 as
expected. The extended S7, S10 and S11 controls passed 82, 54 and 122 checks. S10 also
passed with the model disabled. Calendar checks stayed at 72 exact dates and 24 correct
unresolved cases.

## Workspace and external controls

The locked release workspace at `a70c7f2` passed **832 tests** with zero failures
and five ignored (M3 had 814 passes). The short process-crash test, engineering checks,
real embedding reference, managed reload and generated-file comparison passed. The full
legacy suite reported 7,238 passes, zero failures and 61 skips on each of memory, SQLite
and server. The 100k-passage BEIR NQ lexical control scored .5297 NDCG at 10 and .7432
recall at 10. At 10k real embeddings, centered-code recall at 50 exceeded .99 on both
sentences and NQ questions with a 1,600-row shortlist.

The fixed LongMemEval-S sample stayed at 28/30 complete positives with .9722 recall,
.8302 NDCG, .7883 MRR and .2562 F1 at 10. A multi-session question missed three required
turns and a preference question missed one. All five unanswerable probes still returned
material. The controlled persona gains have no demonstrated equivalent on that sample.
The replay cache lacked all 20 requested extraction responses. No paid calls were made.

The network namespace, device mapper and LazyFS controls remain blocked by missing host
capabilities. Process kills and TLS loopback tests address different failure modes.

## Latency and resource controls

The [loopback TLS smoke](verification.md) uses a real query model against synthetic stored
vectors. The archive process was paused and workspace tests had finished. Each cell reports
p50 / p95 / p99 in milliseconds from 200 calls. One novel 10k call had a late branch.
No CLI call failed or reported a missing model.

| Operation | M4 at 10k | M4 at 100k | M3 at 100k |
|---|---:|---:|---:|
| Full Context | 1.90 / 2.21 / 3.13 | 1.78 / 2.60 / 4.14 | 1.84 / 2.50 / 4.31 |
| Matching ETag | 1.87 / 4.25 / 28.02 | 1.67 / 1.95 / 3.14 | 1.67 / 1.95 / 2.36 |
| Brief | 1.94 / 2.36 / 4.79 | 1.86 / 2.97 / 6.09 | 1.74 / 1.93 / 2.23 |
| Brief with matching tag | 1.91 / 2.46 / 2.91 | 1.88 / 2.05 / 3.63 | 1.90 / 2.15 / 3.22 |
| Novel Recall | 32.07 / 40.55 / 61.45 | 35.15 / 47.58 / 61.39 | 35.69 / 43.66 / 47.02 |
| Repeated Recall | 8.52 / 11.45 / 20.75 | 15.26 / 18.26 / 22.42 | 14.06 / 16.24 / 18.99 |
| Two-message Capture | 3.99 / 9.22 / 17.11 | 3.67 / 7.16 / 14.36 | 3.51 / 6.03 / 19.25 |
| Mean Recall tokens | 722.98 | 721.25 | 721.25 |
| Peak daemon KiB | 447,264 | 526,428 | 520,168 |

Brief reuse reduced the sent estimate from 140 to 48 tokens. Novel Recall missed the
25 ms median target at both sizes. The 10k matching-tag and capture tails also warrant
repetition. On 10k real embeddings, 300 in-process queries without rendering took
24.9 / 31.3 / 38.7 ms, including a median 16.3 ms waiting for the embedding and 3.2 ms
searching vectors. The 1,000-token rendered case took 25.4 / 33.6 / 39.2 ms, or
42.6 / 54.5 / 67.4 ms with the local cross-encoder. The separate fusion stress run
reported three late calls and a 1.02 ms median for fusion plus packing.

## Archive and write load

One settled profile per size on SQLite through the server. Each process starts from an
empty store. The 100k preload overlapped correctness work and was paused during timing, so
its elapsed time cannot measure throughput.

| Background rows | Vectors | Passed / executed | Complete primary at 10 | NDCG at 10 | Process peak KiB |
|---|---|---:|---:|---:|---:|
| 1,000 | Off | 44/44 | 17/17 | .8926 | 31,696 |
| 10,000 | Off | 44/44 | 17/17 | .8926 | 75,236 |
| 100,000 | Off | 44/44 | 17/17 | .8926 | 413,388 |
| 1,000 | Granite | 44/44 | 17/17 | .9091 | 411,416 |
| 10,000 | Granite | 44/44 | 17/17 | .9014 | 460,820 |

M3 executed 43/43 at each size and had the same evidence coverage and NDCG. M1 at
100k executed 25/40 successfully with 15/16 complete primary groups. This checks one
synthetic history at 100k without embeddings. The 100k hybrid latency control uses
synthetic stored vectors and cannot establish retrieval quality with 100k real embeddings.

With the original commit design, the 10-second capacity cells sustained 4,443
acknowledgments/s for one agent with 16 clients and 2,403 for 100 agents with one writer
each. Neither cell reported a busy or failed write. The Phase 0 rates were 5,376 and 2,266.
The 100-agent rate remains below the reference host's 10,000/s target. Shared virtual
disk and two-CPU limits apply to these observations.
