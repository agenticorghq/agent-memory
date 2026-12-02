# agent-memory: server and CLI

Status: design (revision of 2026-12-02, rounds 2 and 3, see [REVIEW.md](REVIEW.md#current-decisions)).
This spec owns the two binaries, the transports and their framing, authentication, the server
lifecycle, offline behaviour, the embedding model's packaging, and the process-level budgets. The
operation contract and the full IDL are in [interfaces](agent-memory-interfaces.md).

## 1. Decision

| Topic | Decision |
| --- | --- |
| Binaries | **`agent-memory`**: the light CLI for agents and people (no database, no model, no async runtime). **`agent-memoryd`**: the server (storage, embedding model, background pipeline, admin commands). Mirrors Agentic Org's light `agent-os` and heavy `agentic-org` |
| Local transport | **AMP frame over a Unix domain socket**: a 4-byte length-prefixed protobuf frame. The light CLI needs only blocking `std` I/O and `prost`; one connection per invocation, one round trip per call |
| Host mode | Two sockets: a **host socket** in a directory agents cannot reach (host token required, callers asserted per request) and an optional **agent socket** that accepts session tokens only. Local mode and spool ingestion are off (§4.2) |
| Remote and UI transport | **gRPC** (HTTP/2, `tonic`) over TCP with TLS (mTLS or bearer tokens), or over a Unix socket; gRPC-Web for the v2 UI. Same protobuf service, same handlers (P3b) |
| Async runtime | None in the core or the light CLI. `tokio` exists only in the optional `agent-memory-grpc` edge crate |
| Local principal operations | Require OS user authentication (Touch ID or password via LocalAuthentication on macOS, polkit on Linux, or a different-uid helper); without it they are recorded as `principal_unverified` (§5.2). Standalone local mode does not protect against a hostile agent running as the same user |
| Lifecycle | Explicit `agent-memoryd serve`, or a user service with socket activation (launchd, systemd), or host supervision. The CLI never starts a server (REVIEW F-11 stands) |
| Offline | Only a missing socket or a refused connection counts as offline: writes are spooled durably and ingested when the server returns; reads fail fast with the fix. Once connected, the CLI waits up to 2 s for the server's `HelloOk` (§7) |
| Embedding model | `granite-embedding-97m-multilingual-r2` (Apache-2.0) on `candle`, CPU only, a hard dependency of the server package, pinned by hash (§9) |

## 2. Binaries

| | `agent-memory` (light) | `agent-memoryd` (server) |
| --- | --- | --- |
| Who runs it | Agents (in a shell or through harness hooks), people at a terminal, scripts | A person (`serve`), a service manager, or a host supervisor (Agentic Org's office) |
| Does | Parses the command line from generated tables, sends one call, prints the server-rendered output; writes the offline spool; prints `--help` and the primer from compiled-in text | Owns agent stores, writer lanes, the embedding model, the pipeline and sleep cycles; listens on sockets; authenticates local principals; runs admin commands (`export`, `import`, `backup`, `migrate`, `model`, `token`, `agent`, `maintain`), the extraction `worker`, the `mcp` bridge, `setup` and `service` |
| Never contains | SQLite, the model runtime, `tokio`, `hyper`, `serde_json`, TLS | (no limit beyond the build features) |
| Crates | `agent-memory-cli` (library) + `apps/agent-memory` (`main.rs` ≤ 50 lines) | `agent-memory-server` (+ `agent-memory-grpc` with feature `grpc`) + `apps/agent-memoryd` (`main.rs` ≤ 50 lines); `apps/agent-memory-auth` (macOS authentication helper) |
| Budgets | §11 | §11 |

`agent-memoryd <op>` can also run an operation directly against the stores (one-shot, embedded
engine) for CI, tests, scripts and recovery. It takes `run/serve.lock` exclusively first: when a
server holds the lock, the command is forwarded to that server instead, so each store always has
exactly one writer.

## 3. Process model

```
 agent-memoryd serve
 ├─ listeners: local socket (local mode) | host socket + agent socket (host mode) · gRPC edge (tokio, feature grpc)
 ├─ connection readers (one thread per connection, blocking) ──▶ dispatcher (core, sync)
 ├─ read workers (pool, default = cores)        ── reads on reader connections (snapshot per request)
 ├─ writer pool (min(cores, 8)) running one lane per open agent store ── group commit
 ├─ pipeline workers: encode (embedding, low OS priority), appraise/link/consolidate
 ├─ sleep scheduler · decay sweeps · spool ingester (local mode only) · model loader · store manager (LRU)
 └─ extraction worker (optional, `--worker`): a client of the extraction ops
```

The core (`agent-memory-core`) is synchronous: threads, bounded queues, no async runtime
(AM-ADR-09, amended by AM-ADR-16). The gRPC edge runs a small `tokio` runtime (2 worker threads)
and hands each call to the core's read pool or the agent's writer lane through a bounded channel,
so the async world never holds a database handle.

## 4. Transports

### 4.1 AMP frame over a Unix socket (primary, local)

```
connection := preface frame*
preface    := "AMP" 0x01                     client → server, once (0x01 = frame format 1)
frame      := length:u32 big-endian (1 .. 4 MiB)  ‖  Frame (protobuf, `length` bytes)
```

The `Frame` message and its parts (`Hello`, `HelloOk`, `Call`, `Result`, `Event`, `Cancel`,
`GoAway`) are defined in the full IDL ([interfaces §14.9](agent-memory-interfaces.md#149-frameproto)).

- **One round trip per CLI call.** The light CLI writes the preface, `Hello` and `Call` in one
  `write`, then reads `HelloOk` and `Result`. The server processes frames in order, so the call
  does not wait for `HelloOk`.
- **The light CLI needs no JSON library.** It encodes the request with generated `prost` types (or
  forwards `--input-json` text in `Call.json_request` for the server to parse), asks for
  `render = TEXT` or `JSON`, and prints `Result.rendered` unchanged.
- Multiplexing: calls carry ids; responses may arrive out of order (reads in parallel, writes in
  lane order). At most 64 calls in flight per connection; beyond that the server stops reading the
  socket (back-pressure).
- Streaming: `Subscribe` and `Export` answer with `Event` frames for the call id and end with a
  `Result`.
- `Cancel` is best effort for reads; a committed write is never undone.
- A malformed frame or a length over 4 MiB closes the connection; an undecodable `request` inside a
  valid frame answers `invalid_input` and the connection stays open.
- Local-mode socket: default `$XDG_RUNTIME_DIR/agent-memory/agent-memoryd.sock` (Linux) or
  `$TMPDIR/agent-memory/agent-memoryd.sock` (macOS); directory `0700`, socket `0600`.

### 4.2 Host mode: host socket and agent socket

`agent-memoryd serve --host-mode --host-socket <private dir>/host.sock [--agent-socket <path>]`:

| Socket | Accepts | Where |
| --- | --- | --- |
| Host socket | The host only: peer uid check **and** the host token (`Hello.host_token`), read from `<private dir>/host.token` (`0600`), written by the server at start | A directory the host keeps out of every agent's reach (`0700`, outside every agent sandbox) |
| Agent socket (optional) | Session tokens only (`Hello.session_token`, minted by the host with `session bind`); a connection without a valid token is closed after `Hello` | A path the host chooses to expose to agents |

In host mode the server **disables local mode** (no caller is ever derived from the peer uid alone)
and **does not ingest the spool**: the host owns buffering.

**Sandbox requirement.** Host mode is only as strong as the host's sandbox: agents must not be able
to read the host token or connect to the host socket (a macOS sandbox profile, Linux namespaces or
Landlock, or a different uid). Agentic Org runs managed agents in its sandbox with the office's
private runtime directory denied; it does not expose an agent socket by default, because its agents
use `agent-os memory` through the office. Without such a sandbox, host mode gives no more isolation
than local mode.

### 4.3 gRPC (remote clients and the v2 UI, P3b)

- Service `agentmemory.v1.AgentMemory` ([interfaces §14](agent-memory-interfaces.md#14-full-idl-agentmemoryv1)),
  every operation a unary method, `Subscribe` and `Export` server-streaming.
- Listeners: `grpc+tls://<addr>:<port>` (rustls, TLS 1.3 only) and `grpc+unix://<path>` (peer uid
  plus a token). No plaintext TCP listener exists, loopback included.
- Business errors travel in the response envelope (`error`), exactly as on the frame transport;
  gRPC status codes are used only for transport and authentication failures (`UNAUTHENTICATED`,
  `PERMISSION_DENIED`, `RESOURCE_EXHAUSTED`, `UNAVAILABLE`, `DEADLINE_EXCEEDED`).
- gRPC-Web (`tonic-web`) on the TLS listener for browsers, with an origin allow-list.

### 4.4 MCP bridge

`agent-memoryd mcp` is an MCP stdio server for MCP-capable harnesses. It opens no store and loads
no model: it is an AMP frame client of the running server, in local mode, using the agent id
configured for that harness (§5.3). Tools: one per agent verb (`memory_remember`, `memory_recall`,
`memory_about`, `memory_reflect`, `memory_forget`, `memory_check`); descriptions ≤ 300 characters
each; tool definitions ≤ 1,500 tokens in total. The `context` block is resource `memory://context`.

### 4.5 Rust library

`agent_memory_core::Engine` is offered for Rust programs that accept the dependency footprint
(SQLite, model runtime); it is what `agent-memoryd` composes. Hosts are not expected to link it.

### 4.6 Why a frame and not gRPC for the light CLI

| Criterion | AMP frame over UDS | gRPC client (`tonic`) over UDS |
| --- | --- | --- |
| Runtime | Blocking `std` I/O | `tokio` runtime + `hyper` + `h2` + `tower` |
| Connection setup | Preface (4 bytes) pipelined with the call | HTTP/2 preface and SETTINGS exchange before the first call |
| Dependency closure | `prost`, `bytes`, `libc`: ≤ 25 crates | ~100+ crates (to be measured) |
| Binary size (stripped) | ≤ 3 MB budget | several MB more (to be measured) |
| Same contract | Yes: same messages, same method names, same handlers | Yes |

Spike **S-1** (P0) measures both clients on reference hardware (binary size, crate count, exec to
exit p50/p95 for `hello` and `remember`). Decision rule: the light CLI uses the frame unless a
gRPC client meets the same budgets (§11).

## 5. Authentication and caller binding

Trust comes from the transport, never from request text (AM-ADR-05).

### 5.1 By connection

| Connection | Authenticated by | Caller and agent | Trust |
| --- | --- | --- | --- |
| Local socket (local mode) | Peer uid equals the server's uid (`SO_PEERCRED` / `getpeereid`) | `local:<os user>`; the agent id configured for the harness (§5.3) | `agent`; principal operations need OS user authentication (§5.2) |
| Host socket (host mode) | Peer uid + host token | `caller` asserted in each request (`RequestMeta.caller`), including the agent | As asserted; the engine still enforces the trust rules |
| Agent socket (host mode) | Peer uid allowed + session token | The token's bound agent and principal | The token's trust (at most `agent` for agent sessions) |
| gRPC TLS + mTLS | Client certificate | Principal mapped from the certificate's SAN by configuration | Mapped |
| gRPC TLS + bearer | `authorization: Bearer amt_…` looked up by blake3 hash in `access_tokens` | The token's principal, agent binding and scopes | The token's trust |
| MCP bridge | It is a local-mode client | Local mode | `agent` |

### 5.2 Local principal authentication

A same-user agent can fake a terminal (`script`, `expect`, a Python `pty`), so a terminal prompt
proves nothing. In local mode, **principal operations** (`rule add|retract|confirm|apply`,
`identity add|approve|reject|revert` for the `value` and `purpose` facets, `forget --agent-wide` and
`--person`, `entity merge` of people, `epoch bump`, and any `--agent` override) are authenticated by
the operating system before they run:

| Platform | Mechanism |
| --- | --- |
| macOS | `agent-memory-auth`, a small helper shipped with the server, calls LocalAuthentication (`deviceOwnerAuthentication`: Touch ID or the login password in a system dialog that names the operation) |
| Linux | polkit: `pkcheck --action-id dev.agent-memory.principal --process <client pid> --allow-user-interaction`, with the action set to `auth_self` (the user's password through the session's polkit agent) |
| Either | A configured helper that runs under a different uid and authenticates the person itself |

The server runs the check (the light CLI only waits, up to 60 s). When no mechanism is available
(headless machines, containers), the operation is recorded as **`principal_unverified`**:

- unverified rules are delivered to agents as rules and labelled `unverified`; they never outrank a
  verified principal rule (a contradiction is resolved in favour of the verified one);
- unverified approvals and `identity add` never satisfy an identity gate (candidates stay
  candidates);
- `explain` and audits flag every unverified item;
- an `--agent` override is refused (`forbidden`).

Plainly: **standalone local mode does not protect against a hostile agent running as the same OS
user.** Such an agent can read the store files, edit the configuration and environment, or stop the
server. Local trust labels and OS authentication protect against accidents and against
content-borne injection; isolation between agents and against hostile agents needs host mode with a
sandbox (§4.2).

### 5.3 Agent identity in local mode

There is no shared default agent id (two harnesses must never share a store by accident). The light
CLI and the MCP bridge use only the **configured** agent id, from, in order:

1. `AGENT_MEMORY_AGENT` set in the harness's own configuration (for example the `env` block of
   Claude Code settings or the Codex configuration);
2. a harness mapping in `config.toml` (`[client.harness]`: an environment marker of the harness →
   an agent id), written by `agent-memoryd setup --harness <name> --agent <id>`;
3. otherwise the call fails closed (`invalid_input`, field `agent`) with the fix:
   `agent-memoryd setup --harness <name> --agent local:<name>` or `export AGENT_MEMORY_AGENT=local:<name>`.

`--agent <id>` on the command line is an override for people and requires principal authentication
(§5.2). This prevents accidental cross-agent use; it is not a barrier against a hostile same-user
process (§5.2).

### 5.4 Session tokens

`session bind` (host only, P3b) binds an agent id, a principal, a trust and a time to live (≤ 24 h)
and returns `amst_<base64url 32 bytes>`; the host can inject `AGENT_MEMORY_TOKEN` and
`AGENT_MEMORY_SOCKET` (the agent socket) into an agent's environment so the agent can use the light
CLI directly. Tokens are stored hashed, revocable, and never logged. A caller that names an agent
it is not bound to gets `not_found`, indistinguishable from a missing agent.

## 6. Server lifecycle

### 6.1 Ways to run

| Mode | Started by | Stops | Use |
| --- | --- | --- | --- |
| Foreground | `agent-memoryd serve` | SIGTERM, Ctrl-C | Development, containers (`serve` as the entrypoint) |
| User service with socket activation | launchd (macOS) or systemd `--user` (Linux) on the first connection to the socket | Idle exit after it drained (§6.3); the service manager restarts it on the next connection | Standalone single user: zero setup after `service install` |
| Host-supervised | The host spawns `agent-memoryd serve --host-mode --host-socket <private dir>/host.sock` and restarts it with backoff | The host | Agentic Org office ([interfaces §12](agent-memory-interfaces.md#12-agentic-org-integration)) |

`agent-memoryd service install` writes, without root:

- macOS: `~/Library/LaunchAgents/dev.agent-memory.agent-memoryd.plist` with a `Sockets` entry
  (`SockPathName` = the default socket, `SockPathMode` 0600), `ProcessType = Background`; the server
  takes the listening socket with `launch_activate_socket("Listeners")` (in `agent-memory-platform`).
- Linux: `~/.config/systemd/user/agent-memoryd.socket` (`ListenStream=%t/agent-memory/agent-memoryd.sock`,
  `SocketMode=0600`, `DirectoryMode=0700`) and `agent-memoryd.service` (`ExecStart=agent-memoryd serve
  --listen systemd`, `Restart=on-failure`, `Nice=5`); the server reads `LISTEN_FDS`/`LISTEN_PID`.
- It prints what it wrote; `service uninstall` and `service status` complete the set.

Without a service manager (containers, minimal VMs): foreground `serve` or a host supervisor.

**No auto-spawn.** The light CLI never starts the server, in the background or otherwise (REVIEW
F-11: detached processes escape supervision, race each other and inherit the wrong environment).
Socket activation gives the same convenience with the operating system as the supervisor.

### 6.2 Start, readiness, single instance

1. Take `run/serve.lock` (`flock`); if held, exit 1 with `already serving at <socket>`.
2. Open and migrate `registry.db`; bind listeners; answer `hello` at once (target ≤ 150 ms from
   exec). Agent stores open lazily on first use and migrate then (storage §13).
3. Verify and load the embedding model in a background thread; until loaded, recall degrades to
   lexical + graph after waiting at most `vector_wait_ms` (default 1,000) and reports
   `meta.degraded: ["vector_loading"]`.
4. In local mode, ingest the offline spool (§7); resume leased pipeline jobs whose leases expired.

### 6.3 Idle behaviour and shutdown

- **Model unload**: after 15 minutes without embedding work the weights are unmapped; the next
  embedding reloads them (target ≤ 1 s).
- **Idle exit** (socket-activated mode only): after 30 minutes with no connection, no queued
  writes, an empty pipeline and no sleep work due in the next 10 minutes, the server runs one last
  time-boxed sleep slice, checkpoints and exits 0. The next connection waits for the restart (§7).
  Foreground and host-supervised servers do not idle-exit.
- **Graceful shutdown** (SIGTERM): send `GoAway`, stop accepting, finish in-flight calls (writes
  first) within 5 s, release job leases, `wal_checkpoint(TRUNCATE)` every open store, exit. A second
  SIGTERM exits at once; committed transactions are durable.
- **Crash**: the service manager or host restarts the server; acknowledged writes are durable;
  leased jobs are reclaimed when their leases expire; spooled writes are ingested (local mode).

### 6.4 Versions and upgrades

- `hello` negotiates the protocol major; the server supports the previous major for at least six
  months after a new one ships. A light CLI that calls an operation the server does not know gets
  `unsupported` with an upgrade hint.
- A server upgrade migrates the registry at start and each agent store lazily (storage §13). A new
  default embedding model re-embeds lazily (§9.4).

## 7. Offline behaviour

| Situation | Behaviour |
| --- | --- |
| Socket missing, or connection refused | Offline at once (no wait) |
| Connected (including a socket-activated server that is starting) | The CLI waits up to **2 s** for `HelloOk`, then for the `Result` within the call's deadline. Socket activation starts the server within ~150 ms, so the first call after an idle exit succeeds |
| Connected but no `HelloOk` within 2 s | Offline. The call frame may already have been sent: a spooled write carries the same idempotency key, so the server applies it at most once |

Offline handling:

| Operation | Behaviour |
| --- | --- |
| `remember`, `reflect` (lesson or feedback), `forget` (own refs) | **Spooled**: written durably to the spool and answered `ok spooled sp-<ulid>`, `meta.status = "spooled"`, `meta.warnings = ["server_offline"]`, exit 0 |
| Reads (`recall`, `about`, `relations`, `context`, `check`, `list`, `get`) | `unavailable`, exit 1, hint: `start it: agent-memoryd serve  (or once: agent-memoryd service install)` |
| Everything else | `unavailable`, exit 1, same hint |

Spool:

- Location: `<state dir>/agent-memory/spool/{tmp,new,rejected}/` (`$XDG_STATE_HOME` or
  `~/Library/Application Support/agent-memory/spool`), directories `0700`, files `0600`.
- Record: `<ulid>.amp` holding a `SpooledCall` protobuf (spool format version, created time, client
  version, the configured agent id and session, the working directory's git root for the workspace
  seed, the method, the encoded request, and the ulid as idempotency key). Written to `tmp/`,
  fsynced, renamed into `new/`, directory fsynced (maildir discipline, as in Agentic Org's
  `agent-os` spool). Spool ids use the prefix `sp-`, distinct from source refs (`s-`).
- Limits: each record ≤ 256 KiB; ≤ 1,000 records and ≤ 64 MiB in total. When full, writes answer
  `unavailable` ("memory server offline and spool full").
- Ingestion (local mode only): at server start and every 10 s, the server takes each `new/` file
  (regular file, not a symlink, owned by the server's uid, mode `0600`, opened with `O_NOFOLLOW`),
  runs it as a local-mode call with the recorded agent (trust `agent`), records the outcome under
  its idempotency key, and deletes it after commit. Invalid records move to `rejected/` with a reason
  and are deleted after 7 days. A record is applied at most once.
- Host mode never ingests the spool.

## 8. Zero-setup story (standalone)

1. Install the release package (both binaries and the model data, which the package requires):
   Homebrew, a `.deb`/`.rpm`, or a tarball.
2. Once per harness: `agent-memoryd setup --harness claude-code --agent local:claude-code` (and the
   same for Codex or others). It creates the store, installs the user service with socket
   activation, writes the harness mapping, optionally installs the capture hooks
   ([interfaces §8.12](agent-memory-interfaces.md#812-capture)), and prints the primer and the line
   to add to the agent's instructions. Homebrew users can use `brew services start` for the service.
3. Agents run `agent-memory remember "..."`: the first connection starts the server through socket
   activation; the agent's store is created on first write.

Before step 2, calls fail closed with the exact setup command (no agent id) or spool (server not
running); nothing is lost.

## 9. Embedding model

A local embedding model is required and part of the default server build (owner decision, REVIEW
Q5). Lexical + graph retrieval remains only as a degraded fallback for a broken install or while
the model loads, never as a shipped configuration.

### 9.1 Choice

| Candidate | Licence | Params / dims | Languages | Reported MTEB multilingual retrieval | Decision |
| --- | --- | --- | --- | --- | --- |
| **`ibm-granite/granite-embedding-97m-multilingual-r2`** (2026) | Apache-2.0 | 97M / 384, CLS pooling, ModernBERT, 180k-token multilingual vocabulary, context up to 32k (we truncate at 512) | Pretrained on 200+ languages; retrieval tuned for 52 languages and code | 60.3 (vendor-reported) | **Default** |
| `intfloat/multilingual-e5-small` | MIT | 118M / 384, XLM-R, needs `query:`/`passage:` prefixes, 512 tokens | ~100 | 50.9 (as reported by IBM) | First fallback (spike S-2) |
| `ibm-granite/granite-embedding-311m-multilingual-r2` | Apache-2.0 | 311M / 768 (Matryoshka to 384) | as above | 65.2 (vendor-reported) | Optional "quality" model, not default (3× compute) |
| `google/embeddinggemma-300m` | Gemma Terms of Use (use restrictions incorporated by reference) | 308M / 768 | 100+ | 62.5 (vendor-reported) | Not bundled: licence is not OSI-approved and binds downstream use |
| `ibm-granite/granite-embedding-small-english-r2` | Apache-2.0 | 47M / 384 | English | n/a | Option for English-only installs |
| `BAAI/bge-small-en-v1.5` (earlier default) | MIT | 33M / 384 | English | n/a | Superseded: English only |

Why the default: permissive licence compatible with this repository's Apache-2.0; multilingual
(people's messages and documents are not all English) and code-aware; 384 dimensions keep vectors
small (1.5 KB f32, 48 B binary); small enough for CPU (97M parameters, most of them in the token
embedding table, which is looked up, not multiplied). The quality numbers are the vendor's; our own
retrieval suite (S3) decides.

Sources for the figures above (checked 2026-12-02): the model card of
[granite-embedding-97m-multilingual-r2](https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2)
and IBM's [release note](https://huggingface.co/blog/ibm-granite/granite-embedding-multilingual-r2)
(parameters, dimensions, pooling, vocabulary, languages, licence, the retrieval comparison table);
the [EmbeddingGemma model card](https://huggingface.co/google/embeddinggemma-300m) (Gemma Terms of
Use); the multilingual E5 technical report (arXiv:2402.05672). Vendor scores are not reproduced by
us until S3 runs.

### 9.2 Runtime

- **`candle`** (pure Rust; `candle-transformers` includes ModernBERT and XLM-R): no build-time or
  runtime downloads, CPU SIMD through `gemm`, optional Accelerate on macOS.
- Tokenizer: the `tokenizers` crate with default features off (no HTTP, no `onig`; `fancy-regex`
  for pre-tokenization). This is the one documented exception to the "no `regex`" rule, confined to
  `agent-memory-embed` ([implementation plan §3](agent-memory-implementation-plan.md#3-engineering-rules-adopted-from-the-host-repository)).
- Weights are memory-mapped from safetensors, which needs `unsafe` at the call site: a documented
  `unsafe` exception, confined to one module of `agent-memory-embed`. It maps only the verified
  copies in the model cache (files `0400` in a `0500` directory, hash checked before mapping), so
  the mapped file never changes underneath. The token embedding table stays f16 and is touched row
  by row; encoder layers run in f32. Inputs are truncated at 512 tokens (gists are ≤ 2,000 bytes;
  details are not embedded in v1).
- Embedding threads run at low OS priority; foreground query embeddings preempt background batches
  (batches of ≤ 32).
- Rejected as default: ONNX Runtime (`ort`): a native library that must be vendored or built, and
  whose default build downloads binaries (REVIEW F-20). `tract` (pure Rust ONNX) is the fallback
  runtime if `candle`'s ModernBERT path fails spike S-2.

Spike **S-2** (P0) gates the choice: embeddings match committed reference vectors (cosine ≥ 0.999 on
100 fixture sentences, produced once offline with the reference implementation); query embedding
p50 ≤ 15 ms and p95 ≤ 40 ms for ≤ 64 tokens with 4 threads; background throughput ≥ 50 memories/s
on one thread; loaded RSS ≤ 350 MB. Fallback order if a gate fails: `multilingual-e5-small` on
`candle`; the same granite model through `tract` with int8 weights; the English-only small model for
English-only installs. The result is recorded in REVIEW.

### 9.3 Shipping: a hard dependency, pinned by hash

- Release archives carry, and OS packages depend on (as a required dependency, never optional),
  `share/agent-memory/models/granite-embedding-97m-multilingual-r2/{model.safetensors,
  tokenizer.json, config.json, LICENSE, NOTICE, MANIFEST.toml}` (about 200 MB). There is no
  model-less server package; the lean build is for tests and embedding only, never distributed as
  the server. The weights are not compiled into the binary. (Accepting ~200 MB is open question
  OQ-1 in REVIEW.)
- `agent-memoryd` embeds the manifest as constants: file names, sizes, blake3 hashes, dimensions,
  pooling, maximum tokens, licence id, upstream revision.
- At start the server locates the files (config `embedding.model_dir` > `AGENT_MEMORY_MODELS` >
  `<exe>/../share/agent-memory/models` > the data root's model cache), verifies sizes and hashes in
  a background thread, and copies them once into `<data root>/models/<blake3>/` (read-only), so an
  upgrade never removes weights an active embedding space still needs.
- Missing or mismatched files mean a broken install: the server runs degraded (lexical + graph),
  `status` says why and how to repair it, and responses carry `meta.degraded: ["vector"]`.
- `cargo install` users: `agent-memoryd model install <archive>` (verified against the embedded
  manifest) or `agent-memoryd model install --fetch` (explicit, user-initiated download from the
  pinned URL in the manifest, verified by hash). Nothing is downloaded at build time or on first
  use; no external service is contacted at runtime.
- `NOTICE` and the model licence are installed with the package and listed by `agent-memoryd model
  list`.

### 9.4 Model upgrades and re-embedding

1. A release with a different default model (or `model use <name>`) creates a `building` embedding
   space in each agent store, lazily when the store is opened.
2. `reembed` jobs fill it in sleep cycles (batches of 64, at most 25 % of one core) while recall
   keeps using the active space; new memories get vectors in both spaces while both models are
   loaded.
3. At 100 % coverage one transaction makes the new space `active` and the old one `retiring`; old
   vectors are dropped by `purge`. Vectors of different spaces are never compared.
4. `model gc` removes cached weights that no store references.

## 10. Environment (light CLI)

| Variable | Meaning |
| --- | --- |
| `AGENT_MEMORY_AGENT` | The agent id in local mode, set in the harness's configuration (§5.3) |
| `AGENT_MEMORY_SESSION`, `AGENT_MEMORY_PARENT_SESSION`, `AGENT_MEMORY_SUBAGENT` | Session id, the parent session of a sub-agent, and the sub-agent's label |
| `AGENT_MEMORY_TRAJECTORY` | The current task or attempt (outcomes; staging from P2) |
| `AGENT_MEMORY_MODEL` | Label of the model running the agent; informational in local mode. Only a host-asserted model label is used for self-report calibration ([model §4.3](agent-memory-model.md#43-calibrating-self-report)) |
| `AGENT_MEMORY_SOCKET`, `AGENT_MEMORY_TOKEN` | Server socket; session token from a host |
| `AGENT_MEMORY_FORMAT` | `text` (default for agents) or `json` |

Server configuration (TOML) is in [architecture §12](agent-memory-architecture.md#12-configuration).

## 11. Budgets

Targets measured on reference hardware ([architecture §8](agent-memory-architecture.md#8-performance-budgets));
a missed budget blocks the phase exit or is re-budgeted by the owner in writing.

| Item | Budget |
| --- | --- |
| `agent-memory` stripped size | ≤ 3 MB (target 2 MB) |
| `agent-memory` dependency closure | ≤ 25 crates; none of SQLite, `candle`, `tokio`, `hyper`, `serde_json`, TLS (a closure test enforces it) |
| `agent-memory` overhead per call (exec to exit, excluding server time) | p50 ≤ 3 ms, p95 ≤ 6 ms; RSS ≤ 10 MB |
| Spooled write | p95 ≤ 5 ms (Linux), ≤ 15 ms (macOS), including two fsyncs |
| `agent-memoryd` default build | ≤ 45 MB stripped, excluding model data; feature `grpc` adds ≤ 8 MB |
| Server start to accepting calls | ≤ 150 ms (no migration) |
| Model verify and load (background) | ≤ 2 s |
| Server RSS | idle ≤ 80 MB without the model, plus caches of open stores (storage §11); model loaded ≤ 350 MB |
| `remember` end to end (CLI → durable ack) | p95 ≤ 10 ms on Linux NVMe (`synchronous = FULL`); ≤ 20 ms on macOS (`F_FULLFSYNC`) |
| Other operations end to end | Server budget ([architecture §8](agent-memory-architecture.md#8-performance-budgets)) + 6 ms |

## 12. Acceptance tests

| Id | Test |
| --- | --- |
| SC-1 | Frame codec: preface, max length, malformed frame closes, bad request answers `invalid_input` and keeps the connection; 1,000 pipelined calls matched by id |
| SC-2 | Light CLI one round trip: a packet trace shows one write and the reads of `HelloOk` and `Result` |
| SC-3 | Dependency closure of `agent-memory` excludes SQLite, `candle`, `tokio`, `hyper`, `serde_json`; size and per-call budgets met (§11) |
| SC-4 | Peer uid: a connection from another uid is refused; directory and socket modes checked; `caller` accepted only on the host socket with the host token |
| SC-5 | Single instance: a second `serve` on the same data root exits with the socket path; a one-shot `agent-memoryd <op>` forwards to the running server |
| SC-6 | Socket activation on macOS and Linux: after an idle exit, the next `recall` connects, waits for `HelloOk` (≤ 2 s) and succeeds; `remember` is acknowledged, not spooled; idle exit only after the pipeline drained |
| SC-7 | Offline: a missing socket or refused connection spools writes, which are ingested exactly once after start (also when the original call frame had been sent); reads fail with the hint; a symlinked or foreign-owned spool file is rejected |
| SC-8 | Graceful shutdown under load: no acknowledged write lost; leases released; stores checkpointed |
| SC-9 | Model: missing or corrupted files → degraded mode with the reason; manifest mismatch refused; `--fetch` only on explicit request; no network access during `serve` (tested in a network namespace) |
| SC-10 | Version skew: light CLI of minor N+1 against server N answers `unsupported` for new operations and works for the rest |
| SC-11 | gRPC (P3b): TLS only; bearer and mTLS map to the right principal and agent; business errors in the envelope; gRPC-Web origin allow-list |
| SC-12 | Local principal authentication: a principal operation driven through a pty without OS authentication is recorded `principal_unverified` (never verified); an unverified rule loses to a verified one; `--agent` override without authentication is refused; no agent id configured → fail closed with the setup command |
| SC-13 | Host mode: a token-less connection on the agent socket is closed; no peer-uid-only caller is accepted anywhere; the spool is not ingested; the host token file is `0600` in a `0700` directory |
