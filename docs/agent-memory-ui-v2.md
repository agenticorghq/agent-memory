# agent-memory: v2 UI vision

Status: vision for v2 (revision of 2026-12-02, rounds 2 to 6). Nothing here is built in v1; what matters
for v1 is §3: what the server exposes from the start so the UI needs no server redesign.

## 1. What it is for

People who work with agents want to see what an agent remembers, why, and how its memory is
changing it: what it found important this week, what it learned from a failure, how it sees a
colleague, which documents it has read and whether they changed, and how its identity is forming.
The v2 UI makes the memory model visible, in the spirit of Pixar's *Inside Out* (2015): memories
arriving, being sorted and linked, core memories forming "personality islands".

## 2. Views

| View | Shows | Built from |
| --- | --- | --- |
| **Live intake** | Memories arriving as orbs: colour by emotion label, size by salience, grey for neutral; flowing from intake to the short-term shelf, through consolidation (linking threads, merges, a supersession replacing an older orb) to the long-term shelves (episodic, semantic, procedural) and, as they fade, to the archive | Event stream (`received` → `consolidated`, `tier_changed`, `superseded`), appraisal fields |
| **Personality islands** | One island per identity facet (purpose, values, relationships, lessons, style, self-knowledge); each core memory is a glowing orb on its island, with threads to the memories in its lineage (thicker for heavier weights); islands grow with strength; probation orbs flicker; evolved and reverted ones leave a mark | Core memories, `identity_log`, `identity_lineage`, self-model etag history |
| **The agent's world** | The agent's graph with `self` at the centre: people, other agents, teams, repos, projects, documents; edge weight from interactions; colour from the valence trend of the relationship | `relations` (claim, mention, link edges, depth 2), `entity_stats` |
| **Entity page** | The `about` profile: facts, relations, rules, the relationship memory, salient episodes, timeline | `about` |
| **Timeline** | Memories over time; salience peaks, outcomes, feedback, epoch bumps, model upgrades, document re-reads | `list --mode timeline`, events |
| **Reading list** | Documents the agent read, its projection per section, stale sections | Sources, `about <document>`, `list --source` |
| **Pipeline** | Stage queues, lag, dead jobs, worker status | `status`, events |
| **Changes** (admin) | The identity change feed with lineage (which memories caused each change, with weights); edit or revert a facet; rule suggestions and merge candidates. Nothing waits for approval | `identity changes`, `identity explain`, `identity edit\|revert`, `review`, `rule confirm` |
| **Fleet** (admin) | Agents side by side: memory volume, salience trends, identity drift, pipeline health. A dashboard, not shared memory | Admin fan-out |

Principles: emotion labels are presented as appraisal labels with their evidence, not as feelings;
the UI is read-only by default and every change goes through the same admin operations as the CLI;
there are two roles (an agent sees its own memory, the admin sees everything), so the UI is an admin
client; memory text is fetched on demand, never pushed in events.

## 3. What the server exposes from v1

| Need | v1 provision | Spec |
| --- | --- | --- |
| Stable identity of everything drawn | UUIDv7 ids and short refs for memories, entities, episodes, sources, core memories, watchpoints | [storage §4](agent-memory-storage.md#4-logical-schema) |
| Animation of the pipeline | `memory_events` outbox written in the same transaction as each change, with stage, tier, appraisal and identity events; resumable by sequence | [interfaces §10](agent-memory-interfaces.md#10-event-stream) |
| Orb colour and size | Appraisal on every memory: salience, valence, surprise, `emotion`, `emotion2`, and the signals that explain them | [model §4](agent-memory-model.md#4-appraisal-and-salience) |
| Shelves | `class`, `stage`, `tier`, `status` on every memory | [architecture §2.1](agent-memory-architecture.md#21-status-stage-tier-and-time) |
| The agent's world | `relations` with claim, mention and link edges, depth 2, limits and cursors; `entity_stats` | [recall §6](agent-memory-recall.md#6-relations-graph-neighbourhood) |
| Personality islands | Core memories with facet, status, strength, counterpart; `identity_log` with lineage and self-model etags; `identity explain`, `identity changes` | [model §8](agent-memory-model.md#8-identity-and-core-memories) |
| Queries for pages | `about`, `list` by time, salience, emotion, source; `get` with provenance | [interfaces §8](agent-memory-interfaces.md#8-operations) |
| Browser transport and auth | The HTTP/JSON API on the TLS port (P3b): `POST /v1/<operation>` with AMP-JSON, Server-Sent Events for the event stream, TypeScript types generated from the IDL. When `agent-memoryd` serves the UI, a same-origin cookie session started with `agent-memory ui login`, never a token in the page. In Agentic Org, through its web backend and the office (an admin client on the AMP frame, server to server), never a browser connection to `agent-memoryd` | [server and CLI §4.5](agent-memory-server-and-cli.md#45-httpjson-api-p3b), [access §6.9](agent-memory-access.md#69-http-clients-and-browser-sessions) |

The event stream and the queries are part of the v1 protocol (events written from P1, subscription
in P3b), so the UI is a client like any other.

## 4. Open questions for v2

- Where the UI lives: inside Agentic Org's web app (its Svelte conventions and authentication) and,
  for standalone users, a small local web app served by `agent-memoryd`, or only one of them.
- How much animation is useful for daily work versus a "replay this week" mode.
- Whether the admin may edit memories directly (beyond retract, identity edits and reverts); v1 assumes not.
