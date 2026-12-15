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

## 5. Public pilot review before independent scoring

The first implementation at `256aedd` tied the M14 public result on
every question. Seven of the 30 positive queries had all target turns.
Twenty-two had no turns and one had partial coverage. Two of five
negative queries returned turns. The new audit is still sealed.

The conversational sources show a representation gap. One turn can
introduce an object, refer to it in a later clause or give a value
before the name of its property. The initial selector requires the
literal subject and predicate together and in a fixed order. Review
three bounded changes in isolation before selecting a candidate.

1. Reuse an explicit first-person subject inside one contiguous
   passage. Require one compatible antecedent, a present assertion
   by that speaker and an unambiguous object. Keep both clauses in
   the visible quotation. A hypothetical change, a second possible
   object, attributed speech or a missing value defeats the proof.
2. Compare the property, owner, preference, value and object
   independently of which side of a copula contains the value.
   Normalize equivalent spelling and word order. Require explicit
   scope. Withhold an unrelated product, tentative value or denial.
3. For an open request for ideas, recognize a topic in a preceding
   first-person goal. A source must support that same goal with
   distinctive anchors. Continue to withhold unsupported factual
   answers and to label contextual leads on both surfaces.

Keep the primary evidence limit and the 400-byte complete passage
limit. Develop on synthetic minimal pairs. Compare the same 35
public questions, ordinary persona panels and matrices before
freezing. A positive transfer change is development evidence only.
Retain the first pilot and run the independent protocol once.

## 6. Disclosed regression review

At `a4ef046` the matrices agreed with M14, but the 36 histories
showed two gains and five losses. Four requests for personal locations
lost their episode witnesses. The new personal reader only checks
memory rows. One request for two steps of a named project lost both
observations because a project introduced by “in” had to match a
physical venue. All five losses were abstentions.

Preserve the following distinctions before freezing the reader.

* Carry user-role eligibility from the episode generator for at most
  ten visible messages. Use the existing placement proof on a single
  intact statement from the user. Reject external, attributed, injected
  and non-user turns, even when the caller can retrieve them for other
  purposes. Withhold conflicting or denied placements. Do not treat
  the role as independent authentication of a person's identity.
* Keep named work as a project frame. Match both observations to the
  frame and retain the interval warning. Keep location checks for
  physical venues. Verify a different actor, project and site.
* Repeat the full disclosed comparison, matrices, public sample and
  service schedule on the resulting release binaries. Keep the new
  histories sealed until then.

## 7. Reader policy after the first complete service schedule

The pilot with unconditional release helped in an overloaded trial.
In three alternating pairs at `a4ef046` the baseline had no busy
errors and the policy serialized otherwise concurrent lexical search
and embedding. On 1,800 long requests it increased late vectors from
120 to 275. On short requests it increased them from 59 to 103.

Keep the original pressure flag and the fast path for an isolated
reader. Yield a cold reader earlier when another Recall already holds
a lease and at most one more Recall slot is available. If no separate
ordinary reader can exist, yield on the first cold query. Keep this
decision nonblocking. Verify the isolated, intermediate and saturated
cases independently. Recheck all budgets and publish both schedules.
