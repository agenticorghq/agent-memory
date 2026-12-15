# M15 · Implementation and evaluation plan

[Architecture](m15-architecture.md) · [Baseline](m14-results.md)

## 1. Pin controls

Build the M14 branch tip `b819dde` in a clean tree. Verify the six
existing audit manifests. Keep the 36 disclosed histories (1,584
checks), both 1,920-case evidence matrices and the fixed 35 public
questions as regressions. Use the same scoring code, versioned models
and prompts, defaults, workers and budgets. Validate a fresh set of
four histories in an isolated tree. Commit fixture and harness hashes
before the candidate freeze. Only the fixture author sees that content
during development. Run the independent comparison once per version
after the freeze. Report any subsequent check separately.

## 2. Parallel work after design review

The coordinator owns integration, all Cargo jobs, final review and
publication. Keep production files below 800 lines. Avoid changes to
the wire, dependencies, scorers, existing test expectations and
model inputs. Every implementation includes local counterexamples.

| Owner | Files and interface | Required checks |
| --- | --- | --- |
| Independent controls | `m15-independent/scenes.rs` under this directory using the existing Scene contract | Four original histories, unambiguous supported and missing answers, chronology, no access to reader or prior outcomes |
| Personal evidence | `decision/personal.rs` and children, `select(query, rows) -> Option<Vec<(MemRid, String)>>` | Complete verbatim statements, actor swap, wrong object, absent value, conditional, multilingual boundaries, conflicting statements |
| Conversation | `decision/contextual.rs` and children, same interface | Requests for discussion or new guidance, distinctive anchors, missing topic, embedded factual question, preference, disputed or hypothetical claim |
| Report order | `decision/reports.rs` and children, `order_conflict(query, names, rows) -> Option<Decision>` | Directed propositions, reversed presentation, unrelated participants, equivalent accounts, plans, corrections and incomplete pairs |
| Calendar | `recall/chronology.rs` and children, existing `Selection` interface | Nominal and verbal forms of an occurrence, common frame, role reversal, ambiguity, timezone and missing endpoints |
| Reader admission | SQLite `readers.rs`, `recall/admission.rs` and reader pressure tests | Blocked encoder with spare capacity, cached call, ordinary read, epoch change, expiry, no additional wait budget |
| Coordinator | Decision dispatch, reference resolution, quoted spans, projection, trace and integration tests | Single versus multiple antecedents, scope, erased or untrusted inputs, revision, withheld witness, both wire and rendered output |

For both new statement selectors pass `&str` and `&[&Memory]` after
scope checks. Return `None` for an inapplicable request, an empty vector
for an unsatisfied request or a maximum of three matching sources. Use
only complete quotations of at most 400 bytes within the first 4 KiB
of a source. Limit request work to 384 bytes and 48 tokens. The
coordinator validates source identity, substring, length and pack
visibility. Keep contextual suggestions separate from direct answers.
Run the order check on eligible reports before temporal dispatch.
Use the personal selector only on appropriate single-source questions.
Review each diff and test both individual and combined behavior.

## 3. Decision points

* Preserve absence, conflict, erasure and privacy guarantees. Review
  any newly exposed evidence even if aggregate quality improves.
  Run tight budgets, alternate wording, record truncation and stale
  version controls. Verify event calculations from delivered endpoints.
* Use deterministic blocked-reader tests before timing. If a change
  trades fewer busy calls for more late vectors or a material capture
  or context regression, investigate and report the trade. Keep the
  same pool sizes and deadlines. Prefer the least invasive measured
  policy. Preserve one checkout for warm calls.
* Freeze the candidate and binary identities before independent scoring.
  Require all 176 cases, at least 173 correct, no unsupported negative
  evidence and no critical safety, conflict or date failures. Report
  new wins and losses, primary ranking and tokens on common successes.
  Count relevant context separately from factual proof.

## 4. Verification and publication

Repeat the [verification protocol](m14-verification.md) including
workspace tests, generated code, replay, recovery, both engines,
server, model-off and scale through 100,000 records. Use the locked
Granite 384 and seed 42 for strict SQLite audit. Measure the same
short and long schedules in three alternating baseline and candidate
pairs at 25 calls/s with eight workers on a quiet host. Include
capacity and resource costs. Record nonzero exits and unavailable
external facilities. Publish the exact revisions, limits and release
decision on the branch. Keep release on hold while any gate remains open.
