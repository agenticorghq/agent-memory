# First independent M8/M9 comparison

**Hold release.** The candidate passed 154/176 checks (87.5%). M7 passed
149/176 (84.7%). The [predeclared minimum](m8-m9-verification.md) was 173.
Both strict commands exited 1. Both completed all 176 checks. Four
histories are too few to establish a population accuracy or a reliable
gain. The score improved by five checks, with 14 gains and nine losses.

The main problem is **withholding useful dated evidence**. Every new
interval request lost both sources. A memory subsystem can protect the
host from a bad inference by declining to compute a value, yet still
leave the host worse off if it cannot recover evidence of two real
experiences. The host should not rely on this build alone to reconstruct
a timeline.

## Independent outcomes

| Check | M7 | M8/M9 |
|---|---:|---:|
| Positive requests | 118/120 | 113/120 |
| Designed absence, including four Context checks | 29/48 | 39/48 |
| Ambiguity | 1/4 | 1/4 |
| Conflict | 1/4 | 1/4 |
| Correct refusals among negative Recall requests | 25/44 | 35/44 |
| Precision of explicit refusals | 25/26 (96.2%) | 35/43 (81.4%) |
| Empty positive packs, including expected ambiguity or conflict | 1 | 8 |
| Structured evidence on negative Recall | 13/44 | 9/44 |
| Additional negative Recall with evidence only in rendered text | 6/44 | 0/44 |
| Complete primary evidence at 10 | 67/68 | 60/68 |
| Precision / Recall at 10 | 0.335 / 0.985 | 0.559 / 0.882 |
| MRR / NDCG / F1 at 10 | 0.879 / 0.910 / 0.445 | 0.806 / 0.829 / 0.619 |
| Complete snippet evidence at 10 | 16/16 | 16/16 |
| Mandatory rule misses | 0/20 | 0/20 |
| Mean / median / p95 tokens across 124 Recall calls | 297.4 / 286 / 542 | 211.7 / 86 / 542 |

Fewer unsupported packs reached the host. The refusals also became
less reliable because eight cases that needed evidence got an empty
pack. Shorter output alone cannot establish an efficiency gain. Both
builds hit nine prohibited distractors. Every hit was a topically
related record in a missing-answer case. No private, erased or untrusted
source violation was observed on these histories.

## Where the scores moved

| Ordered history, 44 checks each | M7 | M8/M9 | Change |
|---|---:|---:|---:|
| Rescue communications | 36 | 40 | +4 |
| Mobile library | 37 | 39 | +2 |
| Radio production | 39 | 38 | −1 |
| Conservation | 37 | 37 | 0 |

The four histories and all questions within each were kept together.
Enumerating the 256 ordered resamples of four histories gives a descriptive
95% range of −1.14 to +6.82 percentage points for the paired change.
The range includes zero. Separate profile ranges were 82.4–87.5% for
M7 and 85.2–89.8% for M8/M9. The 1,920 development variations are
excluded from these figures.

- **14 gains.** Four irrelevant hooks and six source-exclusion requests
  stopped returning unsupported content. Two address lookups recovered
  the correct state. Two absent properties were correctly refused.
- **Nine losses.** Four intervals, two event orders and one relative-day
  lookup returned empty packs. Two previously refused property requests
  exposed distractors.
- **22 total misses.** Seven temporal lookups, nine absence checks, three
  unresolved choices and three conflicts. The remaining conflict cases
  illustrate why retrieving competing records does not establish that
  the engine understands the disagreement.

## What the interval failures mean

The [unchanged audit](../../../crates/agent-memory-testkit/src/persona/audit.rs)
requires the right status and both source groups for an interval. It
does not require a calculated answer. M7's four passes mean the host
could see the two sources. M7 had no structured interval field.
M8/M9 returned no sources on these requests. A separate [paired
exercise](m8-m9-paired.md) tests the computed span directly.

The [new histories](m89-independent/scenes.rs) describe the same
activities in different ways. A request can call a count and scan an
inventory, refer to a relay installation as putting it in place, or
describe dispatching a sample as sending it away. The verifier relies
on word forms and bounded clause matches. It rejects a pair when it
cannot establish one distinct witness for each endpoint. Success on
regularly worded scenarios did not transfer to these questions.

The next design should separate two decisions. First, decide whether
the host can safely inspect a set of relevant observations. Second,
decide whether the engine can certify a particular order or interval.
Keep wrong-subject, single-endpoint, hidden, ambiguous and over-budget
pairs out of calculated answers. A host needs an explicit uncertainty
signal for uncategorized evidence. Validate that interface and its
cost on different histories before claiming improvement. These four
histories are now disclosed.

## Reproduction and integrity

1. Use clean source trees at `34c77728c480be4b7b626f113549ebb95e5044138bf6b8e9a660a062b0488dd0`
   and `8620d9e6c0d0f7e323dc72c09546133c876d2a6578641393da7c95f942173956`.
   Verify the original [M7 manifest](m7-audit.sha256) and the [new
   manifest](m89-independent.sha256) published in `a5813bd`. The lead
   froze the candidate before opening the answers. An independent agent
   authored the scenario data. No runtime or scorer changed for this test.
2. In each disposable tree replace only
   `crates/agent-memory-testkit/src/persona/audit/scenes.rs` with the
   frozen alternate scene file. Keep the two build outputs separate.
   Set `AGENT_MEMORY_GIT_SHA` to the corresponding revision and
   `AGENT_MEMORY_MODEL_DIR` to the same Granite 384 model. Use a single
   iteration, no preload, no reranker and settled mode.
3. Build with `cargo build --release --locked -p agent-memory-bench`.
   Use the command below once per build. Capture the reports and exit
   codes even when strict mode fails. Verify the four ordered history
   hashes, expected outcomes, seed, model weights, server and mode agree.

```sh
target/release/agent-memory-bench persona --split audit --server \
  --backend sqlite --vectors on --seed 42 --personas 4 --strict \
  --out first-run.json
```

| Original artifact | SHA-256 |
|---|---|
| M7 report | `e2efdbb90add8d79ef3322aba2be2fdb913e90b5e0e0f7fac5d76a85c7e15251` |
| M8/M9 report | `c60820b969df2c3b8ce49ad177f4b9f39ec6cb0cbb9f9be56176f149e46ee660` |
| Model weights | `c359dc278c8629c64f62073c112a7ac6eb2d2af01f45bddc683b5ff1470743ee` |

Reports include timings, so a replay should compare histories and
answers. The hashes identify the original files.
