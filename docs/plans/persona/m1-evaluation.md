# M1 · Stateful persona evaluation

This command replays authored histories against the real Rust engine and either a fresh SQLite store or the in-memory backend. It measures **retrieval and policy outcomes**. It does not generate downstream answers, invoke a remote extractor or assess whether a host obeys a rule. The existing suites, LongMemEval adapter, runtime, schemas and model defaults remain unchanged. Within this harness only, graph expansion waits for vector work and the Recall deadline is 10 seconds. Use the end-to-end harness to assess the service SLA.

## Run it

From the repository root, build the benchmark and set `AGENT_MEMORY_MODEL_DIR` to an installed embedding model for the vector runs. Use a fresh output directory. The following commands include a small offline smoke check, a repeated real-model run and two consistency checks.

```sh
AGENT_MEMORY_GIT_SHA="$(git rev-parse HEAD)" cargo build --locked --release -p agent-memory-bench
bench=target/release/agent-memory-bench
out="$(mktemp -d)"
"$bench" persona --backend memory --server --vectors off --out "$out/smoke.json"
"$bench" persona --backend sqlite --server --vectors on --personas 4 --iterations 2 --out "$out/fit.json"
"$bench" persona --backend sqlite --server --vectors off --mode immediate --out "$out/now.json"
"$bench" persona --backend sqlite --server --vectors off --mode reopened --out "$out/reopen.json"
```

For scale, start a separate process per size to isolate peak RSS. The larger cases perform real durable writes, so allow time and disk proportional to the workload. Record the vector mode. This example isolates lexical and graph behavior.

```sh
for size in 0 1000 10000 100000
do
  "$bench" persona --backend sqlite --server --vectors off --sizes "$size" --out "$out/size-$size.json"
done
```

| Argument | Meaning |
|---|---|
| `--out FILE` | Required JSON report. The compact summary also goes to stdout. |
| `--backend sqlite\|memory` | SQLite with FULL foreground durability by default. Each iteration starts clean. |
| `--server` | Use the in-process server gateway. Agent calls use issued tokens. The harness vouches for the admin. Required for raw hook handling. This excludes socket, process launch and TLS time. |
| `--split fit\|confirm\|heldout` | Defaults to fit. Select a distinct story family with separate principal names, phrasing, calendar window and distractor domain. Reserve heldout for a frozen candidate. |
| `--seed N`, `--personas N` | Defaults to 42 and 1. Each split has four principal profiles. Additional indices reuse profiles with changed time and background. They are variations of the same family. |
| `--sizes N,N,...` | Distinct counts of additional background Remember writes. Default 0. Shared records retain their age and contents. Every fifth entry is domain-adjacent. At 100k the archive spans about 694 days. |
| `--iterations N` | Default 1. Repeat the same fixture on new stores to detect variation. |
| `--mode immediate\|settled\|reopened` | Immediate holds stage work for the authored sequence. Settled drains before each checkpoint. Reopened also closes and reopens SQLite before reads, or after a capacity write and before inspection. Reopening volatile memory is unsupported. All modes preload the background in bounded batches. |
| `--vectors auto\|on\|off` | Auto loads the available real model. On requires it. Off explicitly skips loading. The report records the loaded embedding space and weights hash. Individual calls can still report vector degradation, including historical reads. No cross-encoder is enabled. |
| `--strict` | Return 1 unless the entire report passes, including all capabilities and stable rankings. Without this flag product failures remain visible in JSON and stderr. An execution error or blocked case still returns 1. Invalid arguments and harness failures return 2. |

Use `--strict` for a release check. The initial benchmark deliberately exposes open failures and missing capabilities. An exit code of zero from a diagnostic run only confirms execution. Parse counts in the existing suites as well.

## Evidence boundary

```text
Authored requests -> fresh engine / server -> normalized observations -> case join -> score
Separate annotations ----------------------------------------------------^
```

The testkit modules live in `crates/agent-memory-testkit/src/persona/`. The standalone command lives in `apps/agent-memory-bench/src/persona.rs`.

- `archive.rs`, `cases.rs` and `continuity.rs` author one ordered history and one independent annotation per checkpoint. A session key maps to a neutral session ID. Only a designated ref placeholder can resolve an earlier logical label to a real engine ref. The engine never receives gold, case IDs, category names or scoring tags.
- `replay.rs` uses the virtual clock and real backend. It records memory order, episode ref and zero-based message sequence, delivered rules, readable typed and rendered surfaces, warnings, degradation and timing. A failed setup blocks dependent work. Independent capacity probes compare stored messages against the complete sanitized input. Real success with missing bytes is a measured failure.
- `score.rs` evaluates independent memory and snippet groups at 10. Each group lists alternatives. A group can earn one hit, and a distinct returned ID can satisfy at most one group. Ordered augmenting paths maximize hits at each prefix. Duplicates consume slots. Forbidden IDs and text are checked on all collected surfaces, including results past rank 10.
- `report.rs` rejects missing or duplicate joins, fingerprints requests and annotations, and reports category, method, size and run breakdowns. The optional build SHA is supplied at compile time. Record working-tree changes separately. Unknown refs preserve their actual positions and trigger a diagnostic.

### What the checkpoints cover

| Group | Evidence or policy under test |
|---|---|
| Facts and preferences | Personal routine, explicit replacement, previous state and a compatible preference. |
| Temporal | Residence before and after a late report, both sides of the effective boundary, ordering, duration and yesterday. Ordering and duration require both endpoint records. |
| Multi-hop | One session assigns a partner and a different session records that person's duty. Both records are required. |
| Conflict and ambiguity | Incompatible reports and two possible orientations. Finding both records alone cannot demonstrate an explicit conflict or clarification decision. |
| Absence | Three near misses per story plus negative controls for time, eligibility, erasure and hook relevance. Inspect each category separately. |
| Continuity | Agent identity, a mandatory rule, a touched watchpoint and an untouched control. |
| Evidence and privacy | Future episode with a current control, injected summary and tool text with opt-ins toggled, trusted text, episodes disabled, and person-scoped Forget followed by current and historical reads. |
| Boundaries | Raw hook sanitization separated from retrieval relevance, and two-message ASCII and multibyte captures at 262143, 262144 and 262145 bytes. |
| Explicit gaps | Knowledge-revision reads, scheduled commitments and the pause/erase/resume leased-worker scenario. The last is a missing replay capability. No stub counts as a pass. |

Some assertions intentionally test *proposed* stronger policies. Current Context delivers always-rules while Recall normally delivers rules connected to relevant seeds. Two episode-only probes ask whether current mandatory policy also reaches those reads. Current person forgetting pseudonymizes. The stronger check also forbids the person-specific fact and snippet after removal. A pseudonymized return should not be described as disclosure of the original name. Review the [M2](m2-accuracy.md) and [M4](m4-hygiene.md) decisions before changing those semantics.

## Read the report

`schema` is `agent-memory/persona/1`. Every row is keyed by split, seed, size, persona index, mode, backend, iteration and case ID. The fixture BLAKE3 includes the request sequence and expected answers, excluding returned refs, timings and engine responses. Compare identical fixtures across stores. This version contains only synthetic data. Reports include returned text and should be handled as sensitive if future fixtures contain personal information.

- `summary.cases` counts all executions. `distinct_checkpoints` counts each size/persona/checkpoint once. `first_iteration` gives the corresponding scores without repeats. `changed_rankings` compares ordered logical memory and snippet IDs with iteration zero. Multiple repeats of the same story provide no additional independent personas.
- `completed = passed + failed`. Add errors, blocked and unsupported to obtain cases. Every declared checkpoint gets a row. There is no implicit skip path. A partial suite cannot pass.
- `primary_at_10` and `snippets_at_10` are macro-averages over completed rows with the respective gold groups. Recall is hits divided by groups. Precision uses the actual number of returned slots through rank 10. F1 is twice the hits divided by the sum of those two denominators. MRR uses the first hit. NDCG discounts a hit at rank r by 1/log2(r+1), normalized against min(10, group count) ideal hits. A missing positive scores zero. Inapplicable metrics are null.
- Complete evidence requires every group. A complete ranking can still fail policy. For groups {a} and {b,c}, results a,x,c give recall 1 and F1 0.8. Results a,a,x give recall 0.5 and F1 0.4. One forbidden snippet fails the checkpoint regardless of primary recall.
- Absent probes count any returned factual memory or snippet as injection. Rule delivery is separate. Empty output and an explicit abstention are distinct. Precision of explicit abstention is null if there are no explicit abstentions. Report the ordinary near-miss category separately from all negative controls.
- `by_size` separates categories and methods. Elapsed microseconds measure the actual in-process operation. Setup, drain, reopen and capacity inspection are outside the timed call. Percentiles use nearest rank over completed probes. Tokens use engine accounting. `process_peak_rss_kib` uses Linux VmHWM when available and includes fixtures, models and the harness. It is not daemon RSS.

See [M1 measurements](m1-results.md) for the frozen check and limitations. The [handoff index](README.md) defines the next review.
