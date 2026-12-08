# Audit 1: the built engine, I1-I3 and P0 (2026-12-08)

An independent, read-only audit of `main` at `7efc38e` (the engine, the I1-I3 quality work, P0 and
round 18), done while the P1a builders started. 15 findings: 2 confirmed by a test, the rest by
reading the code path end to end. Each finding is assigned to the P1a track that owns the code, or to
the audit fixer, so that fixes do not collide with the builders' worktrees. Reproduction tests for
findings 1 and 2 were written by the auditor; the owning builder turns each into a regression test
that asserts the fix.

## Findings and owners

| # | Severity | Finding | Where | Owner |
| --- | --- | --- | --- | --- |
| 1 | High | The CLI trusts any Unix-socket peer: it sends its cached token in `Hello` before any server check and signs whatever challenge it gets back. Unix challenge proofs and TLS exporter proofs share a label, so a fake socket can relay the challenge to the real server over TLS and get an admin or device token (confirmed by test) | `cli/src/client.rs`, `cli/src/transport.rs`, `proto/src/proof.rs`, `cli/src/identity.rs`, `platform/src/dirs.rs` | Track 1 (access), first |
| 2 | High | Unauthenticated calls grow server memory without limit: `Background::first_touch` runs on `peek_meta` before authorization, and the `seen` set never shrinks (200 anonymous 1 MiB names kept 229 MB, confirmed by test) | `server/src/gateway.rs`, `server/src/pipeline.rs` | Track 2 (A2) |
| 3 | High | An extraction can supersede the wrong memory: local refs `cN`/`nN` are positions cached only in memory; after a restart or a retried submit they are rebuilt from current state, and V7 resolves by `rid` alone (no AUTOINCREMENT, so rids are reused) | `core/src/ingest/{worker,input,validate,apply}.rs` | Audit fixer |
| 4 | Medium | `forget --agent-wide` deletes only `memories`; episodes, messages, nodes, sources, notes and pending `Extract` jobs remain, and the next extraction recreates the memories | `core/src/write/forget.rs` | Track 2 (A10) |
| 5 | Medium | No connection limits: a thread per connection with no cap, no overall handshake-and-`Hello` deadline, call timers never cancelled (`deadline_ms` up to `u32::MAX`), held calls outside the 64 in-flight slots | `server/src/{listener,tls_io,conn,pool}.rs` | Audit fixer |
| 6 | Medium | The store manager holds its global lock across `backend.open` (migrations) and `close()` (`wal_checkpoint(TRUNCATE)`) | `core/src/runtime/store_manager.rs` | Track 3 (A3) |
| 7 | Medium/Low | Spool replay moves a record to `rejected/` on any error, transient ones included (`busy`, `internal`, `unavailable`), and deletes it after 7 days: a write reported as saved is lost | `cli/src/account.rs` | Audit fixer |
| 8 | Low/Medium | Purged memories stay in the resident vector index (`Codes::forget` is never called); dead entries take candidate slots | `core/src/runtime/codes/mod.rs`, `write/forget.rs` | Track 2 (A10) |
| 9 | Low/Medium | The admin token is returned in `HelloOk.grant` and works on any connection for 5 minutes; access §6.5 binds it to the connection that asked | `server/src/conn.rs`, `auth/mod.rs` | Track 1 (A1) |
| 10 | Low | Migration race: `user_version` is read before `BEGIN IMMEDIATE`; `agent list`/`show` open a second `SqliteStore` outside the store manager | `store-sqlite/src/migrate.rs`, `core/src/write/agents.rs` | Track 3 (A3) |
| 11 | Low | An idempotency key reused after 24 h hits the `ops_idem` unique index and fails permanently | `core/src/dispatch/idempotency.rs` | Track 2 (A10) |
| 12 | Low | A committed write is answered as an error if the post-commit `store.read()` is `Busy` | `core/src/dispatch/mod.rs` | Track 2 (A2) |
| 13 | Low | Admin writes sent as AMP-JSON never queue the pipeline (the agent comes from `peek_meta`, binary only) | `server/src/gateway.rs` | Track 2 (A2) |
| 14 | Low | Path traversal: `agent_id` and `server.id` from a committed identity file build key and device paths unchecked | `cli/src/{identity,keys,account}.rs` | Track 1 (A6) |
| 15 | Low | `auth.json` persist failure only logged (a revocation can revert); `revoke_admin_key` not audited; peer-uid approval for any agent and no lockout after five wrong user codes; the single pipeline thread | `server/src/auth/mod.rs`, `ops.rs`, `pipeline.rs` | Superseded by A1, A6, A2 |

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
