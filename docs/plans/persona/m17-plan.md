# M17 · Implementation and evaluation plan

[Architecture](m17-architecture.md) · [M16 reference](m16-scoreboard.json)

## Freeze the comparison

Use M16 `a93f745`, whose application sources match the tested
`1737097`. Check the source diff and saved executable hashes.
The existing 44 histories consist of the ten groups in
[m16-quality.json](m16-quality.json) and the four M16 histories.
Reuse the registered M15 identity repair once. The baseline is
1,781/1,936, 658/792 supported Recall and 0/484 unsupported exposures.
Use the first iteration, seed 42, Granite 384, server, SQLite, settled
reads, the same budgets and the existing paired scorer.

Commission four new independent histories in a separate assignment.
Check the setup, clock ordering, identities and generator contract in
an export without inspecting Recall. Pin the fixture and all seven
scoring inputs with SHA-256 before integrated scoring. Keep the new
history contents and responses away from the implementation until
the engine and comparisons are frozen. Retain the first run even if
a test or design error emerges later.

## Parallel work after design review

| Owner | Scope | Test for failure first |
| --- | --- | --- |
| Encoder | Query projection kernels and embedding parity tests | Unsupported processor, token boundaries, offsets, untouched document and fallback paths |
| Storage | SQLite maintenance vacuum and privacy tests | Temporary schema, restore on failure, physical deletion, reopen, WAL and snapshot invariants |
| Event evidence | Existing chronology modules | Wrong participant, date window, reversed action, planned or cancelled event, ambiguous pair |
| Subject and state | A bounded place relation check in the decision layer | Wrong subject or object, a destination instead of a residence, superseded state, negation, conflicting place |
| Related accounts | Existing linked and disagreement modules | Missing or different bridge, same source, differing scope or timestamp, two compatible reports |
| Independent evaluation | Isolated fixture and preflight only | Broken identity, chronology, inconsistent expectations |
| Coordinator | Storage and service profiling, integration and routing, negative tests, review, branch, scoring and decision | Evidence lost during packing, privacy, hidden regressions and accidental feature changes |

1. Keep file ownership separate. All production paths remain Rust and
   under the existing unsafe-code policy. Keep each Rust file below
   800 lines. Do not copy fixture strings or query-specific vocabulary
   into production. Avoid changes to the protocol, persisted data,
   timeline contract or background model.
2. Run focused unit and integration tests and minimal counterexamples.
   Check the SIMD result against the former kernel and the general
   implementation on supported shapes. Reject a faster implementation
   if it changes stored embeddings or weakens quality. Validate scratch
   handling on a real SQLite file and inspect the linked VFS behavior.
3. On a shared two-CPU worker, serialize final release builds and load
   trials. Run diagnostic comparisons before freezing. Compare every
   changed delivery and all failures. Remove changes that fail the
   controls. Preserve failures and describe any corrective trials.
4. Freeze the reviewed runtime sources and ordinary, independent and
   control binaries. Use separate exports with only the scenario file
   changed. Compare the same previous and new readers with `persona_pair`.
   Check all 1,936 known cases before scoring the four independent
   histories. Verify all inputs, ranks, evidence surfaces, token costs
   and outcomes. Restore the original audit and compare its full output.

## Decision criteria

* Complete all 176 new checks and require at least 173 passes.
  Require no unsupported exposure, rule omissions, unsafe disclosure,
  missed disagreement or incorrect date handling. Count abstentions on
  answerable requests and distinguish a qualified lead from a fact.
* Repeat the evidence matrix on both stores, alternate wording, runtime
  modes and the same 35 public questions with fresh ingestion. Preserve
  previously disclosed failures. Use no test-specific changes to data,
  ranking, timeouts, thresholds, or expected answers.
* Run locked workspace tests with Granite, code generation, ignored tests,
  trace suites, crash checks, extraction replay, calendar, lexical,
  reranking, fusion, archive, CLI, fleet and transport checks. State
  missing host facilities and unavailable replay inputs. Process kills
  cannot establish block-level fault tolerance.
* Use the [same paired schedules](m16-service.md) for both builds on a
  warm indexed 100k store. Include all attempts, vector degradation,
  client and server timing, daemon and client RSS. Report p50 / p95 /
  p99, individual trials, cold-query cost and full archive peaks at 1k,
  10k and 100k with vectors both ways. Keep 25 ms median and 75 ms p99
  for Recall, 15 ms p99 for Capture, 512 MiB memory, and 2,000 / 10,000
  durable acknowledgements per second for one / 100 agents. No release
  when critical criteria remain open.
* Publish the measured results and decisive failures on the existing
  branch. Keep diagnostics separate from shipping code. No merge or
  deployment during this evaluation.
