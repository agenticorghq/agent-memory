# Audit 1: the built engine, I1-I3 and P0 (2026-12-08)

**Status (round 19): every finding is fixed**, except that finding 15's single pipeline thread was
replaced by A2's worker pool rather than fixed; the status column names the package. What the fixes
changed in the specs is in [REVIEW round 19](../REVIEW.md#round-19-2026-12-08-specs-in-line-with-p1a-as-built).

An independent, read-only audit of `main` at `7efc38e` (the engine, the I1-I3 quality work, P0 and
round 18), done while the P1a builders started. 15 findings: 2 confirmed by a test, the rest by
reading the code path end to end. Each finding is assigned to the P1a track that owns the code, or to
the audit fixer, so that fixes do not collide with the builders' worktrees. Reproduction tests for
findings 1 and 2 were written by the auditor; the owning builder turns each into a regression test
that asserts the fix.

## Findings and owners

| # | Severity | Finding | Where | Owner | Status (round 19) |
| --- | --- | --- | --- | --- | --- |
| 1 | High | The CLI trusts any Unix-socket peer: it sends its cached token in `Hello` before any server check and signs whatever challenge it gets back. Unix challenge proofs and TLS exporter proofs share a label, so a fake socket can relay the challenge to the real server over TLS and get an admin or device token (confirmed by test) | `cli/src/client.rs`, `cli/src/transport.rs`, `proto/src/proof.rs`, `cli/src/identity.rs`, `platform/src/dirs.rs` | Track 1 (access), first | Fixed: A1 (track 1's audit commit, merged with A1 at `8622f57`): Unix-challenge proofs sign `agent-memory-auth-unix/1`; the CLI checks the socket's peer uid and directory first; identity files take only safe ids and `unix:default` or absolute socket paths |
| 2 | High | Unauthenticated calls grow server memory without limit: `Background::first_touch` runs on `peek_meta` before authorization, and the `seen` set never shrinks (200 anonymous 1 MiB names kept 229 MB, confirmed by test) | `server/src/gateway.rs`, `server/src/pipeline.rs` | Track 2 (A2) | Fixed: A2 (pipeline work queued only for the agent the engine authorized) |
| 3 | High | An extraction can supersede the wrong memory: local refs `cN`/`nN` are positions cached only in memory; after a restart or a retried submit they are rebuilt from current state, and V7 resolves by `rid` alone (no AUTOINCREMENT, so rids are reused) | `core/src/ingest/{worker,input,validate,apply}.rs` | Audit fixer | Fixed: audit fixer (`9e6deb1`): the ref mapping stored with the lease (`job_payload`), `stale_refs` on submit |
| 4 | Medium | `forget --agent-wide` deletes only `memories`; episodes, messages, nodes, sources, notes and pending `Extract` jobs remain, and the next extraction recreates the memories | `core/src/write/forget.rs` | Track 2 (A10) | Fixed: A10 (`purge_all_content`) |
| 5 | Medium | No connection limits: a thread per connection with no cap, no overall handshake-and-`Hello` deadline, call timers never cancelled (`deadline_ms` up to `u32::MAX`), held calls outside the 64 in-flight slots | `server/src/{listener,tls_io,conn,pool}.rs` | Audit fixer | Fixed: audit fixer (`9e6deb1`): connection caps, the 10 s `Hello` deadline, a 1 h deadline clamp, cancelled timers, held calls counted in the 64 |
| 6 | Medium | The store manager holds its global lock across `backend.open` (migrations) and `close()` (`wal_checkpoint(TRUNCATE)`) | `core/src/runtime/store_manager.rs` | Track 3 (A3) | Fixed: A3 |
| 7 | Medium/Low | Spool replay moves a record to `rejected/` on any error, transient ones included (`busy`, `internal`, `unavailable`), and deletes it after 7 days: a write reported as saved is lost | `cli/src/account.rs` | Audit fixer | Fixed: audit fixer (`9e6deb1`): only `invalid_input`, `forbidden` and `conflict` reject a spooled record |
| 8 | Low/Medium | Purged memories stay in the resident vector index (`Codes::forget` is never called); dead entries take candidate slots | `core/src/runtime/codes/mod.rs`, `write/forget.rs` | Track 2 (A10) | Fixed: A10 |
| 9 | Low/Medium | The admin token is returned in `HelloOk.grant` and works on any connection for 5 minutes; access §6.5 binds it to the connection that asked | `server/src/conn.rs`, `auth/mod.rs` | Track 1 (A1) | Fixed: A1 (no `HelloOk.grant` for an admin key's proof) |
| 10 | Low | Migration race: `user_version` is read before `BEGIN IMMEDIATE`; `agent list`/`show` open a second `SqliteStore` outside the store manager | `store-sqlite/src/migrate.rs`, `core/src/write/agents.rs` | Track 3 (A3) | Fixed: A3 |
| 11 | Low | An idempotency key reused after 24 h hits the `ops_idem` unique index and fails permanently | `core/src/dispatch/idempotency.rs` | Track 2 (A10) | Fixed: A10 (`clear_idempotency` before reuse) |
| 12 | Low | A committed write is answered as an error if the post-commit `store.read()` is `Busy` | `core/src/dispatch/mod.rs` | Track 2 (A2) | Fixed: A2 (the `status_unavailable` warning) |
| 13 | Low | Admin writes sent as AMP-JSON never queue the pipeline (the agent comes from `peek_meta`, binary only) | `server/src/gateway.rs` | Track 2 (A2) | Fixed: A2 |
| 14 | Low | Path traversal: `agent_id` and `server.id` from a committed identity file build key and device paths unchecked | `cli/src/{identity,keys,account}.rs` | Track 1 (A6) | Fixed: A6 (ids `[A-Za-z0-9_-]{1,128}` in the CLI; the same grammar on the server is AM-ADR-79, a code follow-up) |
| 15 | Low | `auth.json` persist failure only logged (a revocation can revert); `revoke_admin_key` not audited; peer-uid approval for any agent and no lockout after five wrong user codes; the single pipeline thread | `server/src/auth/mod.rs`, `ops.rs`, `pipeline.rs` | Superseded by A1, A6, A2 | Fixed: A1 (credentials in `registry.db`, key revocation audited) and A6 (self-approval by the owner key only, the lockout); the single pipeline thread was **replaced** by A2's worker pool rather than fixed |

## Checked and sound

The frame codec (4 MiB cap before buffering, call-id rules, `GoAway`); TLS 1.3 only with ring, ALPN
`amp/1`, no tickets, resumption or 0-RTT, and the pin verifier still checking the handshake
signature; key proofs (length-prefixed canonical bytes, distinct auth and enroll labels, exactly 64
bytes, the ±120 s window); tokens (blake3 hash stored, checked on every call, revocation enforced);
private files (`O_CREAT|O_EXCL|O_NOFOLLOW` plus `fchmod`, owner, mode and symlink checks; socket
`0600` in a `0700` directory); the role table and cross-agent `not_found`; lanes and group commit
answering only after the durable commit; transactional migrations; purge cascades through foreign
keys and FTS triggers; the `SAFETY` comments of `sys.rs` and `popcount.rs`; the RRF math, `MATCH`
quoting, the frequent-term floor and tokenizer parity; single-valued supersession; the embedder's
header and offset checks.
