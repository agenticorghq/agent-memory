# M3 · Turn-start briefs and commitments

The [interface guide](../../agent-memory-interfaces.md#compact-brief) defines the client contract.
The [design](m3-hydration.md) also contains longer-term proposals. The implementation uses
one-shot UTC deadlines, an authorized host polling for due work and explicit acknowledgments.
The host owns time zone conversion, recurrence, consent, delivery and recipient deduplication.

## What the caller gets

A normal Context request keeps its previous behavior. Send `brief=true` to get mandatory rules,
approved identity, committed notes, session changes, reminders, a verified profile and supporting
task evidence in a bounded block. The default budget is 512 estimated tokens. If mandatory policy
alone exceeds the limit, all of it is still returned and the response reports the overrun.
Always read the omission counts. Primer and thread header are separate.

A matching tag allows the host to reuse its pinned bytes. Replace the dynamic block on every turn.
The engine caches approved stable material within a bounded cache of 16 entries of up to 64 KiB.
It recomputes policy applicability, personal claims, relationships, staged text and deadlines,
then checks the current revision and privacy generation before publishing. Repeated concurrent
changes can return a retryable busy response. A missed deadline remains visible until a host acts.

Credential bindings are admin-controlled and scoped to one store. Rebind explicitly after a
portable migration. Personalization does not create tenant separation. Use separate agents for
that. Profile selection favors directly attributed claims and approved relationships. A bounded
lexical task hint cannot recover every paraphrase. Use Recall for deeper queries.

SQLite migration 0011 stores scheduling state separately from legacy watches. The new portable
record type preserves ownership, deadline, revision and acknowledgment. Older importers must
reject it to prevent silent loss of the time trigger. An unchanged legacy export needs no upgrade.

## Quality and coverage

Seed 42, four profiles per split, settled mode, local Granite embeddings, server adapter, no
cross-encoder. Each row counts the first iteration. Fit ran twice on each backend and the
confirmation split ran on SQLite. Confirmation was used during M2 development. The final split
remained sealed.

| Measure | M1 fit | M2 fit | M3 fit | M3 confirmation |
|---|---:|---:|---:|---:|
| Passed / executed | 100/160 | 164/164 | 172/172 | 172/172 |
| Unsupported | 12 | 8 | 4 | 4 |
| Complete primary evidence at 10 | 64/64 | 68/68 | 68/68 | 68/68 |
| Complete episode evidence at 10 | 16/16 | 16/16 | 16/16 | 16/16 |
| False factual injections | 40/44 | 0/44 | 0/44 | 0/44 |
| Premature reminders | — | — | 0/4 | 0/4 |
| Due reminders present | — | — | 4/4 | 4/4 |
| Primary NDCG / MRR at 10 | .9466 / .9375 | .9603 / .9412 | .9603 / .9412 | .9494 / .9265 |

The due checkpoint now executes and a new check immediately before it counts separately.
Both read the same watch. The remaining unsupported checkpoint needs a worker lease held
across a deletion. Strict mode therefore still reports incomplete coverage. The legacy persona
trace exercises compatibility Context. The brief contract has dedicated cross-store tests for
rule overrun, account binding, goals, relationship visibility, session isolation and reminder
ordering. The new brief timings below use the opt-in path.

## Verification and limits

The release workspace rerun at `40ff29b` passed **814 tests**, with zero failures and five
ignored. The four-cycle crash loop and generated-file comparison passed. The five opt-in
measurements cover embedding speed, CLI budgets, the fifty-cycle crash loop and two Recall
profiles. An earlier build caught a helper update in progress and an invalid test error accessor.
Two bare-store tests assumed AgentCreate had seeded a self node. Two migration tests advanced
their source version when migration 0011 landed. The fixes create the owner in each fixture and
pin the knowledge test to pre-0010. No production guarantee or assertion was relaxed.

Follow-up review also changed the paging key to retain the original deadline, short ref and row
ID across deferral. It keeps merged watch owners behind the surviving person's privacy fence,
selects up to five reminders **after** fitting the available space and counts supported profile
rows dropped by section caps. A matching ETag retains a current reminder even after the host
reuses its earlier identity block. Cross-store tests cover credential reassignment, staged
notes, grounding and binding. A separate regression exercises a merged owner through cleanup.

The in-process SQLite and memory backends and the server each passed 7,238 legacy steps with
61 skips. Model-backed S10 passed 54/54. The 96 calendar probes include 72 resolved dates and
24 deliberately unresolved controls. BEIR NQ at 100k and the 10k binary code checks retained
M2's results. The fixed LongMemEval sample again retrieved all evidence for 28/30 questions
and material on all five unanswerable probes. Recorded extraction still lacks all 20 responses.
The official network namespace test, block-device fault injection and mounted LazyFS run remain
unavailable in this environment.

In settled mode with vectors disabled both stores passed 43/43 and reopened SQLite passed
43/43. In immediate mode both returned 38/43, compared with M2's 36/41. Three near misses
injected material and the conflict and ambiguity cases received an answerable status. Those
five failures precede entity linking. Their rankings still contained all 17 required primary
evidence groups. Immediate consumers should regard the status as provisional until linkage
finishes. The 172/172 figure describes settled profiles only.
