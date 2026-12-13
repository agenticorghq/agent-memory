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
