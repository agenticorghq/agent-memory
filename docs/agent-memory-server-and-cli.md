# agent-memory: server and CLI

Status: design (revision of 2026-12-08, rounds 2 to 21, see [REVIEW.md](REVIEW.md#current-decisions)); round 18: credential-only access and the sandbox recall budget (§11); round 19: connection limits, spool replay, download and settings as P1a built them; round 21: the configuration file (§10, AM-ADR-88), the harness hooks and `setup --harness` (§8.1) as P1b built them.
This spec owns the two binaries, the listeners and transports and their framing, deployments, the
server lifecycle, offline behaviour, the embedding model's download and runtime, and the
process-level budgets. Roles, agent identity files and credentials are in
[access](agent-memory-access.md); the operation contract and the full IDL in
[interfaces](agent-memory-interfaces.md).

## 1. Decision

| Topic | Decision |
| --- | --- |
| Binaries | **`agent-memory`**: the light CLI for agents and people (no database, no model, no async runtime). **`agent-memoryd`**: the server (storage, embedding model, background pipeline, admin commands). Mirrors Agentic Org's light `agent-os` and heavy `agentic-org` |
| Network first | The server listens on **TCP with TLS** (loopback by default, any address by configuration) from P1a, and the light CLI speaks it: agents in sandboxes cannot reach the server's private directory or Unix socket. The **Unix socket** stays for trusted local use (§4.1) |
| Framing | The AMP frame: a 4-byte length prefix and a protobuf message, one round trip per CLI call, over either listener. The light CLI speaks it over the Unix socket and over **TCP + TLS 1.3 with `rustls` and `ring`** (blocking I/O, the server key pinned in the committed `agent-memory.json`, a token on every connection), in one binary. Decided by spike S-1 (§4.4). Every call gets exactly one `Result`; call ids strictly increase; protocol errors close with a `GoAway` (§4.2) |
| TLS resumption, 0-RTT | Not now: full TLS 1.3 handshakes only (§4.3, §4.4). A later option for read-only calls when remote agents see round trips of 5 ms or more |
| HTTP/JSON API | For the browser UI, scripts and `curl`, clients in languages other than Rust, and any host that prefers HTTP: **`POST /v1/<operation>`** with the operation's AMP-JSON request, on the same TLS port, chosen by ALPN (`http/1.1` or `h2`); Server-Sent Events for streams; `Authorization: Bearer amt_…`, or a same-origin cookie session for the built-in UI. Served by `axum` in the optional edge crate `agent-memory-http` (feature `http`, P3b). No RPC framework: gRPC is not used (owner decision, round 6). Agentic Org's adapter and other Rust hosts stay AMP-frame clients through `agent-memory-proto`; a host may choose either door, because both carry the same contract and the same tokens (§4.5) |
| Async runtime | None in the core or the light CLI. `tokio` (with `hyper` and `axum`) exists only in the optional `agent-memory-http` edge crate |
| Authentication | Two roles, `agent` and `admin`, decided by the **credential** alone (round 18): per-machine device keys, challenge-response, short-lived access tokens; admin is whoever holds an admin credential (the owner admin key file from `agent-memoryd init`, or a host's service admin key). The server has no concept of OS users; isolation between agents is the host sandbox's job ([access §6.5](agent-memory-access.md#65-admin-credentials), [§8](agent-memory-access.md#8-threat-model)) |
| Lifecycle | `agent-memoryd serve` in the foreground, or supervised by a host or by the operator's own service manager. No socket activation, no launchd or systemd units shipped, no idle exit. The CLI never starts a server (REVIEW F-11 stands) |
| Offline | A missing socket or a refused connection counts as offline: writes are spooled durably on the client and replayed by the light CLI with its own credentials; reads fail fast with the fix. Once connected, the CLI waits up to 2 s for `HelloOk` (§7) |
| Embedding model | `granite-embedding-97m-multilingual-r2` (Apache-2.0) on `candle` with **our own ModernBERT port**, f32 compute, CPU only, **downloaded on demand** (safetensors, 220.2 MB) into the server's data directory, pinned by hash in the binary, from a configurable mirror; `model install --from <file>` for offline installs; loaded with a safe `pread` loader (no `unsafe`). Until it is ready the server serves lexical + graph retrieval (degraded) and reports progress. `ort` is the owner-selectable alternative (§9) |

## 2. Binaries

| | `agent-memory` (light) | `agent-memoryd` (server) |
| --- | --- | --- |
| Who runs it | Agents (in a shell or through harness hooks), people at a terminal, scripts | A person (`serve`), a host supervisor (Agentic Org's office), an operator's service manager or container entrypoint |
| Does | Resolves the agent (identity files), holds credentials in the OS keystore, parses the command line from generated tables, connects (Unix socket or TLS), sends one call, prints the server-rendered output; writes and replays the offline spool; prints `--help` and the primer from compiled-in text; `init`, `whoami`, `login`, `logout` | Owns agent stores, writer lanes, the embedding model (download, verification, loading), the pipeline and sleep cycles; listens; verifies credentials; runs admin commands (`init`, `export`, `import`, `backup`, `migrate`, `model`, `maintain`), the extraction `worker`, the `mcp` bridge and `setup --harness` |
| Never contains | SQLite or another database, the model runtime, `tokio`, `hyper`, `axum`, `serde_json`, `aws-lc-rs`, OpenSSL, `zbus`, libdbus, `tss-esapi` or a FIDO2 library. TLS is `rustls` with the `ring` provider (TLS 1.3, no root store); keystores are the `0600` key file and the kernel keyring through raw system calls (S-5), and TPM goes through the `agent-memory-keys` helper (P2; FIDO2 admin keys too if they are added later) | (no limit beyond the build features) |
| Crates | `agent-memory-cli` (library) + `apps/agent-memory` (`main.rs` ≤ 50 lines) | `agent-memory-server` (+ `agent-memory-http` with feature `http`) + `apps/agent-memoryd` (`main.rs` ≤ 50 lines). No signed or notarized binary is needed (owner decision, OQ-5); the macOS helper `apps/agent-memory-auth` belongs to the later signed-builds milestone |
| Budgets | §11 | §11 |

`agent-memoryd <op>` forwards an operation to the running server (one-shot, [§6.2](#62-start-readiness-single-instance)): it is
the owner admin key's call ([access §6.5](agent-memory-access.md#65-admin-credentials)). Running an
operation directly against the stores (one-shot, embedded engine, taking `run/serve.lock`
exclusively first so each store always has exactly one writer) is not built; recovery with the server
stopped is `agent-memoryd admin key add`, and whoever can open the data root can read the stores anyway.

## 3. Process model

```
 agent-memoryd serve
 ├─ listeners: Unix socket (AMP frame, trusted local) · TLS over TCP (ALPN amp/1: AMP frame; http/1.1 or h2: HTTP/JSON with feature http)
 ├─ connection readers (one thread per connection, blocking) ──▶ auth (tokens, device proofs) ──▶ dispatcher (core, sync)
 ├─ read workers (pool, default = cores)        ── reads on reader connections (snapshot per request)
 ├─ writer pool (min(cores, 8)) running one lane per open agent store ── group commit
 ├─ embedding: up to 4 threads for query embeddings, 1 for background batches of 8-32 (separate crews, low OS priority for batches)
 ├─ pipeline workers: encode, appraise, link, consolidate
 ├─ sleep scheduler · decay sweeps · model fetcher and loader · store manager (LRU)
 └─ extraction worker (optional, `--worker`): a client of the extraction ops
```

As built in P1a (round 19): the pipeline workers are a pool of half the cores (1 to 8) serving
agents round-robin, with a scheduler thread that wakes agents whose retries or expired leases are
due; a housekeeping thread runs the background migrator one step at a time and checks idle close
every 30 s (storage §7.2, §13). Pipeline work is queued only for the agent the engine authorized and
found for a call, never for a name a caller merely sent (audit findings 2 and 13), so
unauthenticated calls allocate nothing per agent.

The core (`agent-memory-core`) is synchronous: threads, bounded queues, no async runtime
(AM-ADR-09, amended by AM-ADR-16). TLS on the AMP listener uses `rustls` with `ring` over blocking
sockets, a thread per connection like the Unix-socket readers. With feature `http`, the TLS port's
acceptor runs in the HTTP edge's small `tokio` runtime (2 worker threads, `tokio-rustls` with the
same `rustls` configuration): connections that negotiate ALPN `amp/1` are handed to a blocking frame
reader through a synchronous I/O bridge, and `http/1.1` or `h2` connections are served by `axum`,
which hands each call to the core's read pool or the agent's writer lane through a bounded channel,
so the async world never holds a database handle. Without the feature, the blocking acceptor serves
the AMP frame alone.

## 4. Transports

### 4.1 Listeners

| Listener | Default | For |
| --- | --- | --- |
| **TLS over TCP** (`tls://`) | `tls://127.0.0.1:7720`; any address by configuration (`listen`) | The AMP frame (ALPN `amp/1`) for agents in sandboxes, other machines and hosts that prefer TCP; the HTTP/JSON API (ALPN `http/1.1` or `h2`, feature `http`, enabled by `http.enabled`) for the browser UI, scripts and `curl`, clients in languages other than Rust, and hosts that prefer HTTP. **A token is required on every connection or request, loopback included**, because TCP carries no peer uid. Required from P1a |
| **Unix socket** | `$XDG_RUNTIME_DIR/agent-memory/agent-memoryd.sock` (Linux), `$TMPDIR/agent-memory/agent-memoryd.sock` (macOS), and on Linux without `XDG_RUNTIME_DIR` the per-user `$TMPDIR/agent-memory-<uid>/agent-memoryd.sock`, never a shared `/tmp/agent-memory/` (round 19); `AGENT_MEMORY_SOCKET` overrides it; directory `0700`, socket `0600`; a host may place it in its private directory | Local use: the CLI on the same machine as the same OS user, admin commands with the owner key, a host's own connection. Credentials as on TLS; the peer-uid check below is hygiene |

Both listeners carry the same frames and require the same credentials (an access token or a device
proof, [access §6.4](agent-memory-access.md#64-handshake-and-access-tokens)); the Unix socket
additionally checks the peer uid (`SO_PEERCRED` / `getpeereid`) and refuses other users: hygiene
that keeps other OS accounts out, never an access right (round 18). The light CLI checks the other
end too before it writes anything: the peer uid must be its own and the socket's directory its own
and `0700`, otherwise `wrong_server` ([access §6.4](agent-memory-access.md#64-handshake-and-access-tokens)).
There is no plaintext TCP listener, loopback included.

### 4.2 AMP frame

```
connection := preface frame*
preface    := "AMP" 0x01                     client → server, once (0x01 = frame format 1)
frame      := length:u32 big-endian (1 .. 4 MiB)  ‖  Frame (protobuf, `length` bytes)
```

The `Frame` message and its parts (`Hello`, `HelloOk`, `Auth`, `Call`, `Result`, `Event`, `Cancel`,
`GoAway`) are defined in the full IDL ([interfaces §14.9](agent-memory-interfaces.md#149-frameproto));
[protocol](agent-memory-protocol.md) walks through them byte by byte.

**Connection rules** (round 6, protocol gaps G2 to G5 and G8):

- **Preface.** The client sends `AMP` and the format byte `0x01` once, before its first frame; the
  server sends none. Wrong magic, or no preface within 2 s: the server closes silently (not an AMP
  client). Right magic with an unknown format byte: the server answers a format-1
  `GoAway{reason: "format_unsupported: 1"}` naming the formats it supports, then closes.
- **Call ids.** `Frame.id` is 0 for connection frames (`Hello`, `HelloOk`, `Auth`, `GoAway`) and
  ≥ 1, **strictly increasing per connection**, for calls (as HTTP/2 stream ids). Reusing an id, or a
  lower one, is a protocol error. `GoAway.last_call_id` is the highest call id the server accepted:
  calls above it were not processed and are safe to retry; calls at or below it get their
  `Result` before the close, or their outcome is unknown and their idempotency key settles it.
- **One deadline.** A call's deadline is `RequestMeta.deadline_ms` only, the field every door carries
  (HTTP included); `Call` field 4 is reserved. An expired deadline answers `deadline_exceeded`. A
  deadline over 1 hour is clamped to 1 hour (`max_call_deadline`), and a call's timer is cancelled
  when it answers (round 19, audit finding 5).
- **Connection limits** (round 19, audit finding 5). At most 1,024 live connections over both
  listeners and 64 per peer IP on TLS (`agent-memoryd serve --max-connections <n>`,
  `--max-connections-per-ip <n>`; 0 means no cap); a connection over a cap is closed at accept,
  before a thread is spawned. Accept, the TLS handshake and the first `Hello` share one 10 s
  deadline (`hello_deadline`): a handshake not done by then is dropped silently, and a connection
  that sent its preface but no `Hello` gets `GoAway{reason: "hello_timeout"}`. Calls that arrive
  while the server waits for a Unix-socket `Auth` are held and count against the 64 in flight; a
  call beyond that answers `busy`.
- **Every call gets exactly one `Result`**: success, a business error, `cancelled` after a
  `Cancel`, or `deadline_exceeded`. A write that committed before the cancel or the deadline answers
  its normal success.
- **What closes a connection.** Protocol errors (a bad length, a frame that does not decode, a first
  frame that is not `Hello`, a second `Hello`, a server-only frame from the client, a reused or
  lower call id) send `GoAway{reason: "protocol_error: …", last_call_id}` and close. Request-level
  errors (an undecodable `request`, an unknown method, any business error) answer a `Result` and keep
  the connection open. Refusals at `Hello` (no common protocol major, a bad credential) answer
  `HelloOk.error` and keep the connection for `hello`, `schema` and enrollment only.
- **Idle and keepalive.** TCP keepalive on TLS connections (idle 60 s). The server closes a
  connection with no call in flight after 5 minutes (`GoAway{reason: "idle"}`); an open stream
  counts as a call in flight. Hosts that keep connections open reconnect on demand.

The [wire protocol document](agent-memory-protocol.md) shows the bytes, a fully decoded call, and
every flow as a diagram.

- **One round trip per CLI call.** The light CLI writes the preface, `Hello` (with its access token)
  and `Call` in one write, then reads `HelloOk` and `Result`. The server processes frames in order,
  so the call does not wait for `HelloOk`. On TLS, the request is written before the handshake ends,
  so it leaves in the same write as the client `Finished`: TCP connect, handshake and call are three
  round trips on a remote link, two after TCP connect (§4.3).
- **The light CLI needs no JSON library.** It encodes the request with generated `prost` types (or
  forwards `--input-json` text in `Call.json_request` for the server to parse), asks for
  `render = TEXT` or `JSON`, and prints `Result.rendered` unchanged.
- Multiplexing: calls carry their ids; responses may arrive out of order (reads in parallel, writes
  in lane order). At most 64 calls in flight per connection; beyond that the server stops reading
  the connection (back-pressure).
- Streaming: `Subscribe` and `AgentExport` answer with `Event` frames for the call id and end with a
  `Result`.
- `Cancel` is best effort for reads and streams, and always ends with the call's `Result`
  (`cancelled`, or the finished result if it won the race); a committed write is never undone.
- A malformed frame or a length over 4 MiB is a protocol error (`GoAway`, then close); an
  undecodable `request` inside a valid frame answers `invalid_input` and the connection stays open.

### 4.3 TLS

- TLS 1.3 only. `rustls` with the `ring` crypto provider, blocking I/O, no certificate root store;
  ALPN `amp/1` for the AMP frame, and `h2` or `http/1.1` for the HTTP/JSON API (feature `http`). A
  connection without ALPN is treated as `http/1.1` when the HTTP API is enabled and is refused
  otherwise. Not `aws-lc-rs`, rustls' default provider:
  its CPU jitter-entropy seeding takes 22 to 30 ms in every new process (S-1), unusable for a per-call
  CLI. Not OpenSSL: about 1.5 ms of initialisation in every process, plus a system-library
  dependency or 5.55 MB statically (S-1).
- The server's key pair is **ECDSA P-256** (accepted by browsers too, for the HTTP API), with a
  successor, created by `agent-memoryd init` in `<data root>/server/`; certificates are self-signed.
  **Clients pin the public key**: the SHA-256 of its SubjectPublicKeyInfo (`server.tls_pins` in the
  committed `agent-memory.json`, or `AGENT_MEMORY_SERVER_PIN` from a host), two pins during a
  rotation. The pin replaces the CA and name checks only; the handshake signature is still verified
  with the pinned key, so a man in the middle needs the server's private key. A key that matches no
  pin is refused before any frame is sent. An operator who wants a CA-issued certificate for browsers
  configures it in addition; the light CLI still pins.
- `tls rotate` (admin) promotes the next key and creates a new successor, swaps the running
  listener's certificate without a restart, returns both pins and is audited `tls_rotated` (P1a A8);
  identity files carry both pins, so rotation needs no file edits until the following rotation. A
  second rotation within 24 hours (configurable: `[server] tls_rotate_window_s` in the configuration
  file, or `AGENT_MEMORY_TLS_ROTATE_WINDOW_S`, which wins; 0 allows any rotation) answers
  `conflict` ("clients pinned to the previous key will fail; update identity-file pins first")
  unless `--force` (`TlsRotateInput.force`) is given (round 20).
- **A token on every connection**: the access token (or a device proof) travels in `Hello`, inside
  TLS, and on the HTTP API in every request's `Authorization` header; there is no unauthenticated
  call except `hello`, `schema` and enrollment.
- **No session resumption and no 0-RTT** (decided by S-1, §4.4): full handshakes only, and the
  server sends no session tickets (`send_tls13_tickets = 0`, about 20 µs and 400 bytes saved per
  connection).
- Channel binding: the TLS exporter value is the challenge of device proofs
  ([access §6.4](agent-memory-access.md#64-handshake-and-access-tokens)).

### 4.4 Light CLI transport: decided by spike S-1

Spike S-1 ([results](../spikes/cli-transport/RESULTS.md)) built the light CLI on each candidate and
measured it. Numbers are from a shared 4-vCPU Firecracker VM whose process start-up alone takes
1.25 to 1.36 ms (typically 0.3 to 0.5 ms on bare-metal Linux), so every latency drops by that
difference on ordinary hardware; `recall`, a fresh process per call against a warm local stub,
interleaved runs of 500:

| Variant | Size (opt z) | Crates: all / linked | p50 | p95 | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| AMP frame, Unix socket | 0.36 MB | 13 / 5 | 1.64 ms | 2.13 ms | 2.0 MB |
| **AMP frame, TCP + TLS 1.3, `rustls` + `ring`** | **1.18 MB** | **24 / 16** | **2.17 ms** | **2.83 ms** | **2.8 MB** |
| gRPC, `tonic` over TLS | 1.72 MB | 70 / 58 | 2.51 ms | 3.28 ms | 3.3 MB |
| AMP frame, OpenSSL 3.0, resumed, 0-RTT reads | 0.41 MB + 6 MB system libraries | 21 / 12 | 4.95 ms | 6.78 ms | 7.3 MB |

**Decision: the AMP frame, over both transports, in one binary.** gRPC was the rejected
alternative for the light CLI (and, since round 6, is not used anywhere):

1. It fails the dependency budget (70 crates, 58 linked) and brings `tokio`, `hyper`, `h2` and
   `tower`.
2. It saves no round trip: TCP, TLS and one exchange either way, with five separate writes in its
   second flight.
3. It returns no server-rendered output: gRPC responses carry typed data only, so a gRPC CLI would
   need its own text and AMP-JSON renderer drifting from the server's.

**No TLS resumption or 0-RTT now**, because:

- `rustls` has no public way to persist a client session across processes (0.23.46 and
  0.24.0-dev.3), so a once-per-call CLI always does a full handshake (0.55 ms of client time in a
  fresh process; in one process resumption would save about 0.1 ms);
- OpenSSL can resume across processes, but its about 1.5 ms per-process start-up makes it slower
  than a full `rustls` handshake locally;
- 0-RTT needs single-use server tickets (anti-replay, shared across servers in a fleet), answers as
  0.5-RTT data, several tickets per handshake and a locked client ticket pool, and is safe only for
  reads (writes are never sent early).

**Later option**: 0-RTT for read-only calls when remote agents see round trips of 5 ms or more
(with OpenSSL, 0-RTT reads beat a `rustls` full handshake once the RTT exceeds about 4 ms; over a
10 ms link they measured 16.3 against 23.2 ms p50). It would need `rustls` client-ticket export
(upstream) and a server ticket store of our own: `rustls`' built-in `ServerSessionMemoryCache` has an
O(n) `take`. A saved ticket is a credential (`0600` files only).

Other S-1 results the build follows: `opt-level = "z"` (z, s and 3 have the same latency; 3 makes
the TLS binary 27 % bigger); `lexopt` for argument parsing, not `clap` (which adds 0.18 MB and 10
linked crates).

### 4.5 HTTP/JSON API (P3b)

For the browser UI, scripts and `curl`, clients in languages other than Rust, and any host that
prefers HTTP. It carries the same `XRequest` and `XResponse` messages as the AMP frame, in AMP-JSON
([interfaces §3](agent-memory-interfaces.md#3-envelope-and-amp-json)), so one protobuf contract serves
every door and no RPC framework is needed (owner decision, round 6; gRPC was dropped). **Hosts may
choose either door**: both carry the same contract, the same tokens and the same roles. Agentic Org's
adapter stays an AMP-frame client: it is Rust, uses `agent-memory-proto` and connects over its private
Unix socket or `tls://` ([interfaces §12](agent-memory-interfaces.md#12-agentic-org-integration)).

**Serving.** `axum` (on `hyper` and `tokio`) in the edge crate `agent-memory-http`, feature `http`,
the only crate with `tokio`. It shares the TLS port with the AMP frame through ALPN (`http/1.1` or
`h2`; no cleartext HTTP, no `h2c`). From P3b the feature is in the default build; the API stays off
until `http.enabled = true`, and without it the port offers only `amp/1`.

**Routes**, generated from each method's `OpSpec` by `agent-memory-codegen`, never written by hand:

| Request | Meaning |
| --- | --- |
| `POST /v1/<operation>` | One operation. `<operation>` is the method's CLI words joined by `-`: `/v1/remember`, `/v1/recall`, `/v1/note-append`, `/v1/agent-create`, `/v1/rule-apply`, `/v1/identity-changes`, `/v1/enroll-start`. Body: the `XRequest` in AMP-JSON (`{"meta": {…}, "input": {…}}`, `Content-Type: application/json`); response: the `XResponse` envelope `{ok, data, meta, error}` ([interfaces §3.2](agent-memory-interfaces.md#32-response)) |
| `POST /v1/subscribe`, `POST /v1/agent-export` with `Accept: text/event-stream` | The two streams, as Server-Sent Events (below). `GET` variants with the AMP-JSON `XRequest` in the `request` query parameter serve the browser UI's `EventSource` and download links, with the cookie session only: a token never travels in a URL |
| `POST /v1/agent-export` with `Accept: application/x-ndjson` | Export as a chunked download of `agent-memory-export/1` JSON lines (storage §14) |
| `GET /v1/schema`, `GET /v1/schema/<operation>` | Discovery: every operation with its path, role, phase and JSON Schemas (the same data as `schema all`). No credential needed |
| `GET /v1/openapi.json` | An OpenAPI 3.1 document generated from the protos (optional, `http.openapi = true`) |
| `GET /ui/`, `POST /ui/login`, `POST /ui/logout` | The v2 UI's static files when `agent-memoryd` serves it (`http.ui = true`), and its browser session: a one-time code from the `ui login` operation, exchanged for a cookie ([access §6.9](agent-memory-access.md#69-http-clients-and-browser-sessions)) |

Why these names: one vocabulary across the CLI, the docs, the catalogue and the URLs, readable by
people and agents, lower-case kebab case as URL paths conventionally are, and mechanically derived
from `OpSpec.cli`, so a new operation gets its route by regeneration. Resource-style REST
(`GET /agents/{id}`) was rejected: the operations are verbs with structured inputs, many are not
create/read/update/delete, and a second mapping would drift from the contract. Every operation is
`POST`, reads included, because inputs and `meta` are structured JSON; `GET` serves only discovery
and `EventSource` streams.

**Request details.**

- `meta.agent` may be omitted with an agent token (it defaults to the token's agent); an admin names
  the agent. `meta.idempotency_key` may also come from an `Idempotency-Key` header (both present and
  different: 400). `meta.deadline_ms` is the call's deadline, as on the frame.
- `RequestMeta.render` defaults to `none`: responses carry typed data and clients render it. A
  client may ask for `render: "text"` to get the server's compact text in `data.text` (memory fence
  included); `render: "json"` adds nothing over HTTP and is treated as `none`.
- Body ≤ 4 MiB (the frame cap); the per-operation limits apply as on the frame. At most 64 requests
  in flight per `h2` connection. HTTP/1.1 keep-alive and idle timeouts follow the frame's 5-minute
  idle rule; request headers must arrive within 10 s.

**Status codes.** Business outcomes, successful or not, are HTTP **200** with `ok` telling which:
`invalid_input` (a well-formed request whose input fails the schema), `not_found`, `ambiguous`,
`forbidden` from trust rules, `conflict`, `too_large` (budgets and quotas), `unsupported`,
`version_unsupported`. Transport, authentication and server-state failures use HTTP status codes,
always with the same JSON envelope (`ok: false` and the `error`) in the body:

| HTTP | When | `error.code` |
| --- | --- | --- |
| 400 | The body is not JSON, or not an AMP-JSON `XRequest`; conflicting idempotency keys | `invalid_input` |
| 401 | No credential, or an expired, revoked or unknown token (`WWW-Authenticate: Bearer error="invalid_token"`) | `unauthenticated` |
| 403 | The credential's role cannot call this operation; a cookie request without a valid CSRF token or from another origin; a cookie-session write more than 5 minutes after its login | `forbidden` |
| 404 | Unknown operation path | `unsupported` |
| 405 | A method other than `POST` on an operation (other than the `GET` stream and discovery routes) | `unsupported` |
| 413 | Body over 4 MiB | `too_large` |
| 415 | `Content-Type` is not `application/json` | `invalid_input` |
| 429 | `busy`: lane or pipeline back-pressure, rate limits; `Retry-After` in seconds (rounded up from `retry_after_ms`) | `busy` |
| 500 | `internal` (a defect) or `storage` (an I/O or integrity failure), with an incident id | `internal`, `storage` |
| 503 | `unavailable`: a store migrating, the model loading for an operation that needs it, the server draining; `Retry-After` | `unavailable` |
| 504 | `deadline_exceeded` | `deadline_exceeded` |

A client that disconnects cancels its request (`cancelled`, logged, no response). Naming an agent the
token is not bound to stays `not_found` with status 200, indistinguishable from a missing agent.

**Streams: Server-Sent Events** (`text/event-stream`).

- `subscribe`: each `MemoryEvent` is one event, `event: memory`, `id: <agent_id>/<seq>` (the per-agent
  sequence), `data:` the event in AMP-JSON. A comment line (`: keepalive`) every 15 s keeps proxies
  open. The stream ends with `event: result` carrying the call's `XResponse`, as the frame's `Result`
  ends a stream.
- Resuming: `Last-Event-ID` resumes the named agent exactly after that sequence; a client that
  subscribed to several agents sends its own `after` map (`{agent: seq}`) to resume all of them
  exactly. Events are at-least-once and idempotent by `(agent_id, seq)`, so a duplicate after a
  reconnect is dropped by the client; none is lost within the 30-day retention.
- `agent-export`: `event: chunk` with an `ExportChunk`, or, with `Accept: application/x-ndjson`, the
  export's JSON lines as a chunked download whose last line is the export footer with its blake3
  hash, so a cut download is detected.

**Authentication.** `Authorization: Bearer amt_…` with any access token (agent or admin), checked
exactly as on the frame, on every request. HTTP has no handshake: tokens are obtained over the AMP
frame (device or admin key proofs) or issued by an admin (`token issue`). The
browser UI uses a same-origin, HttpOnly cookie session with CSRF protection instead
([access §6.9](agent-memory-access.md#69-http-clients-and-browser-sessions)). Tokens never travel
in URLs. **CORS** is off by default; `http.cors_origins` lists exact origins allowed to call the API
with bearer tokens (never with the cookie: `Access-Control-Allow-Credentials` is never sent).

**Codegen** writes the routes, the OpenAPI 3.1 document and TypeScript types for the UI from the
protos ([interfaces §2.3](agent-memory-interfaces.md#23-code-generation)).

### 4.6 MCP bridge

`agent-memoryd mcp` is an MCP stdio server for MCP-capable harnesses. It opens no store and loads
no model: it is an AMP client of the running server that resolves the agent and uses credentials
exactly like the light CLI ([access §4](agent-memory-access.md#4-identity-resolution)). Tools: one per
agent verb (`memory_remember`, `memory_recall`, `memory_about`, `memory_reflect`, `memory_forget`,
`memory_check`); descriptions ≤ 300 characters each; tool definitions ≤ 1,500 tokens in total. The
`context` block is resource `memory://context`. `memory_forget` retracts. With `purge` the first call is a dry run that
shows what would go and gives a code, and only a second call with that code deletes (AM-ADR-152).

### 4.7 Rust library

`agent_memory_core::Engine` is offered for Rust programs that accept the dependency footprint (the
embedded database and the model runtime); it is what `agent-memoryd` composes. Hosts are not
expected to link it.

## 5. Deployments and authentication

### 5.1 Deployments

There is no server "mode" that changes what a connection may do: every connection authenticates as
`agent` or `admin` ([access §2](agent-memory-access.md#2-roles)). Deployments differ in where the
server listens and how credentials are issued:

| Deployment | Listeners | Credentials | Supervised by |
| --- | --- | --- | --- |
| Standalone, single user | Unix socket and loopback TLS (`tls://`, token required) | The owner admin key from `agent-memoryd init` (a `0600` file); device keys enrolled automatically by the CLI with that key. Agents run as the person are not isolated from each other's stores without a sandbox ([access §8](agent-memory-access.md#8-threat-model)) | The person: `agent-memoryd serve` (or their own supervisor) |
| Host-managed (Agentic Org and other hosts) | The Unix socket in the host's private directory (the host's own connection) and `tls://` on an address the host's agent sandboxes may reach (token required) | The host's service admin key in its private directory; per-agent tokens injected into sandboxes, or the host brokers | The host |
| Shared or remote server | `tls://` on a network address (token required), and the Unix socket for the operator on that machine | Device-code enrollment approved by the admin | The operator (their own service manager or container) |

**Sandbox requirement for hosts.** A host-managed deployment isolates agents only as well as the
host's sandbox: agents must not reach the host's private directory (the Unix socket and the service
admin key) or the server's data root. A sandboxed agent needs only outbound TCP to one host and port
(`AGENT_MEMORY_SERVER`) and its token in the environment. Agentic Org runs managed agents in its
sandbox with those paths denied and allows the agent sandboxes to reach the TLS listener
([interfaces §12](agent-memory-interfaces.md#12-agentic-org-integration)).

### 5.2 Authentication by connection

| Connection | Authenticated by | Role and agent |
| --- | --- | --- |
| `tls://` or Unix socket with an agent access token | Token hash lookup, required on every connection (the Unix socket also refuses other OS users, as hygiene) | `agent`, the token's agent only |
| TLS or Unix socket with a device proof | Signature over the TLS exporter (TLS) or a server nonce (Unix socket) by an enrolled device key; issues an access token | `agent`, the device's agent |
| Admin token | Issued for a proof by an admin key: the owner admin key or a host's service admin key (audited with the credential id and kind) | `admin` |
| Unenrolled caller | Nothing: only `hello`, `schema`, `enroll start` and `enroll poll` are allowed | None |
| HTTP/JSON API (P3b) | `Authorization: Bearer amt_…` (token hash lookup), or, for the built-in UI only, the `__Host-am_session` cookie plus the CSRF header | As the token; the cookie session is `admin` |
| MCP bridge | It is a light-CLI-like client | As its credential |

Trust of written content follows from the role: agents write at `agent` trust; admin connections may
assert `system`, `person` or `admin` for content they relay
([access §2.2](agent-memory-access.md#22-roles-and-trust-are-different-things)).

## 6. Server lifecycle

### 6.1 Ways to run

| Mode | Started by | Stops | Use |
| --- | --- | --- | --- |
| Foreground | `agent-memoryd serve` | SIGTERM, Ctrl-C | Standalone users, development, containers (`serve` as the entrypoint) |
| Host-supervised | The host spawns `agent-memoryd serve --data-root <dir> --listen unix:<private dir>/agent-memoryd.sock --listen tls://<addr>:<port>` and restarts it with backoff | The host | Agentic Org's office ([interfaces §12](agent-memory-interfaces.md#12-agentic-org-integration)) |
| Operator-supervised | The operator's own service manager (a systemd system unit, a container platform) running `serve` | The supervisor | Shared or remote servers |

agent-memory ships no launchd or systemd units and does not use socket activation. **No
auto-spawn**: the light CLI never starts the server, in the background or otherwise (REVIEW F-11:
detached processes escape supervision, race each other and inherit the wrong environment).

### 6.2 Start, readiness, single instance

1. Take `run/serve.lock` (`flock`); if held, exit 1 with `already serving at <listeners>`.
2. First run only: `agent-memoryd serve` refuses to start on an uninitialized data root and prints
   `agent-memoryd init` (which creates the data root, the server id, the TLS keys and the first
   admin credential, [access §6.5](agent-memory-access.md#65-admin-credentials)).
3. Open and migrate `registry.db`; bind listeners; answer `hello` at once (target ≤ 150 ms from
   exec). Agent stores open lazily on first use and migrate then (storage §13).
4. Model: if the configured model is in the cache, verify and load it in a background thread;
   otherwise start the download (§9.3). Until it is loaded, recall degrades to lexical + graph at
   once (round 19, AM-ADR-81: recall's deadline governs, so there is no `vector_wait_ms`) and
   reports `meta.degraded: ["vector_loading"]` or `["vector_downloading"]`, or
   `["vector_unavailable"]` while the model is missing with `download = "manual"`; `status` shows
   the state (`missing`, `downloading`, `loading`, `ready`, `failed`) and progress.
5. Resume leased pipeline jobs whose leases expired.

**One-shot `agent-memoryd <op>`** (SC-5, built in P0): a word that is not a daemon command
(`init`, `serve`, `schema`, `setup`, `admin`, `help`) but names an operation (`remember`,
`agent list`, ...) is forwarded to the running server over the Unix socket named in
`settings.json` (`AGENT_MEMORY_SERVER` overrides it). It signs as the owner admin key `init`
wrote (`0600`, `<config dir>/keys/<server id>/adm_*.key`; `AGENT_MEMORY_ADMIN_KEY` names another)
and prints what the light CLI prints, using the CLI's request building and rendering (`--agent
<id>` acts for an agent, `--json` as usual). It never starts a server and never opens the stores:
with no server running it prints `the memory server is offline` with the hint
`agent-memoryd serve` and exits 1, and a write is not spooled. A word that is no operation is a
usage error (exit 2).

### 6.3 Idle behaviour and shutdown

- **Model unload**: after 15 minutes without embedding work the encoder weights are freed; the next
  embedding reloads them (target ≤ 1 s).
- The server never exits by itself when idle.
- **Graceful shutdown** (SIGTERM): send `GoAway`, stop accepting, finish in-flight calls (writes
  first) within 5 s, release job leases, checkpoint every open store, exit. A second SIGTERM exits at
  once; committed transactions are durable.
- **Crash**: the supervisor (the person, host or operator) restarts the server; acknowledged writes
  are durable; leased jobs are reclaimed when their leases expire; clients replay their spools.

### 6.4 Versions and upgrades

- `hello` negotiates the protocol major; the server supports the previous major for at least six
  months after a new one ships. A light CLI that calls an operation the server does not know gets
  `unsupported` with an upgrade hint.
- A server upgrade migrates the registry at start and each agent store lazily (storage §13). A new
  default embedding model is downloaded and re-embeds lazily (§9.4).

## 7. Offline behaviour

| Situation | Behaviour |
| --- | --- |
| Socket missing, connection refused, or TCP connect fails at once | Offline at once (no wait) |
| Connected | Wait up to two seconds for HelloOk within the caller's time budget. Allow time for the Unix key challenge and final authenticated HelloOk. |
| No reply after sending | Commit is uncertain. Retry the identical write with its original receipt key and credential within the deduplication window. |
| TLS pin or server identity mismatch | Refuse the request, exit 1 and leave pending records untouched. |
| Permission denied, revoked credential or unsupported capability | Return the refusal. No write enters the offline queue on that answer. |

### 7.1 Local acceptance

Only the ordinary typed CLI path for `remember`, `reflect` and `forget` can
report `ok spooled sp-…` and exit 0. The corresponding JSON status is
`meta.status = "spooled"` with the warning `server_offline`. This confirms
that the request is durable on this client. Server commitment remains unconfirmed.
Reads, dry runs, forwarded operations, raw `--input-json`, Capture and other
writes cannot use this path. An SDK host owns its own write journal.

Queueing needs a known server ID, agent ID and issuing credential. An enrolled
identity supplies these. A host should supply `AGENT_MEMORY_SERVER_ID` and an
`agt_…` ID in `AGENT_MEMORY_AGENT` alongside its token and pinned route.
A route or a handle alone cannot identify the original recipient after a restart.

The directory `<state dir>/agent-memory/spool/{tmp,new,rejected}/` holds private
files (mode 0600) in directories of mode 0700. The v2 SpooledCall records the
first attempt time, client, server, agent, session, workspace, method, encoded
request, operation key and a SHA-256 digest bound to the credential type. A device
uses its stable device ID through renewals. An injected token must match exactly.
The digest is only a local comparison value. There is no bearer credential or key
in the record. Request **content** is present on disk, so protect the state
directory and backups accordingly. Version 2 uses the `.amp2` extension so older
clients leave new receipts alone. Older `.amp` records stay visible for review.
Avoid switching back to a legacy client while it could replay unbound requests.

Writers sync the temporary file, rename into `new/` and sync the directories.
The record limit is 256 KiB including its envelope. The queue holds at most 1,000
records and 64 MiB in total. A full queue or conflicting pending request fails
explicitly. Do not retry with a new key after an uncertain result.

### 7.2 Replay and recovery

After eligible successful calls the CLI attempts a bounded replay, up to 20
records and a 50 ms budget. Use `agent-memory spool list` to see pending receipts
and `agent-memory spool flush` to retry them explicitly. Replay keeps the original
encoded request and key. The server scopes deduplication by credential and store
for 24 hours. An accepted operation can therefore survive a lost response.

- Replay requires the original agent, server and credential. A different token,
  login or destination leaves the record pending. Restore the original authorized
  scope before retrying.
- Records older than the retry window, future timestamps and v1 records without
  a credential binding require reconciliation. Check the original server's data
  and audit history. Preserve the local record until the outcome is known.
  Reissue only a confirmed missing operation. Drain v1 queues with the original
  credential before upgrading when it is safe to do so.
- Permanent server refusals (`invalid_input`, `forbidden`, `conflict`) move
  the record to `rejected/` with the reason. Inspect it there before the seven-day
  cleanup. Transient errors leave work pending. The server never reads client
  spool files and cannot erase a remote client's copies.

## 8. Zero-setup story (standalone)

1. Install the release package (both binaries; no model data): Homebrew, a `.deb`/`.rpm`, or a
   tarball.
2. Once per machine: `agent-memoryd init` (creates the data root, the server id and TLS keys, and the
   owner admin key, a `0600` file in the user's configuration directory; it says that whoever can
   read that file is an admin and that agents are isolated from each other only by a sandbox),
   then `agent-memoryd serve` (the person runs it, or adds it to their own login items or
   supervisor). The model downloads in the background on first start; memory works at once in
   degraded mode and reaches full quality when the download completes.
3. Once per agent, in its repository: `agent-memory init <handle>` creates the agent, writes
   `.agents/agent-memory/<handle>/agent-memory.json` (commit it), enrolls this machine automatically
   with the owner admin key,
   and prints the line to add to the agent's instructions. Optionally `agent-memoryd setup --harness
   claude-code|codex` installs the capture hooks ([interfaces §8.12](agent-memory-interfaces.md#812-capture)).
4. Agents run `agent-memory remember "..."`; with several agents in the repository they pass
   `--agent <handle>` or their harness sets `AGENT_MEMORY_AGENT`.
5. On another machine or instance: clone the repository (the identity file comes with it) and run
   `agent-memory login`; on a remote server the admin approves the device code. Same agent, same
   memory.

Before step 3, calls fail closed with the exact command; when the server is not running, writes are
spooled; nothing is lost.

### 8.1 Harness hooks as built (P1b B4, round 21)

`agent-memoryd setup --harness claude-code|codex [--scope local|project|user] [--agent <handle>]
[--yes] [--dry-run]` shows the change, checks the harness's version and writes only the file the
harness reads its hooks from; an existing file is copied once to `<name>.agent-memory.bak` and
replaced atomically, and a path that resolves outside the repository (or the home) is refused:

| Harness | Scope | File | Hooks |
| --- | --- | --- | --- |
| Claude Code | `local` (default) | `<repo>/.claude/settings.local.json` (not committed) | `PostToolUse` on `Bash`, `PostToolUseFailure` on `Bash` (from 2.0.0), `Stop` and `SessionEnd` (round 23; the same 1.0.38 threshold as `Stop`), each running `agent-memory capture --hook claude-code [--agent <handle>]` |
| Claude Code | `project` | `<repo>/.claude/settings.json` (committed, shared) | As above |
| Claude Code | `user` | `~/.claude/settings.json` | As above |
| Codex | | `$CODEX_HOME/config.toml`, else `~/.codex/config.toml` | `notify` = `agent-memory capture --hook codex` |

The version check needs Claude Code 1.0.38 (hooks) and adds `PostToolUseFailure` from 2.0.0, and
Codex 0.1.0; it reads `<harness> --version` (`--harness-bin`, `--skip-version-check`). These
versions and the payload shapes come from the harnesses' documented formats and are not yet
verified on a real install: dogfooding confirms them. What the adapters capture, and with what
trust, is in [interfaces §8.12](agent-memory-interfaces.md#812-capture): the matched test or build
segment of a command with its exit status (never the tool's output), and the turn's transcript.

## 9. Embedding model

A local embedding model is required (owner decision, REVIEW Q5). It is **not bundled**: the server
downloads it on demand, pinned by hash (owner decision, round 4). Lexical + graph retrieval is the
degraded mode while the model downloads or loads, or when it cannot be fetched; never a shipped
configuration.

### 9.1 Choice

| Candidate | Licence | Params / dims | Languages | Reported MTEB multilingual retrieval | Decision |
| --- | --- | --- | --- | --- | --- |
| **`ibm-granite/granite-embedding-97m-multilingual-r2`** (2026) | Apache-2.0 | 97M / 384, CLS pooling, ModernBERT, 180k-token multilingual vocabulary, context up to 32k (we truncate at 512) | Pretrained on 200+ languages; retrieval tuned for 52 languages and code | 60.3 (vendor-reported) | **Default** |
| `intfloat/multilingual-e5-small` | MIT | 118M / 384, XLM-R, needs `query:`/`passage:` prefixes, 512 tokens | ~100 | 50.9 (as reported by IBM) | Not a fallback: about 25 % less compute per token (S-2), for lower quality |
| `ibm-granite/granite-embedding-311m-multilingual-r2` | Apache-2.0 | 311M / 768 (Matryoshka to 384) | as above | 65.2 (vendor-reported) | Optional "quality" model, not default (3× compute; uses GeGLU, which our port must honour from its config) |
| `google/embeddinggemma-300m` | Gemma Terms of Use (use restrictions incorporated by reference) | 308M / 768 | 100+ | 62.5 (vendor-reported) | Not offered: licence is not OSI-approved and binds downstream use |
| `ibm-granite/granite-embedding-small-english-r2` | Apache-2.0 | 47M / 384 | English | n/a | Option for English-only installs |
| `BAAI/bge-small-en-v1.5` (earlier default) | MIT | 33M / 384 | English | n/a | Superseded: English only |

Why the default: permissive licence compatible with this repository's Apache-2.0; multilingual
(people's messages and documents are not all English) and code-aware; 384 dimensions keep vectors
small (1.5 KB f32, 48 B binary); small enough for CPU (97M parameters, most of them in the token
embedding table, which is looked up, not multiplied: 56.6 MFLOP per token in the encoder, S-2). The
quality numbers are the vendor's; our own retrieval suite (S3) decides.

Sources for the figures above (checked 2026-12-02): the model card of
[granite-embedding-97m-multilingual-r2](https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2)
and IBM's [release note](https://huggingface.co/blog/ibm-granite/granite-embedding-multilingual-r2)
(parameters, dimensions, pooling, vocabulary, languages, licence, the retrieval comparison table);
the [EmbeddingGemma model card](https://huggingface.co/google/embeddinggemma-300m) (Gemma Terms of
Use); the multilingual E5 technical report (arXiv:2402.05672). Vendor scores are not reproduced by
us until S3 runs.

### 9.2 Runtime (decided by spike S-2)

Spike S-2 ([results](../spikes/embed-candle/RESULTS.md)) ran the model on `candle`, `ort` and `tract`
against a `sentence-transformers` f32 reference on 100 fixture texts in 29 languages and code. Its
machine was a shared 4-vCPU Granite Rapids VM (AVX-512 and AMX, but `candle` ran its AVX2/FMA
kernels, as on an AVX2 laptop; `ort` and `tract` used AVX-512), not the reference laptop.

- **`candle` 0.11.1, f32 compute, with our own ModernBERT port** (about 300 lines in
  `agent-memory-embed`). Not `candle-transformers`: its ModernBERT hard-codes GeGLU, while this model
  uses SiLU (`hidden_activation = "silu"`), which gives cosine 0.714 against the reference. Our port
  reaches min cosine 1.000000 (max 1−cos 1.2e-7), also at 2,048 tokens. The server does not depend
  on `candle-transformers`. The port must honour, from the model's config: SiLU, global attention
  every 3 layers with a ±64-token sliding window on the others, rope theta 150,000 (global) and
  160,000 (local), no biases, no attention norm in layer 0. The committed reference-vector test
  guards it on every `candle` upgrade (pinned exactly).
- **Not quantized, not f16 or bf16**: f16 is exact enough but 2 to 2.5× slower on x86 `candle`; bf16
  is slower and fails at long inputs (0.992); Q8_0 passes by a thin margin and is slower. `candle`'s
  `QTensor::quantize` ignores a tensor's layout offset, so quantizing a narrowed view silently
  quantizes the wrong rows (cosine 0.11): we never quantize views (and do not quantize at all).
- **Loader: a safe `pread` loader, not `mmap`.** It parses the safetensors header, reads the 73
  encoder tensors (57 MB bf16, 113 MB as f32) with `read_exact_at`, and reads token-embedding rows
  on demand (768 bytes per token): the 138 MB token table stays on disk (in the page cache) and never
  enters RSS. No `unsafe` (the planned `mmap` exception is removed); a file changed under the reader
  gives wrong numbers, not undefined behaviour, and the files are hash-checked and read-only anyway.
  The weights are bf16 in the file; the encoder computes in f32. `malloc_trim(0)` after loading the
  tokenizer and the model (the 25 MB `tokenizer.json` leaves about 180 MB of freed but retained
  heap). RSS with the model loaded: **172 MB** (282 MB peak during load).
- **Tokenizer**: the `tokenizers` crate, default features off, feature `fancy-regex` (the
  pre-tokenizer needs a look-ahead; no `onig`). That feature is implicit, not documented, so
  `tokenizers` is pinned exactly and a **token-id parity test against the Python tokenizer stays
  mandatory** (S-2: 100/100 identical). Dependency exception: `tokenizers`, `regex` (with
  `regex-automata`, `regex-syntax`, `aho-corasick`), `fancy-regex`, `zip` and `rand` (with
  `rand_distr` and `float8`) are in the closure, pulled by `tokenizers` and by `candle-core` 0.11.1
  itself; they are allowed inside `agent-memory-embed` only
  ([implementation plan §3](agent-memory-implementation-plan.md#3-engineering-rules-adopted-from-the-host-repository)).
- **Threads**: one per core up to 4 for query embeddings (AM-ADR-135; the spike used 2), 1 for background
  batches of 8 to 32 (larger batches add nothing), in separate crews that never wait for a paused thread;
  both configurable. Background batches run at low OS priority; query embeddings never wait behind a batch.
- **Queries are embedded from their first 32 tokens** (round 18, `recall.query_embed_max_tokens`):
  the cap keeps the vector branch inside recall's deadline for any query length; lexical search uses
  the whole query ([recall §3.5](agent-memory-recall.md#35-deadline-driven-recall)).
- **Inputs are truncated at 512 tokens** (2,048 tokens take about 3 s at 705 MB peak RSS). Details
  are not embedded in v1. No prefixes (the model's query and document prompts are empty); CLS
  pooling and L2 normalisation are manifest constants.
- **Apple Silicon** with `candle`'s `accelerate` feature is untested; the implementation plan
  measures it before the macOS budgets are fixed.

| S-2 result (candle f32, our port) | Measured on the S-2 VM | Gate |
| --- | --- | --- |
| Cosine vs reference, 100 texts | min 1.000000 | ≥ 0.999 |
| Query embedding, 2 threads, ≤ 16 tokens (p50 / p95) | 26.2 / 34.0 ms | p50 ≤ 30 ms, p95 ≤ 45 ms (re-budgeted, §11) |
| Query embedding, 2 threads, ≤ 64 tokens (p50 / p95) | 56.9 / 67.3 ms | p50 ≤ 60 ms, p95 ≤ 80 ms (re-budgeted) |
| Background throughput, 1 thread, batches of 8 to 64 | 8.2 to 8.9 memories/s at 128 tokens (about 1,100 tokens/s) | ≥ 1,000 tokens/s per thread (re-budgeted, stated in tokens) |
| RSS with the model loaded | 172 MB | ≤ 350 MB for the whole server |
| Verify and load (cached) | blake3 43 ms, tokenizer 0.6 to 0.85 s, model 0.04 to 0.2 s | ≤ 2 s |
| Size added to `agent-memoryd` | +6.45 MB (candle + tokenizers) | within ≤ 45 MB |

The original gates (p50 ≤ 15 ms at 64 tokens; ≥ 50 memories/s on one thread) are above what any CPU
runtime reached: the encoder costs 56.6 MFLOP per token, so 50 memories/s of 128 tokens needs about
362 GFLOP/s on one core, above the f32 peak of current x86 cores. They are replaced by the budgets
above (owner re-budget, round 5).

**`ort` is the owner-selectable alternative, not the default.** ONNX Runtime f32 is about 2× faster
(64 tokens, 4 threads: 25.4 / 29.6 ms) and equally exact, but it uses about 450 to 510 MB RSS loaded
(fails the 350 MB budget), is native C++ behind FFI (+24.3 MB statically, or a 34.8 MB
`libonnxruntime.so` to download and pin), and its default build downloads binaries from
`cdn.pyke.io`. If the owner selects it: `default-features = false` with `load-dynamic`, and the
library downloaded and pinned by hash like the model; its speed lets the query cap rise from 32 to
64 tokens within recall's deadline (round 18). `tract` and int8 models are not options: IBM's
int8 ONNX file fails accuracy (min cosine 0.920) under both `ort` and `tract`, and `tract` f32 is
slower than `candle` in batches and uses 453 to 570 MB.

### 9.3 Download on demand, pinned by hash

Like Agentic Org fetches its tools: a manifest pinned in the binary, exact sizes and hashes checked
while streaming, an atomic install into a content-addressed cache.

- **Pinned manifest.** `agent-memoryd` embeds, as constants, the manifest of each model it can use:
  file names, sizes, blake3 hashes, the upstream repository and revision, dimensions, pooling,
  prefixes, special tokens, maximum tokens and licence id. Nothing outside the manifest is ever
  loaded. For the default model (revision `835ad14087e140460703cf0fae09f97d469d65c2`, from S-2):

| File | Bytes | blake3 |
| --- | ---: | --- |
| `model.safetensors` (bf16, 74 tensors) | 194,889,568 | `c359dc278c8629c64f62073c112a7ac6eb2d2af01f45bddc683b5ff1470743ee` |
| `tokenizer.json` | 25,301,672 | `a4c80932105ba8e1f1d02320f297d45e18ee5aa1f9cb97f384687c5c55e27949` |
| `config.json` | 1,216 | `993a09678dc9dfaf163d472927e05fa042fdc0e36cc55b857e1bcf7f06fac099` |

  220,192,456 bytes (220.2 MB) in all. Constants, not files: CLS pooling, L2 normalisation, 384
  dimensions, query and document prefixes `""`, CLS `<|startoftext|>` = 179934, SEP `<|return|>` =
  179938, pad `<|endoftext|>` = 179935, truncation at 512, and the **code centre**: the 384 f32 means
  (1,536 bytes, with its blake3) that the binary codes of vector search are centred on
  ([storage §10.3](agent-memory-storage.md#103-search-at-1m-memories-frequent-terms-and-binary-codes-s-3)).
  The centre is computed once per model revision, as the mean embedding of a pinned reference
  corpus, by a release tool whose corpus and revision are recorded with the manifest; it is a
  property of the model, not of a store (S-6: the means of two unrelated corpora have a cosine of
  0.997 and give the same recall). **The upstream repository has no
  `LICENSE` or `NOTICE` file** (Apache-2.0 is declared only in the model card), so `LICENSE` (the
  Apache-2.0 text) and `NOTICE` (attribution) ship with `agent-memoryd`, not from the mirror. The
  ONNX files and `model.sig` are not downloaded.
- **When.** At server start when the configured model is not in the cache, and on `agent-memoryd
  model install`. `embedding.download = "auto"` (default) or `"manual"` (never contacts the network;
  `status` shows the install command).
- **From where.** `embedding.mirrors` (default: the upstream revision's file URLs on Hugging Face),
  overridable by `AGENT_MEMORY_MODEL_MIRROR`; HTTPS only (plain `http://` only to a loopback
  address, for the test fixture server), through the standard proxy variables. A
  mirror needs no trust: every byte is checked against the pinned hashes. Hugging Face redirects
  `resolve/<rev>/<file>` to a CDN host (`us.aws.cdn.hf.co`), so an egress allow-list needs both
  `huggingface.co` and that host; files are served uncompressed.
- **How.** Each file streams into `<data root>/models/.partial/<blake3>/` with resumable range
  requests; size and blake3 are checked while streaming (an overrun is refused at once); verified
  files are renamed atomically into `<data root>/models/<blake3>/` (files `0400`, directory `0500`),
  the directory named by the weights file's blake3.
  Retries back off from 5 s to 10 minutes; failures are reported in `status` and the server stays
  degraded.
- **Progress.** `status` and `hello` report the state (`missing`, `downloading 84/220 MB`,
  `verifying`, `loading`, `ready`, `failed: <reason>`); responses carry
  `meta.degraded: ["vector_downloading"]` until the model is ready (`["vector_unavailable"]` while it
  is missing); recall works throughout (lexical + graph). The embedder port's states are `Missing`,
  `Downloading { done, total }`, `Loading`, `Ready`, `Unloaded` and `Failed` (P1a A5).
- **Offline installs.** `agent-memoryd model install --from <file>` takes a directory or an
  uncompressed tar archive (gzip is refused with the hint to unpack it) holding the manifest's files,
  verifies them against the embedded manifest and installs them the same way. Air-gapped machines and hosts that pre-seed their own cache use it.
- The download is the only network access the server makes on its own; with
  `download = "manual"` it makes none. Our `LICENSE` and `NOTICE` for the model are listed by
  `agent-memoryd model list`.

### 9.4 Model upgrades and re-embedding

1. A release with a different default model (or `model use <name>`) downloads the new model (§9.3)
   and then creates a `building` embedding space in each agent store, lazily when the store is
   opened.
2. `reembed` jobs fill it in sleep cycles (batches of 8 to 32 on the background thread) while recall
   keeps using the active space; new memories get vectors in both spaces while both models are
   loaded.
3. At 100 % coverage one transaction makes the new space `active` and the old one `retiring`; old
   vectors are dropped by `purge`. Vectors of different spaces are never compared.
4. `model gc` removes cached weights that no store references. **As built in P1a** (A5, round 19):
   spaces and re-embedding are P1b's `reembed`, so `model use` switches the active model and queues
   no re-embedding (`agents_queued: 0`), and `model gc` keeps only the active model, because the
   stores' spaces are not consulted yet. **Still so after P1b** (round 21): no P1b package carried
   steps 1 to 3 (P1b's `reembed` jobs add a missing vector in the active space only), so where
   re-embedding after a model change lands is an open owner item (recommended: P2; the default
   model does not change within the MVP).
5. **Code centres.** A new space takes its code centre from the model's manifest (§9.3) and keeps it:
   a centre never changes within a space, so codes and queries are always centred alike. A release
   that ships a new centre for the same model revision does not run the model: the `reembed` job
   (also `maintain reembed`) creates a `building` space with the same model and the new centre,
   copies the f32 vectors and recomputes their codes (about 2.1 s per 1M memories, no model needed), and switches it `active`
   in one transaction like step 3. Until then the store keeps its old centre, which stays correct.

## 10. Environment (light CLI)

| Variable | Meaning |
| --- | --- |
| `AGENT_MEMORY_AGENT` | The agent's handle or agent id, set by a harness configuration or a host ([access §4](agent-memory-access.md#4-identity-resolution)) |
| `AGENT_MEMORY_SERVER`, `AGENT_MEMORY_SERVER_ID`, `AGENT_MEMORY_SERVER_PIN` | Server URL, id and TLS pin (SPKI SHA-256), injected by a host for sandboxed agents (otherwise taken from the committed `agent-memory.json`). The URL's scheme picks the transport: `unix:<path>` or `tls://host:port` (token required) |
| `AGENT_MEMORY_TOKEN`, `AGENT_MEMORY_TOKEN_FILE` | A host-injected access token, or a file the host rewrites before expiry ([access §6.6](agent-memory-access.md#66-tokens-for-sandboxed-agents)) |
| `AGENT_MEMORY_ROOT` | Repository root for identity files, when the working directory is outside it |
| `AGENT_MEMORY_SESSION`, `AGENT_MEMORY_PARENT_SESSION`, `AGENT_MEMORY_SUBAGENT` | Session id, the parent session of a sub-agent, and the sub-agent's label |
| `AGENT_MEMORY_THREAD_KIND`, `AGENT_MEMORY_THREAD_TITLE`, `AGENT_MEMORY_THREAD_LINK`, `AGENT_MEMORY_FORK_OF` | T1 (round 27): the session's thread fields: `main`, `thread`, `subagent` or `task`; a title; the host's link to reopen the thread; the session it was forked from ([interfaces §3.1](agent-memory-interfaces.md#31-request-metadata)) |
| `AGENT_MEMORY_TRAJECTORY` | The current task or attempt (outcomes; staging from P2) |
| `AGENT_MEMORY_MODEL` | Label of the model running the agent; informational. Only a label asserted by an admin client is used for self-report calibration ([model §4.3](agent-memory-model.md#43-calibrating-self-report)) |
| `AGENT_MEMORY_FORMAT` | `text` (default for agents) or `json` |
| `AGENT_MEMORY_SOCKET` | The Unix socket that `unix:default` means (§4.1) |
| `AGENT_MEMORY_ADMIN_KEY` | A service admin key file for admin commands; its id is read from `<file>.id` ([access §6.5](agent-memory-access.md#65-admin-credentials)) |
| `AGENT_MEMORY_KEYRING` | `off` skips the kernel keyring token cache and uses the runtime-directory file ([access §6.4](agent-memory-access.md#64-handshake-and-access-tokens)) |

Server configuration (TOML) is in [architecture §12](agent-memory-architecture.md#12-configuration).
**As built** (round 19's follow-up F2, merged with P1b; round 21, AM-ADR-88) the server reads it from
`serve --config <file>`, else `$AGENT_MEMORY_CONFIG`, else `<config dir>/config.toml`
(`$XDG_CONFIG_HOME/agent-memory`, on macOS `~/Library/Application Support/agent-memory`). A missing
default file is an empty configuration; a missing file named by the flag or the variable is an
error. Precedence is **flag > environment variable > file > default**, so the P1a variables below
stay as overrides. The reader takes the TOML subset the file uses (tables, basic and literal
strings, integers, floats, booleans, arrays over several lines, inline tables, comments) without a
dependency. An unknown key or table is a warning at start (the file may come from a newer
version; `vector_wait_ms` names its removal, AM-ADR-81); a value of the wrong type or out of range,
or a key set twice, is an error that names the key and the line. `<data root>/server/settings.json`
(written by `agent-memoryd init`: `tls_listen` and `socket`; the round-18 keys `single_user` and
`admin_presence` are ignored with a line in the log) still gives the listeners when the file has no
`server.listen`.

| Applied | Read and validated but not applied yet (each noted at start when present: what it configures is not built) |
| --- | --- |
| `[server]` `data_root`, `backend` (`postgres` is refused: this build has none), `durability`, `durability_mode`, `durability_sync`, `listen`, `max_connections`, `max_connections_per_ip`, `hello_deadline_s`, `max_call_deadline_s`, `tls_rotate_window_s`; `[auth]` `agent_token_minutes`, `admin_token_minutes`, `enrollment_minutes`; `[stores]` `max_open`; `[embedding]` `download`, `mirrors`, `unload_after_minutes`; `[search]` `frequent_term_docs`, `frequent_term_window`, `frequent_term_floor`; `[recall]` every key; `[limits]` `rules_always_max_tokens`, `notes_max_tokens`; `[worker]` `extractor` (`command` or `none`), `prompt_profile`, `command`, `timeout_s` (P2 C1); `[workspace]` `roots` (P2 C4c); `[dogfood]` `log`, `text` (round 37) | `[server]` `postgres_url`, `postgres_layout`; `[http]` every key; `[client]` `keystore`; `[stores]` `readers`, `idle_close_minutes`, `page_cache_mib`, `cache_budget_mib`; `[embedding]` `model`, `query_threads`, `background_threads`, `batch`, `max_tokens`; `[search]` `code_candidates`; `[model]` every key (`salience_weights` included); `[identity]` every key; `[limits]` `recall_max_tokens`, `episode_retention_days`, `staging_ttl_hours` |

The light CLI does not read the file (it has no TOML parser), so `[client]` takes effect nowhere
yet; the CLI's settings are the variables above. The flags and variables kept as overrides:

| Server setting | Built as |
| --- | --- |
| Configuration file | `serve --config <file>`, else `AGENT_MEMORY_CONFIG`, else `<config dir>/config.toml` |
| Data root | `--data-root <dir>`, else `AGENT_MEMORY_DATA_ROOT`, else `server.data_root`, else `$XDG_DATA_HOME/agent-memory` |
| Listeners | `serve --listen <host:port\|off>`, `--socket <path\|off>`, else `server.listen`, else `settings.json` |
| Connection caps | `serve --max-connections <n>` (1,024), `--max-connections-per-ip <n>` (64), else the file; 0 means no cap |
| `embedding.download` | `serve --download auto\|manual`, else `AGENT_MEMORY_MODEL_DOWNLOAD`, else the file (default `auto`) |
| `embedding.mirrors` | `AGENT_MEMORY_MODEL_MIRROR`, else the file |
| A fixed model directory (tests, the bench) | `serve --model-dir <dir>`, or `AGENT_MEMORY_MODEL_DIR` for the embedder |
| `server.durability_mode` and `durability_sync` | `AGENT_MEMORY_DURABILITY_MODE` = `commit` (design A, default), `stage` (design B, `files`) or `stage-syncfs` (design B, `syncfs`), else the file ([storage §7.3](agent-memory-storage.md#73-writer-lanes-batching-and-group-commit)) |
| `server.tls_rotate_window_s` | `AGENT_MEMORY_TLS_ROTATE_WINDOW_S`, else the file (default 86,400 s; §4.3) |

## 11. Budgets

Targets measured on reference hardware ([architecture §8](agent-memory-architecture.md#8-performance-budgets));
a missed budget blocks the phase exit or is re-budgeted by the owner in writing. The light CLI and
embedding budgets were confirmed or re-set by spikes S-1 and S-2 (measured on a shared 4-vCPU VM with
a 1.25 ms process start-up; see §4.4 and §9.2).

| Item | Budget | S-1 / S-2 measured |
| --- | --- | --- |
| `agent-memory` stripped size (`opt-level = "z"`; the workspace's `[profile.cli]`) | ≤ 3 MB (target 2 MB) | 1.18 MB with TLS, 0.36 MB without |
| `agent-memory` dependency closure | ≤ 25 **linked** crates (build-time proc-macro crates excluded); none of SQLite or another database, `candle`, `tokio`, `hyper`, `serde_json`, `aws-lc-rs`, OpenSSL (a closure test enforces it); `lexopt`, not `clap`. Keystore backends must fit in the same budget | 16 linked (24 in all) with TLS |
| `agent-memory` overhead per call (fresh process, exec to exit, local, excluding server time) | p50 ≤ 3 ms, p95 ≤ 6 ms over the Unix socket and over `tls://` | `tls://` 2.17 / 2.83 ms, Unix socket 1.64 / 2.13 ms |
| `agent-memory` peak memory | ≤ 10 MB | 2.8 MB |
| Token renewal (once per token lifetime) | Signature by the device key plus one call; target ≤ 100 ms | S-5 (Linux): fresh-process signing p95 2.1 ms (file), 10.2 ms (TPM on swtpm) |
| Spooled write | p95 ≤ 5 ms (Linux), ≤ 15 ms (macOS), including two fsyncs | S-7: 1.32 / 4.50 ms p50 / p95 on a virtual disk (met, with little margin; re-measured on the reference runner) |
| `agent-memoryd` default build | ≤ 45 MB stripped (no model data); feature `http` (`axum`, `hyper`, `tokio`, `tokio-rustls`) adds ≤ 6 MB, measured in CI | embedding path +6.45 MB |
| Server start to accepting calls | ≤ 150 ms (no migration) | |
| Model verify and load (background, model cached) | ≤ 2 s | about 0.7 to 1.1 s |
| Model download | Bounded by the network; resumable; never blocks start or calls | 220.2 MB |
| Query embedding (2 threads) | ≤ 16 tokens: p50 ≤ 30 ms, p95 ≤ 45 ms; ≤ 32 tokens (the query cap, round 18): p50 ≤ 40 ms, p95 ≤ 55 ms; ≤ 64 tokens: p50 ≤ 60 ms, p95 ≤ 80 ms | 26.2 / 34.0 ms; about 36 / 45 ms (interpolated, A1a-9 measures it); 56.9 / 67.3 ms |
| Background embedding throughput | ≥ 1,000 tokens/s per thread (about 8 memories/s at 128 tokens, about 45/s at 22 tokens) | about 1,100 tokens/s |
| Server RSS | idle ≤ 80 MB without the model, plus caches of open stores, including their binary-code vector indexes (storage §11); model loaded ≤ 350 MB | model 172 MB |
| Server CPU per connection | Informational: about 0.3 ms per TLS connection (full handshake), about 0.07 ms per Unix-socket connection | 16 parallel CLI processes: 1,801 calls/s over `tls://`, 3,031 over the Unix socket |
| `remember` end to end (CLI → durable ack) | p95 ≤ 10 ms on Linux NVMe, over the Unix socket or `tls://`; ≤ 20 ms on macOS (`F_FULLFSYNC`). The memory never waits for the embedding. With an embedder and a verifier the answer does, to name similar memories: p95 ≤ 40 ms, and up to 0.5 s if the models are busy ([why](plans/v2.2-ask-when-saving.md)) | transport 1.6 ms (Unix socket), 2.3 ms (`tls://`) |
| **`recall` end to end from a sandbox** (round 18, RC-72): the light CLI in its own network namespace or container, fresh process, `tls://` to a server on the same host | **p95 ≤ 99 ms** at 10k and 100k memories, any query up to 512 tokens: CLI ≤ 6 ms + network hop ≤ 3 ms + 80 ms in the server ([recall §3.5](agent-memory-recall.md#35-deadline-driven-recall)) + 10 ms margin; `vector_late` in ≤ 5 % of calls; 1M under the deadline rule (about 110 ms, not gated). A remote link adds 3 round trips | A1a-9; P0 smoke on loopback (reported) |
| Other operations end to end | Server budget ([architecture §8](agent-memory-architecture.md#8-performance-budgets)) + the per-call overhead above | |

The light CLI is built with the workspace's own profile, `cargo build --profile cli -p agent-memory`
(`[profile.cli]` in the root `Cargo.toml`: release with `opt-level = "z"`, fat LTO, one codegen
unit, `panic = "abort"`, stripped); the budgets test measures that binary. **As built in P0**
(round 19): 1.49 MB with 19 linked crates; `recall` per fresh process 1.33 / 1.72 ms p50 / p95 over
the Unix socket and 2.20 / 2.67 ms over `tls://`, all within the budgets above.

## 12. Acceptance tests

Credential, identity-file and role tests are AC-1 to AC-14 in [access §10](agent-memory-access.md#10-acceptance-tests).

| Id | Test |
| --- | --- |
| SC-1 | Frame codec: preface (wrong magic closes silently; unknown format answers a format-1 `GoAway` and closes; no preface within 2 s closes); max length; a malformed frame, a second `Hello` or a reused or lower call id sends `GoAway{protocol_error, last_call_id}` and closes; a bad request answers `invalid_input` and keeps the connection; 1,000 pipelined calls matched by id; every call gets exactly one `Result`, `cancelled` after `Cancel` and `deadline_exceeded` after `RequestMeta.deadline_ms`; idle close after 5 minutes without a call in flight |
| SC-2 | Light CLI one round trip with a cached token: a packet trace shows one application write and the reads of `HelloOk` and `Result`, over the Unix socket and over TLS (after the handshake) |
| SC-3 | Dependency closure of `agent-memory`: ≤ 25 linked crates; excludes SQLite and other databases, `candle`, `tokio`, `hyper`, `serde_json`, `aws-lc-rs`, OpenSSL; size, per-call and peak-memory budgets met over the Unix socket and `tls://` (§11) |
| SC-4 | Unix socket: a connection from another uid is refused; directory and socket modes checked |
| SC-5 | Single instance: a second `serve` on the same data root exits naming the listeners; a one-shot `agent-memoryd <op>` forwards to the running server |
| SC-6 | Waiting: a server that is starting answers within the 2 s `HelloOk` wait and the call succeeds; a refused connection spools at once; a pin mismatch is refused and never spooled |
| SC-7 | Offline: a missing socket or refused connection spools writes; the light CLI replays them exactly once after the server returns (also when the original call frame had been sent), with its own credential; a symlinked or foreign-owned spool file is rejected |
| SC-8 | Graceful shutdown under load: no acknowledged write lost; leases released; stores checkpointed |
| SC-9 | Model: download with an injected mid-stream failure resumes; a corrupted byte or a size overrun is refused and nothing is installed; a mirror serving other bytes is refused; `--from <file>` installs offline; `download = "manual"` makes no network access (tested in a network namespace); degraded mode with progress until ready; the reference-vector test (min cosine ≥ 0.999 on the S-2 fixture) and the token-id parity test against the Python tokenizer pass; RSS with the model loaded ≤ 350 MB for the whole server |
| SC-10 | Version skew: light CLI of minor N+1 against server N answers `unsupported` for new operations and works for the rest |
| SC-11 | HTTP/JSON API (P3b): ALPN `http/1.1` and `h2` on the TLS port next to `amp/1`; every operation route generated from `OpSpec` (the operation routes equal the catalogue; the only other routes are discovery and the UI's); bearer tokens map to the right role and agent; business errors are 200 with `ok: false`, and transport and auth failures use the status mapping of §4.5 with the JSON envelope; `render` defaults to `none`; SSE streams resume with `Last-Event-ID` and the `after` map without loss; the export download ends with its footer; CORS off by default and exact-origin when configured; the cookie session refuses requests without the CSRF header or from another origin, and refuses writes more than 5 minutes after its login; no token is accepted in a URL |
| SC-12 | TLS: TLS 1.3 only, `ring` provider; no plaintext listener on any address; a `tls://` connection without a token (or device proof) gets nothing but `hello`, `schema` and enrollment; the SPKI pin check happens before any frame and a second pin works during a rotation; the server sends no session tickets and refuses early data |
| SC-13 | Host deployment: from inside a sandbox that denies the host's private directory, the Unix socket and the service admin key are unreachable while the TLS listener works with an injected token |
