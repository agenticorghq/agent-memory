# M16 verification

[Architecture](m16-architecture.md) · [Plan and gates](m16-plan.md) ·
[Results](m16-results.md) · [Scoreboard](m16-scoreboard.json) ·
[Previous procedure](m15-verification.md)

## Pinned sources

The production candidate is `1737097`. It includes the episode and
assertion readers, the [offline model](../../../tools/m16/README.md),
the [noun hierarchy](../../../tools/m16/wordnet/README.md), the
bounded review and the checks for joint delivery. The ordinary release
executables used here have the following SHA-256 digests. Build paths,
compiler versions and environment settings can affect executable bytes.

| Executable | SHA-256 |
| --- | --- |
| Benchmark | `99c53e59dabba6e32bc40854297c690ef09faa7db7235e4fa3722a2b7431ee4d` |
| Daemon | `cd07aca47294ae5255d64e48d189cd66de32f59ddf65c48369a92d21c510099b` |
| CLI | `4e8bbafbbd7746f3674462dae682bafa54af68d7cb6f6a8e0f5569aa47b7232f` |
| Matrix | `342ddbec6a99d95b50a79dd42c465b5f7ba64577b7177cef1e4c4becfa638743` |

Use the [M15 workload](m15-verification.md) and [engineering commands](verification.md)
with the in-tree Granite 384 integration and the same model assets.
Set `AGENT_MEMORY_GIT_SHA` to the full source revision in each export.
Use `cargo build --locked --release -p agent-memoryd -p agent-memory-bench
-p agent-memory-codegen --features agent-memoryd/embed`, `cargo build
--locked --profile cli -p agent-memory` and release builds of the
`persona_pair` and `evidence_matrix` examples. Use separate Cargo targets
or explicitly invalidate the local sources after changing exports.
A previous artifact can otherwise survive a checkout with older source
timestamps. Check long literal strings from the fixture in each executable.

## Disclosed and independent histories

Use `0644076` or `c6ff401` for M13 and `ae9e0d1` or `fa0c51e` for M15.
The two revisions in each pair have matching engine and harness sources.
Keep the first iteration of each group. Use 4 personas, seed 42, Granite
384 with vectors on, SQLite, server, settled mode, the original budgets
and the standard cutoff of ten. Strict exit 1 denotes missed checks.
Require every scheduled case to execute before comparing results.

1. Run the ordinary fit, confirm, heldout and audit splits.
2. In disposable exports, substitute only
   `crates/agent-memory-testkit/src/persona/audit/scenes.rs` for the six
   other disclosed groups. Use each group's original manifest from
   M8/M9, M10, M12, M13 and M14. For M15 apply the pre-existing
   [identity repair](m15-identity.patch) and require the file digest
   `79caede439db4fdcf00abf62a0134823e39537acceda7d6b1fecfddb011704c3`.
   Count this four-history group once. The original incomplete M15
   evaluation remains on record.
3. For an ablation, build a second disposable export of the same
   candidate with the three direct calls to `relevance::score` in
   `decision/review.rs` and `decision/attestation.rs` replaced by
   `1.0_f32`. Preserve every eligibility, role, quotation, competition,
   budget, vector and warning check. This intervention measures the
   incremental contribution of learned scores. The noun table and
   deterministic support checks are present in both arms. Label these
   binaries independently, even when they have the same source revision.
4. For the independent test use the [sealed manifest](m16-independent.sha256)
   from `26fc1a0`. Its author worked separately from reader development.
   The authoring checks verified chronology, shape and identity creation
   with the [preflight](audit-identity-preflight.rs). Freeze all three
   builds and review the disclosed comparisons before scoring these
   histories. Never calibrate the reader against the independent results.
   Restore the ordinary audit source and check its full pass vector.

Use the same command for each substituted group.

```sh
agent-memory-bench persona --backend sqlite --server --vectors on \
  --seed 42 --split audit --personas 4 --strict --out "$report"
```

The [aggregate tool](../../../tools/m16/compare.py) invokes
`persona_pair` on all reader pairs within each group. It accepts a
manifest with group names as keys and reader-to-report mappings as
values. Use the same ordered reader keys in every group, for example
`{"fit":{"M13":"a/fit.json","M15":"b/fit.json","M16":"c/fit.json"}}`.
Run `python3 tools/m16/compare.py /path/to/persona_pair manifest.json`
on disclosed and independent groups separately. The output contains
counts, ratios, token totals, revision and input hashes. Each changed
checkpoint records the group, archive size, persona index, ID and
delivered statuses. Match by ID and fixture digest before pooling.
Cases in a history are correlated.

## Development checks

* [Source tracing](m16-witness/README.md) isolated all 16 missing
  excerpts in the repaired M15 group at selection. A first integrated
  development build repeated 129/176. The second returned 130 and the
  third 133. The third recovered three permitted tool values and one
  user message, with no losses or unsupported returns on that group.
  The pilots used diagnostic exports and never scored the new histories.
* On the public sample the first pilot matched 8/30 complete target
  turn sets at ten. The third reached 11/30, with three new complete
  conversation leads and two new incomplete leads. It reused settled
  stores. Use fresh stores for the candidate and the unweighted arm.
  Count qualified leads separately. The benchmark measures turn retrieval
  and cannot establish the correctness of a downstream answer.
* The first seven new synthetic scenarios were written separately from
  the reader. A one-token test initially treated the mandatory unmatched
  lines as optional. Before comparing readers, require the documented
  `rules_over_budget` warning and empty optional evidence in that case.
  M15 passed one of those seven. Add tests for competing instructions
  and the joint packing of an authored offer and independent attribution.
  Run `cargo test --locked -p agent-memory-testkit --test evidence_recovery`
  and `cargo test --locked -p agent-memory-core --lib read::recall::decision`.
  Each integration scenario exercises both backends.
* The scorer was trained on external articles. It ranks lexical passage
  features and remains vulnerable to high-overlap distractors. A direct
  claim needs an independently supported witness even at high scores.
  For contextual leads from personal conversation, select at most two
  distinct passages. Secondary leads must score within 20% of the first.
  A multi-anchor advice request can accept positive model odds. For
  a single distinctive shared term on an open goal require the closest
  semantic hit with cosine at least 0.8. These are engineering choices,
  without a population-level accuracy guarantee.
