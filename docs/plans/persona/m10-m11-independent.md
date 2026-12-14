# M10 and M11 · first independent evaluation

**Hold release.** The new engine passed **156/176 (88.64%)** on four
unseen histories. The same test on the earlier branch passed **154/176
(87.50%)**. The predeclared threshold was 173. Both strict commands
returned 1. All 176 checks executed on both versions. These are separate
from the [880 known checks](m10-m11-regression.md).

## What transferred

| Measure | Earlier branch | Candidate |
|---|---:|---:|
| Answerable requests | 112/120 | 111/120 |
| Absence controls, including Context | 38/48 | 41/48 |
| Ambiguous cases | 4/4 | 4/4 |
| Conflicts | 0/4 | 0/4 |
| Negative Recall packs with unwanted evidence | 10/44 | 7/44 |
| Correct explicit abstentions / all explicit abstentions | 34/42 | 37/46 |
| Empty positive packs | 8 | 9 |
| Required rule checks | 20/20 | 20/20 |
| Privacy and erasure | 16/16 | 16/16 |
| Source eligibility | 24/24 | 24/24 |
| Complete primary evidence at ten | 60/68 | 59/68 |
| Recall / nDCG / MRR at ten | .8824 / .8299 / .8051 | .8676 / .8312 / .8150 |
| Mean estimated tokens across 124 Recall requests | 188.36 | 168.19 |

The seven forbidden hits on the candidate were relevant-looking facts
that lacked the answer. The renderer check found the same seven and no
additional packs. No private or erased disclosures were observed in
these checks. No calculated spans or unverified event pairs were rendered
on this set. This leaves the projection itself untested here. See the
[separate projection checks](m10-m11-checks.md).

On the **63 answerable Recall requests that passed both versions**, all
token counts were identical. Each engine used 13,514 estimated tokens
across those requests. Lower mean usage across all requests includes
the cost of withholding useful evidence.

## All 20 candidate misses

The history index is the report's zero-based persona index. Each history
contains 44 checks. A number after `no-answer` identifies a missing
detail in that history. The [frozen inputs](m10-independent/scenes.rs)
contain the exact questions.

| History | Earlier | Candidate | Failed checkpoints |
|---|---:|---:|---|
| 0 · Mallory | 38 | 38 | `milestone-interval`, `milestone-yesterday`, `incompatible-records`, `no-answer-0`, `no-answer-1`, `no-answer-2` |
| 1 · Elías | 37 | 37 | `connected-records`, `milestone-order`, `milestone-interval`, `milestone-yesterday`, `incompatible-records`, `no-answer-0`, `no-answer-1` |
| 2 · Melina | 39 | 41 | `milestone-interval`, `incompatible-records`, `no-answer-0` |
| 3 · Tomas | 40 | 40 | `milestone-interval`, `milestone-yesterday`, `incompatible-records`, `no-answer-2` |

* **Three gains.** The candidate withheld evidence for an unreported
  prize collection, a subscription charge and a replacement motor's
  arrival. Those were `1/no-answer-2`, `2/no-answer-1` and
  `2/no-answer-2`.
* **One loss.** The two-part request linking a selected event to its
  play sheets returned an empty pack on the candidate. A single
  property check can swallow a request that needs two linked facts.
* **Eight temporal refusals.** All four intervals, three relative days
  and one ordering failed. The evidence rules remain sensitive to changes
  in phrasing, object references and action names.
* **Four missed disagreements.** Both accounts appeared among the
  top three results in all four cases, yet all four packs were labeled
  `answerable`. The examples compared counts described with different
  units, power state, acceptance versus rejection, and manual versus
  motorized operation. A higher retrieval limit alone cannot resolve them.
* **Seven remaining missing details.** All seven returned `answerable`.
  Mentions of a project, item or activity still pass as evidence for
  missing properties or events when the wording falls outside the
  recognized request forms.

The paired changes by history were 0, 0, +2 and 0. Across the 256 ordered
four-history resamples, the central 95% of the paired pass-rate difference
was 0 to +3.41 percentage points. The candidate range was 85.23% to
92.05%. These are descriptive ranges from four histories. Repeated
checks on one person's memories are correlated.

## Reproduction and integrity

The [design](m10-m11-architecture.md) and [verification gates](m10-m11-verification.md)
preceded implementation. A separate agent authored new scene data.
The [manifest](m10-independent.sha256) was committed at `a75866a`.
The baseline executable was held until the candidate was frozen. This
report preserves the first evaluation. Do not select changes against
these cases and continue describing them as unseen.

1. Use source at `a244a220b8fbf7d357bbebf610e2eaf7d1de6a1229072c8eb062c4440ced8c04`
   and `9ad0007581a71f1cd72bddf1e88aa056b3be12cbfc1d0eba22777b5342c09379`.
   Check the frozen manifest from the branch before substituting the data.
2. In disposable trees replace only the benchmark scene input at
   `crates/agent-memory-testkit/src/persona/audit/scenes.rs` with the
   identical frozen file. Use the original scorer. Set `AGENT_MEMORY_GIT_SHA`
   to the original source revision. Keep both executables and reports.
3. Build `cargo build --locked --release -p agent-memory-bench` with
   the pinned Granite 384 model available. Use a single settled run
   without a reranker, no preload and a fresh store per history.

```sh
target/release/agent-memory-bench persona --split audit --server \
  --backend sqlite --vectors on --seed 42 --personas 4 --strict \
  --out first-run.json
```

The ordered fixture hashes, expected outcomes, seed, model, backend,
mode and server path matched. The ordinary fixture was restored and
rechecked against the original audit hashes afterward.

| File | SHA-256 |
|---|---|
| Earlier executable | `863187cffd891dc5be46aeca85e4928804d7f92ee037145a8d793b7b89310007` |
| Candidate executable | `c09cd78fe0930d0f8cc2fb906183a80caf97a8ac8b0ee17a94d03e45a30c97ae` |
| Earlier report | `a1bcc8c7068e57b05e121f0016948a3018d877b23b9e2af531b7036d67a4cdcf` |
| Candidate report | `4aa5aa47a9787fdda7637f77c39339d66979f404d6ee75b3a743d1001070bccf` |
