# T1: threads and provenance

Status: built (round 27, [REVIEW](../REVIEW.md#round-27-2026-12-08-t1-threads-and-provenance)).
Owner direction (2026-12-08): one persistent agent is talked to for years, in a main conversation
and in threads forked from it. There is no per-thread memory: one bank per agent. Each memory
records the thread it was learned in and a reference to go back for more context.

## What was missing (checked against `main` at 0f62dbe)

| # | Gap | Fixed by |
| --- | --- | --- |
| G1 | Sessions had no kind, title or link; `parent` meant only "sub-agent of" | T1-1 |
| G2 | `get` resolved only memory and entity refs: no way to read an episode or a memory's evidence | T1-2 |
| G3 | A fork that re-sends its copied context would be captured twice (duplicate episodes and memories) | T1-3 |
| G4 | `context` did not tell an agent it is in a thread | T1-4 |
| G5 | Carry-over documents and compaction summaries would be extracted as new facts on every resume | T1-3 |
| G6 | A forked thread started with empty working memory | T1-4 |
| G7 | No "what did I learn in thread X" | T1-2 |

## Packages

| Package | What | Where |
| --- | --- | --- |
| T1-1 | `meta.session` gains `kind`, `title`, `link`, `fork_of {session, episode?, seq?}`; stored on `sessions` (migration 0004); absent fields keep the session's, the fork point is set once; the light CLI reads `AGENT_MEMORY_THREAD_KIND`, `_TITLE`, `_LINK` and `AGENT_MEMORY_FORK_OF`; export and import carry them | `model/thread.rs`, `write/threads.rs`, both stores' `threads.rs` |
| T1-2 | `get e-… [--around N --window W]`, `get --trace m-…` (evidence, evidence messages, the thread), `get --sessions <id>`, `list --session <id>`, `--group-by session` | `read/trace.rs`, `read/get.rs`, `read/list.rs` |
| T1-3 | Capture in a forked session leaves out the leading messages its fork lineage holds (`inherited`); `injected` messages are stored but never extracted; Claude Code compaction summaries are captured `injected` | `write/capture.rs`, `ingest/{input,worker}.rs`, `hooks/transcript.rs` |
| T1-4 | `context.thread`: the THREAD line outside the pinned text; a fork's first write copies the parent's committed session notes | `read/context.rs`, `write/threads.rs` |

## Acceptance

| Id | Check | Status |
| --- | --- | --- |
| T1-A1 | A memory written in a thread returns that thread's title and link through `get --trace` and `get --sessions` | Pass, both backends (`testkit/tests/threads.rs`) |
| T1-A2 | A fork that copies 40 parent messages and adds 6 stores an episode of 6; the same transcript again adds only what is new; all-inherited stores nothing; a non-fork is unchanged | Pass, both backends |
| T1-A3 | Injected text is stored, marked, left out of the extraction input; an all-injected episode queues no extraction | Pass, both backends; compaction summary unit test |
| T1-A4 | A fact remembered in a thread is recalled in the main conversation on the next recall | Pass, both backends |
| T1-A5 | `get e-… --around` returns the window; `--trace` returns the cited message with 2 on each side | Pass, both backends |
| T1-A6 | Source tag in recall without a QA drop | Pass, both backends (round 29, AM-ADR-101). Applied after ranking and the cross-encoder, so ranking is unchanged; LongMemEval and the other bench corpora have no thread fields, so their recall text is byte-identical |
| T1-A7 | Years fixture: 3 years, 1 main conversation, 200 threads, within the P2 budgets | The life is built: [`agent-memory-bench years`](years-of-use.md), 3 years with 173 threads opened and 148 used, so fewer than 200. Recall stays as fast over the years. It doesn't check the P2 budgets |

## Not in T1

- `forget --session`, a cold tier for old episode text: P2.
- The Agentic Org adapter sending the thread fields (AO-13, AO-14): P3a.
