# AMP v1 Wire Contract & Golden Test Vectors

This guide documents the **host-agnostic AMP v1 wire protocol** for building minimal, zero-bloat, `#![forbid(unsafe_code)]` clients against `agent-memoryd` without depending on `tonic`, `tokio`, or `agent-memory-proto` crates.

Machine-readable, byte-exact golden vectors verified against a live `agent-memoryd` daemon live in:
- [docs/fixtures/amp-v1-golden-vectors.json](fixtures/amp-v1-golden-vectors.json)
- Verified by [crates/agent-memory-server/tests/slice1_amp_vectors.rs](../crates/agent-memory-server/tests/slice1_amp_vectors.rs)

---

## 1. Transport & Framing

- **Supported transports:**
  - **Unix Domain Socket (recommended local host transport):** directory `0700`, socket `0600`, same-UID kernel peer check (`peer.uid == server_uid`).
  - **TLS 1.3 over TCP:** ALPN `amp/1`, SPKI SHA-256 pin verification (`sha256:<64 hex>`). No plaintext HTTP/TCP listener exists.
- **Connection preface (sent once by client):**
  - Exact 4 bytes: `"AMP\x01"` (`414d5001`).
- **Frame envelope:**
  - `length: u32 big-endian` (`1 ..= 4_194_304` bytes) followed immediately by `protobuf(agentmemory.v1.Frame)`.
- **`Frame` protobuf tags (`proto/agentmemory/v1/frame.proto`):**
  - `id = 1` (`uint64`): `0` for handshake/control frames (`Hello`, `HelloOk`, `Auth`, `GoAway`); strictly increasing `>= 1` per connection for calls.
  - `oneof body`: `hello = 2`, `hello_ok = 3`, `call = 4`, `result = 5`, `event = 6`, `cancel = 7`, `go_away = 8`, `auth = 9`.

---

## 2. Service Admin Key (`AMKEY` v1) & Handshake

Create a dedicated host service key once during daemon init (never shared with agent sandboxes):
```sh
agent-memoryd init --service-admin /private/host/service.key
# Or offline when stopped:
agent-memoryd admin key add --kind service --name my-host --out /private/host/service.key
```
This creates two `0600` files:
1. **`service.key` (180 bytes, `AMKEY` v1):**
   - Bytes `0..8`: `"AMKEY\x01\x00\x00"`
   - Bytes `8..10`: `u16 BE` length of the PKCS#8 v1 ECDSA P-256 DER document (`0x008a` = 138 bytes)
   - Bytes `10..148`: RFC 5958 PKCS#8 v1 P-256 private + public key DER
   - Bytes `148..180`: `SHA-256` over bytes `0..148`
2. **`service.key.id`:** ASCII credential ID (`adm_<ulid>\n`).

### Unix Socket Challenge-Response Handshake (`Service` Admin Key)
1. Client sends preface `414d5001` + `Frame { id: 0, body: Hello(Hello { input: HelloInput { client, protocol: [1] }, auth: Key(KeyProof { credential_id }) }) }`.
   *(Important: sending `auth: None` opens an anonymous connection without a challenge; sending `auth: Key` with `credential_id` triggers the 32-byte Unix challenge.)*
2. Server replies with `Frame { id: 0, body: HelloOk(HelloOk { output: HelloOutput { server_id, ... }, challenge: Some(32_bytes) }) }`.
3. Client constructs the canonical signing bytes (every variable field prefixed with `u16 BE` byte length, `at_ms` as `u64 BE` Unix milliseconds):
   ```
   u16(len) || "agent-memory-auth-unix/1"   // ("agent-memory-auth/1" for TLS exporter)
   u16(len) || server_id
   u16(32)  || challenge_32_bytes           // (or 32-byte TLS exporter "EXPORTER-agent-memory-auth")
   u16(len) || agent_id                     // empty "" for admin keys
   u16(len) || credential_id                // "adm_..."
   u64_be(at_ms)                            // within ±120_000 ms of server clock
   ```
4. Client signs with ECDSA P-256 / SHA-256 in **fixed 64-byte `r || s` format (never DER)** and sends `Frame { id: 0, body: Auth(Auth { key: KeyProof { credential_id, at, signature } }) }`.
5. Server replies with `Frame { id: 0, body: HelloOk(HelloOk { output: HelloOutput { role: ROLE_ADMIN, ... }, grant: None, error: None }) }`. Admin tokens stay bound to the connection and are never emitted in `grant`.

### Scoped Agent Token Handshake (`amt_...`)
1. Client sends preface `414d5001` + `Frame { id: 0, body: Hello(Hello { input, auth: AccessToken("amt_...") }) }`.
2. Server replies with `HelloOk { output: HelloOutput { role: ROLE_AGENT, agent_id: Some("<bound_agent_id>"), ... }, error: None }`.
3. Hosts should assert `hello_ok.output.agent_id == expected_bank_id` fail-closed.

---

## 3. Calling Any RPC via AMP-JSON (`Call.json_request` + `Render::Json`)

A minimal host client does **not** need generated protobuf types for all 81 RPC inputs/outputs:
- Send `Frame { id: <seq >= 1>, body: Call(Call { method: "agentmemory.v1.AgentMemory/<Rpc>", request: b"", json_request: "<JSON>" }) }`.
- Include `"meta": { "render": "json", ... }` inside `json_request`.
  - For reads/writes acting on behalf of a specific bank with a `service` admin key, set `"meta": { "agent": "<bank_id>", "act_as": "agent", "render": "json", "session": { "id": "<session_id>" }, "idempotency_key": "<key>" }`. `act_as: "agent"` guarantees `Trust::Agent` and forbids admin escalation server-side.
  - Because `Call.request` is empty in AMP-JSON mode, enforce per-call deadlines via your socket I/O read timeout in addition to `"deadline_ms"` in `"meta"`.
- Server returns `Frame { id, body: Result(Result { rendered: b"{\"ok\":...,\"data\":...,\"meta\":...,\"error\":...}", exit, code }) }` (even on validation or auth errors!).

### Key Multi-Tenant & Lifecycle RPCs
| Purpose | Method | Key `input` / `meta` Fields |
| --- | --- | --- |
| Liveness (anonymous) | `agentmemory.v1.AgentMemory/Hello` | `input: {}` |
| Provision bank | `agentmemory.v1.AgentMemory/AgentCreate` | `input: { "agent_id": "<1..128 [A-Za-z0-9_-]>", "display_name": "..." }` *(omit `handle` for IDs > 32 B; `conflict` = already exists)* |
| Session-start context | `agentmemory.v1.AgentMemory/Context` | `meta: { agent, act_as: "agent", session }`, `input: { "brief": true, "max_tokens": 512 }` |
| Evidence recall | `agentmemory.v1.AgentMemory/Recall` | `meta: { agent, act_as: "agent", session }`, `input: { "query": "...", "max_tokens": 512 }` |
| Atomic write | `agentmemory.v1.AgentMemory/Remember` | `meta: { agent, act_as: "agent", idempotency_key }`, `input: { "text": "...", "kind": "lesson" }` |
| Subconscious episode capture | `agentmemory.v1.AgentMemory/Capture` | `meta: { agent, act_as: "agent", idempotency_key }`, `input: { "events": [{ "at": "<RFC3339>", "episode": { "messages": [...] } }] }` |
| Conscious reconciliation | `agentmemory.v1.AgentMemory/Reconcile` | `meta: { agent, act_as: "agent", idempotency_key }`, `input: { "text": "...", "max_neighbors": 8 }` |
| Mint scoped token | `agentmemory.v1.AgentMemory/TokenIssue` | `input: { "agent_id": "...", "ttl_s": 3600, "session": "<opt>", "label": "..." }` |
| Metrics & health | `agentmemory.v1.AgentMemory/Status` | Admin with no `meta.agent` = server-wide aggregate + `process_rss_bytes`; with `meta.agent` (or agent token) = strictly single-bank metrics |
| Export / Clone / Transfer | `AgentExport` → `AgentUpload` → `AgentImport` | `AgentExport { agent_id, episodes: true, vectors: false }` streams `Event(ExportChunk)` JSONL ending in a `footer` with `blake3` over all prior lines (`\n`-terminated). Import with `as_agent` for non-destructive cloning or transfer. |
| Hard purge / Offboard | `agentmemory.v1.AgentMemory/AgentDelete` | `input: { "agent_id": "...", "purge": true }` (revokes all tokens/devices first, then purges SQLite DB + backups) |

---

## 4. Strict Host-Token Mode for Sandboxed CLI / MCP

When spawning `agent-memory` or `agent-memory mcp` inside an untrusted workspace:
```sh
agent-memory mcp \
  --strict-host-token \
  --token-file /run/session/memory.token \
  --server unix:/run/session/memory.sock \
  --server-id srv_...
```
- Fails closed unless both a host token (`--token-file` / `AGENT_MEMORY_TOKEN_FILE` / `AGENT_MEMORY_TOKEN`) and an explicit `--server` / `AGENT_MEMORY_SERVER` (plus `--pin` for `tls://`) are present.
- Never reads `.agents/agent-memory/*/agent-memory.json` or scans `.git` in the working directory.
- Re-reads `--token-file` on every MCP tool call and retries once on `unauthenticated` so host-rotated short-lived tokens never interrupt long sessions.
- Accepts any valid `[A-Za-z0-9_-]{1,128}` `agent_id` in `--agent` or `AGENT_MEMORY_AGENT`.
