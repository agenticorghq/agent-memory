# agent-memory: wire protocol (AMP)

Status: design, 2026-12-02 (round 6: the gaps of §12 are folded into the IDL and the specs; round 18, 2026-12-08: access by credential only, §7.6; round 19: connection limits and the `Hello` deadline, the Unix proof label, no grant for admin keys). This document describes the **Agent Memory Protocol (AMP)** byte by
byte and flow by flow, with diagrams. It adds no new operations. The normative sources are:

- [interfaces §14.9](agent-memory-interfaces.md#149-frameproto) for the `Frame` messages;
- [server and CLI §4](agent-memory-server-and-cli.md#4-transports) for listeners, framing and TLS;
- [access §6](agent-memory-access.md#6-credentials) for credentials.

The points this document found open in those specs are listed in [§12](#12-gaps-settled-here-folded-into-the-idl-in-round-6); round 6
folded them into the IDL and the specs, so this document and the specs agree.

Diagrams are [Mermaid](https://mermaid.js.org/). The packet (byte-layout) diagrams use
`packet-beta`, available since Mermaid 11. Every packet diagram is followed by a table with the
same content, for viewers that cannot render it.

## 1. Three ways in

```mermaid
flowchart LR
  subgraph clients["Clients"]
    cli["agent-memory<br/>(light CLI, one process per call)"]
    host["Host adapter<br/>(Agentic Org, Rust crate)"]
    ui["Browser UI, scripts, curl,<br/>non-Rust clients, hosts<br/>that prefer HTTP"]
    mcp["MCP harness"]
  end
  subgraph server["agent-memoryd"]
    uds["Unix socket<br/>AMP frame"]
    tls["TLS 1.3 port<br/>ALPN amp/1: AMP frame<br/>ALPN http/1.1 or h2: HTTP/JSON"]
    disp["Dispatcher<br/>(one contract: agentmemory.v1)"]
  end
  cli -- "same machine, same OS user" --> uds
  cli -- "sandboxed or remote agent<br/>(token required)" --> tls
  host -- "host's private socket" --> uds
  host -- "or TLS" --> tls
  ui -- "POST /v1/operation + SSE" --> tls
  mcp -- "agent-memoryd mcp (stdio)<br/>bridges to the AMP frame" --> uds
  uds --> disp
  tls --> disp
```

| Door | Who | Encoding | Auth |
| --- | --- | --- | --- |
| **AMP frame over the Unix socket** | Light CLI on the same machine, host adapters | Length-prefixed protobuf frames (§3) | Token or key proof in `Hello`; the peer uid only keeps other OS users out (hygiene, never an access right) |
| **AMP frame over TLS 1.3** (`tls://`, ALPN `amp/1`) | Sandboxed or remote agents, hosts that prefer TCP | Same frames, inside TLS | Token or device proof in `Hello`, required on every connection |
| **HTTP/JSON over TLS** (ALPN `http/1.1` or `h2`) | Browser UI, scripts and `curl`, clients in languages other than Rust, any host that prefers HTTP | `POST /v1/<operation>` with the AMP-JSON request; SSE for event streams | `Authorization: Bearer amt_…`; the browser UI's same-origin cookie session |

The HTTP/JSON door replaced gRPC (owner decision, 2026-12-02, AM-ADR-49); it is specified in
[server and CLI §4.5](agent-memory-server-and-cli.md#45-httpjson-api-p3b) and, for tokens and
browser sessions, [access §6.9](agent-memory-access.md#69-http-clients-and-browser-sessions). It
carries the same `XRequest` and `XResponse` messages in AMP-JSON
([interfaces §3](agent-memory-interfaces.md#3-envelope-and-amp-json)), so one protobuf contract
serves every door and no RPC framework is needed. A host may choose either door, with the same
tokens; Agentic Org's adapter, a Rust crate, stays on the AMP frame. The rest of this document is
about the AMP frame.

## 2. Packaging: what is inside what

A light CLI call, from the outside in:

```mermaid
flowchart TB
  subgraph tcp["TCP connection (or Unix socket)"]
    subgraph tls["TLS 1.3 record layer (TCP only) - ALPN amp/1, server key pinned"]
      pre["Preface: 'AMP' 0x01 (4 bytes, once per connection)"]
      subgraph fr["Frame on the wire: length u32 BE + protobuf bytes"]
        subgraph frame["Frame { id, body }"]
          subgraph call["body = Call { method, request }"]
            subgraph req["request = XRequest (encoded protobuf)"]
              meta["meta = RequestMeta<br/>idempotency_key, render, agent, session, deadline_ms ..."]
              input["input = XInput<br/>e.g. RememberInput { text, kind, about ... }"]
            end
          end
        end
      end
    end
  end
```

And the answer:

```mermaid
flowchart TB
  subgraph frame["Frame { id = the call's id }"]
    subgraph result["body = Result"]
      resp["response = XResponse (encoded)<br/>meta: ResponseMeta, error: Error, data: XOutput<br/>(omitted when only 'rendered' was asked for)"]
      rendered["rendered = text or AMP-JSON<br/>(what the light CLI prints, unchanged)"]
      exit["exit = ExitClass (CLI exit code 0, 1 or 2)"]
      code["code = ErrorCode (absent on success)"]
    end
  end
```

| Layer | Defined in | Notes |
| --- | --- | --- |
| TCP + TLS 1.3 | [server and CLI §4.3](agent-memory-server-and-cli.md#43-tls) | `rustls` + `ring`, ALPN `amp/1`, server key pinned by SPKI SHA-256, no resumption or 0-RTT |
| Preface | §3.1 | Once, client to server |
| Frame | §3.2, §4 | `length` (u32, big-endian) then `Frame` protobuf |
| `Frame.body` | [interfaces §14.9](agent-memory-interfaces.md#149-frameproto) | One of 8 kinds (§4) |
| `Call.request` / `Result.response` | [interfaces §2.2](agent-memory-interfaces.md#22-conventions) | `XRequest { meta, input }`, `XResponse { meta, error, data }`, generated for every operation |
| `XInput` / `XOutput` | [interfaces §14.3 to §14.6](agent-memory-interfaces.md#14-full-idl-agentmemoryv1) | Hand-written per operation |

## 3. Bytes on the wire

### 3.1 Connection preface

The client sends the preface once, before its first frame. The server sends none.

```mermaid
packet-beta
title Connection preface (4 bytes, client to server, once)
0-7: "0x41 'A'"
8-15: "0x4D 'M'"
16-23: "0x50 'P'"
24-31: "0x01 format"
```

| Offset | Size | Value | Meaning |
| ---: | ---: | --- | --- |
| 0 | 3 | `41 4D 50` | ASCII `AMP` |
| 3 | 1 | `01` | Frame format 1. A new format number is a new framing, not a new protocol version (§9) |

Wrong magic, or no preface within 2 s: the server closes without a word (this is not an AMP
client). Right magic with another format byte: the server sends one format-1
`GoAway{reason: "format_unsupported: 1"}` naming the formats it supports, then closes (§10).

### 3.2 Frame

Every frame, in both directions, is a 4-byte length followed by that many bytes of a `Frame`
protobuf message.

```mermaid
packet-beta
title Frame (both directions)
0-31: "length: u32 big-endian, 1 to 4,194,304"
32-63: "Frame protobuf, length bytes (variable)"
64-95: "... continues to length bytes ..."
```

| Offset | Size | Field | Rule |
| ---: | ---: | --- | --- |
| 0 | 4 | `length` | Unsigned, big-endian (network order). `0` or more than 4 MiB (4,194,304) is a protocol error: `GoAway`, then close |
| 4 | `length` | `Frame` | Protobuf (proto3). A frame that does not decode is a protocol error (`GoAway`, then close); a valid frame whose `Call.request` does not decode answers `invalid_input` and the connection stays open |

There is no checksum (TCP and TLS cover integrity) and no padding. Frames are read whole: a reader
allocates at most `length` bytes after checking the 4 MiB cap.

### 3.3 Protobuf in one minute

Each protobuf field is a **key** followed by a value. The key is a varint: `(field_number << 3) |
wire_type`. For field numbers 1 to 15, it fits in one byte.

```mermaid
packet-beta
title Protobuf field key (one byte for fields 1 to 15, most significant bit first)
0-0: "more"
1-4: "field number"
5-7: "wire type"
```

| Wire type | Name | Used for | Value encoding |
| ---: | --- | --- | --- |
| 0 | VARINT | `uint32`, `uint64`, `bool`, enums | 7 bits per byte, least significant group first, high bit = "more bytes follow" |
| 2 | LEN | `string`, `bytes`, nested messages, packed repeated numbers | varint length, then the bytes |
| 5 | I32 | `float` (for example `intensity`) | 4 bytes, little-endian |

Keys used by `Frame` (field 1 `id`, fields 2 to 9 the body kinds):

| Byte | Field | Wire type | Meaning |
| --- | ---: | ---: | --- |
| `08` | 1 | 0 | `id` (varint). Absent when 0 (proto3 default), as in `Hello` and `HelloOk` |
| `12` | 2 | 2 | `hello` |
| `1A` | 3 | 2 | `hello_ok` |
| `22` | 4 | 2 | `call` |
| `2A` | 5 | 2 | `result` |
| `32` | 6 | 2 | `event` |
| `3A` | 7 | 2 | `cancel` |
| `42` | 8 | 2 | `go_away` |
| `4A` | 9 | 2 | `auth` |

## 4. Frame kinds

```mermaid
classDiagram
  direction LR
  class Frame {
    uint64 id, 0 = connection, calls from 1 up
    oneof body, fields 2 to 9
  }
  class Hello {
    HelloInput input
    oneof auth: access_token, key
    field 4 reserved
  }
  class HelloOk {
    HelloOutput output
    bytes challenge, optional
    Grant grant, optional
    Error error, optional
  }
  class Auth {
    KeyProof key
  }
  class Call {
    string method
    bytes request
    string json_request
    field 4 reserved
  }
  class Result {
    bytes response
    bytes rendered
    ExitClass exit
    ErrorCode code
  }
  class Event {
    bytes item
  }
  class Cancel
  class GoAway {
    string reason
    uint64 last_call_id
  }
  Frame --> Hello : 2
  Frame --> HelloOk : 3
  Frame --> Call : 4
  Frame --> Result : 5
  Frame --> Event : 6
  Frame --> Cancel : 7
  Frame --> GoAway : 8
  Frame --> Auth : 9
```

| Body | Field | Direction | `id` | Meaning |
| --- | ---: | --- | --- | --- |
| `Hello` | 2 | client → server | 0 | First frame after the preface, exactly once. Client name, supported protocol majors, and one credential: an access token or a `KeyProof` (field 4, the round-8 admin presence request, is reserved since round 18) |
| `HelloOk` | 3 | server → client | 0 | Server name, the negotiated protocol version, role, capabilities, server id, agent id. Optionally a `challenge` (Unix socket key proof), a `grant` (a new device access token; never for an admin key's proof, whose token stays bound to this connection, round 19) or an `error` (any connection-level refusal: `unauthenticated`, `version_unsupported`) |
| `Auth` | 9 | client → server | 0 | Answers `HelloOk.challenge` with a `KeyProof` (Unix socket only) |
| `Call` | 4 | client → server | ≥ 1, strictly increasing per connection ([G3](#12-gaps-settled-here-folded-into-the-idl-in-round-6)): a reused or lower id is a protocol error | One operation: `method` (`agentmemory.v1.AgentMemory/Recall`) and the encoded `XRequest`, or `json_request` (AMP-JSON text, for `--input-json` and the host adapter) |
| `Result` | 5 | server → client | the call's id | **Exactly one per call**: the encoded `XResponse` and/or the `rendered` output, the exit class and the error code |
| `Event` | 6 | server → client | the call's id | Streaming calls only (`Subscribe`, `AgentExport`): one encoded `MemoryEvent` or `ExportChunk`. The stream ends with the call's `Result` |
| `Cancel` | 7 | client → server | the call's id | Best effort. Stops reads and streams; the call still ends with its `Result` (`cancelled`, or the finished result if it won the race). A committed write is never undone |
| `GoAway` | 8 | server → client | 0 | The server is closing the connection: `shutdown`, `idle`, `hello_timeout` (no `Hello` within 10 s of accept, round 19), `protocol_error: …` or `format_unsupported: …` (`reason`, one line). `last_call_id` is the highest call id the server accepted: calls above it were not processed and are safe to retry |

## 5. A worked example, every byte

A light CLI process runs `agent-memory remember "Billing tests fail on macOS because the rounding
mode differs from Linux"` with a cached token over the Unix socket. It writes the preface, `Hello`
and `Call` in **one write of 273 bytes**. The server answers `HelloOk` and `Result` in **141 bytes**.
That is the whole conversation: one round trip.

The values are examples. The token is `amt_` followed by base64url of the bytes 0 to 31, and the
ids come from the docs' examples.

### 5.1 Client to server (273 bytes)

```
41 4D 50 01                                         preface "AMP", format 1

00 00 00 4C                                         length 76
12 4A                                               Frame.hello (field 2, LEN 74)        [id 0: absent]
   0A 17                                            Hello.input (field 1, LEN 23)
      0A 12 61 67 65 6E 74 2D 6D 65 6D 6F 72 79     HelloInput.client = "agent-memory/0.1.0"
            2F 30 2E 31 2E 30
      12 01 01                                      HelloInput.protocol = [1] (packed)
   12 2F 61 6D 74 5F 41 41 45 43 41 77 51 46 42 67  Hello.access_token (field 2, LEN 47)
         63 49 43 51 6F 4C 44 41 30 4F 44 78 41 52     = "amt_AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
         45 68 4D 55 46 52 59 58 47 42 6B 61 47 78
         77 64 48 68 38

00 00 00 B9                                         length 185
08 01                                               Frame.id = 1
22 B4 01                                            Frame.call (field 4, LEN 180: varint B4 01)
   0A 23 61 67 65 6E 74 6D 65 6D 6F 72 79 2E 76 31  Call.method (LEN 35)
         2E 41 67 65 6E 74 4D 65 6D 6F 72 79 2F 52     = "agentmemory.v1.AgentMemory/Remember"
         65 6D 65 6D 62 65 72
   12 8C 01                                         Call.request (field 2, LEN 140) = RememberRequest
      0A 3E                                         RememberRequest.meta (LEN 62) = RequestMeta
         0A 1A 30 31 4A 45 38 53 35 51 37 57 39 58     idempotency_key = "01JE8S5Q7W9X2Y4Z6A8B0C1D3E"
               32 59 34 5A 36 41 38 42 30 43 31 44
               33 45
         18 02                                         render = RENDER_TEXT (2)
         22 1E 61 67 74 5F 30 31 6A 65 38 71 33 76     agent = "agt_01je8q3v7w5x2y9z0a1b2c3d4e"
               37 77 35 78 32 79 39 7A 30 61 31 62
               32 63 33 64 34 65
      12 4A                                         RememberRequest.input (LEN 74) = RememberInput
         0A 48 42 69 6C 6C 69 6E 67 20 74 65 73 74     text = "Billing tests fail on macOS because
               73 20 ... 4C 69 6E 75 78                        the rounding mode differs from Linux"
```

The first bytes of the `Call` frame, as a packet diagram:

```mermaid
packet-beta
title Call frame, first 12 bytes (id 1, Remember)
0-31: "length 0x000000B9 = 185"
32-39: "0x08 key: id"
40-47: "0x01 id = 1"
48-55: "0x22 key: call"
56-63: "0xB4 LEN varint 1/2"
64-71: "0x01 LEN 2/2 = 180"
72-79: "0x0A key: method"
80-87: "0x23 LEN = 35"
88-95: "'a' (method...)"
```

### 5.2 Server to client (141 bytes)

```
00 00 00 6D                                         length 109
1A 6B                                               Frame.hello_ok (field 3, LEN 107)    [id 0: absent]
   0A 69                                            HelloOk.output (LEN 105) = HelloOutput
      0A 13 61 67 65 6E 74 2D 6D 65 6D 6F 72 79 64  server = "agent-memoryd/0.1.0"
            2F 30 2E 31 2E 30
      10 01                                         protocol_major = 1      [protocol_minor 0: absent]
      20 02                                         role = ROLE_AGENT (2)
      2A 0E 0A 05 72 65 61 64 79 12 05 72 65 61 64  capabilities = { lexical "ready", vector "ready" }
            79
      32 1E 73 72 76 5F 30 31 6A 65 38 70 39 6B 32  server_id = "srv_01je8p9k2m3n4p5q6r7s8t9v0w"
            6D 33 6E 34 70 35 71 36 72 37 73 38 74
            39 76 30 77
      3A 1E 61 67 74 5F 30 31 6A 65 38 71 33 76 37  agent_id = "agt_01je8q3v7w5x2y9z0a1b2c3d4e"
            77 35 78 32 79 39 7A 30 61 31 62 32 63
            33 64 34 65

00 00 00 18                                         length 24
08 01                                               Frame.id = 1
2A 14                                               Frame.result (field 5, LEN 20)       [response: absent]
   12 10 6F 6B 20 6D 2D 35 64 31 65 30 66 32 61 33  Result.rendered = "ok m-5d1e0f2a3b\n"
         62 0A
   18 01                                            Result.exit = EXIT_CLASS_OK (1)      [code: absent]
```

The CLI prints `ok m-5d1e0f2a3b` and exits 0. With `render = TEXT` and no `--json`, the server omits
`Result.response`, so the light CLI needs no JSON library and no response decoding.

## 6. Connection lifecycle

```mermaid
stateDiagram-v2
  [*] --> Accepted : TCP accept + TLS handshake (TLS) or accept + peer uid check (Unix socket)
  [*] --> Closed : over the connection caps, or TLS handshake not done in 10 s (silent)
  Accepted --> Closed : wrong magic or no preface within 2 s (silent)
  Accepted --> Closed : unknown format byte (GoAway format_unsupported)
  Accepted --> AwaitHello : preface "AMP" 0x01
  AwaitHello --> Closed : first frame is not Hello (GoAway protocol_error)
  AwaitHello --> Closed : no Hello within 10 s of accept (GoAway hello_timeout)
  AwaitHello --> Unauthenticated : Hello without a valid credential (HelloOk.error if one was sent)
  AwaitHello --> Challenged : Hello asks for a key proof (Unix socket)
  AwaitHello --> Ready : Hello with a valid token or key proof (HelloOk, maybe a Grant)
  Challenged --> Ready : Auth with a valid KeyProof
  Challenged --> Unauthenticated : bad proof (HelloOk.error)
  Unauthenticated --> Unauthenticated : only hello, schema, enroll start, enroll poll
  Ready --> Ready : Call, Result, Event, Cancel
  Ready --> Draining : server shutdown (GoAway shutdown)
  Draining --> Closed : in-flight calls done (5 s max, writes first)
  Ready --> Closed : client closes, or protocol error (GoAway protocol_error)
  Ready --> Closed : no call in flight for 5 min (GoAway idle)
  Closed --> [*]
```

Each call inside a `Ready` connection:

```mermaid
stateDiagram-v2
  [*] --> InFlight : Call (id n)
  InFlight --> Streaming : first Event (Subscribe, AgentExport)
  Streaming --> Streaming : Event
  InFlight --> Done : Result
  Streaming --> Done : Result (end of stream)
  InFlight --> Done : Cancel, then Result (cancelled, or the finished result if it won the race)
  Streaming --> Done : Cancel, then Result
  InFlight --> Done : deadline_ms passed, Result deadline_exceeded (or the success of a committed write)
  Done --> [*]
```

## 7. Flows

### Choosing when to send the first call

The single-flight examples below show the wire option for a legacy request that needs
no additional checks. When a write has an expected server ID, or a typed operation
uses [persona extensions](agent-memory-interfaces.md#persona-capabilities-in-protocol-12),
the light client sends only the preface and Hello initially. On a Unix key challenge
it sends Auth and waits for the final HelloOk. An intermediate challenge is never
authorization. The client checks the authenticated server and required capability
on this connection before sending the request. Repeat this negotiation on a new
connection, including after credential renewal.

For example, a typed WatchDone with a delivery key and an acknowledgment action
requires `scheduled_watches`. Without it, an old decoder could discard both fields
and perform a permanent completion. Return `unsupported` locally and leave the
reminder alone. In particular, do not infer support from the major protocol version.

The client uses one monotonic timeout across target selection, authentication, token
renewal and the unary response. It bounds startup by the shorter of the remaining
time and two seconds. The daemon starts its own `RequestMeta.deadline_ms` budget
on receipt. A lost reply can therefore leave a write committed. Hostname resolution
and the Unix connect system call are synchronous and can exceed the client budget
before control returns. Active event streams use an idle timeout once events arrive.

### 7.1 An agent call over the Unix socket (the common case)

```mermaid
sequenceDiagram
  autonumber
  participant C as agent-memory (light CLI)
  participant S as agent-memoryd
  Note over C: token cached in the kernel keyring<br/>(or Keychain / 0600 file)
  C->>S: connect /run/.../agent-memoryd.sock
  Note over S: SO_PEERCRED: same OS user?
  C->>S: preface + Hello{token}
  S->>C: HelloOk{server id, role agent, agent id}
  Note over C: Check expected identity
  C->>S: Call{id 1, Remember}
  Note over S: intake: group commit (fsync),<br/>FTS row written
  S->>C: Result{id 1, rendered "ok m-…", exit OK}
  Note over C: prints, exits 0, closes
  S--)S: background: encode, appraise, link, consolidate
```

### 7.2 A sandboxed agent over TLS

The sandbox only needs outbound TCP to one host and port. The host injects `AGENT_MEMORY_SERVER`,
`AGENT_MEMORY_SERVER_PIN` and `AGENT_MEMORY_TOKEN` (or `AGENT_MEMORY_TOKEN_FILE`).

```mermaid
sequenceDiagram
  autonumber
  participant C as agent-memory (in sandbox)
  participant S as agent-memoryd (tls://host:7720)
  C->>S: TCP SYN
  S->>C: SYN-ACK
  C->>S: ClientHello (ALPN amp/1, P-256 key share)
  S->>C: ServerHello, cert, CertificateVerify, Finished
  Note over C: SHA-256(SPKI) matches a pin?<br/>no: refuse, exit 1, nothing sent
  C->>S: Finished + preface + Hello{token} + Call{id 1} (same flight)
  S->>C: HelloOk + Result{id 1}
  Note over C,S: remote link: 3 round trips (TCP, TLS, call)<br/>loopback: about +0.5 ms over the Unix socket (S-1)
```

### 7.3 Getting a token with a device key (TLS)

No extra round trip: the proof signs the connection's TLS exporter value, so it cannot be replayed
on another connection.

```mermaid
sequenceDiagram
  autonumber
  participant C as agent-memory
  participant K as OS keystore
  participant S as agent-memoryd
  Note over C: no cached token, or expired
  C->>S: TLS 1.3 handshake (as 7.2)
  Note over C: exporter = TLS-Exporter("EXPORTER-agent-memory-auth", 32 bytes)
  C->>K: sign(canonical bytes: label, server_id, exporter, agent_id, credential_id, time)
  K-->>C: ECDSA P-256 signature, 64 bytes r ‖ s
  C->>S: preface + Hello{key: KeyProof} + Call{id 1}
  Note over S: device enrolled? signature valid?<br/>time within ±120 s? exporter matches?
  S->>C: HelloOk{grant: amt_… expires in 60 min}
  S->>C: Result{id 1}
  Note over C: caches the token (never on disk on Linux)
```

The signed bytes ([access §6.4](agent-memory-access.md#64-handshake-and-access-tokens)) put a
length in front of every field, so no two different proofs share the same bytes. With the example
ids of §5 and a device credential:

| Field | Bytes | Encoding |
| --- | ---: | --- |
| Label `agent-memory-auth/1` (TLS exporter); `agent-memory-auth-unix/1` over a Unix-socket challenge (2 + 24, so 164 in all) | 2 + 19 | u16 big-endian length, then ASCII |
| `server_id` (`srv_…`) | 2 + 30 | u16 length, then UTF-8 |
| Binding: the TLS exporter value, or `HelloOk.challenge` on the Unix socket | 2 + 32 | u16 length, then the bytes |
| `agent_id` (`agt_…`; empty for an admin key) | 2 + 30 | u16 length, then UTF-8 |
| `credential_id` (`dev_…` or `adm_…`) | 2 + 30 | u16 length, then UTF-8 |
| `KeyProof.at` | 8 | u64 big-endian Unix milliseconds |
| **Total** | **159** | Signed with ECDSA P-256 / SHA-256; the signature is a fixed 64-byte `r ‖ s`, never DER |

`enroll poll` signs (`agent-memory-enroll/1`, `enrollment_id`, `nonce`) the same way: a different
label, so neither kind of proof can stand in for the other. A proof over a Unix-socket challenge
(7.4) carries its own label too, `agent-memory-auth-unix/1` (round 19, audit finding 1), and the
server picks the label from the transport the proof arrived on: a fake socket that hands the CLI a
challenge cannot replay the signature on the real server's TLS listener.

### 7.4 Getting a token with a device key (Unix socket)

The Unix socket has no TLS exporter, so the server sends a random challenge. That costs one extra
round trip, only when a token is renewed. The proof is signed with the label
`agent-memory-auth-unix/1` (7.3). Before writing anything, the light CLI checks the socket's end:
the peer uid must be its own and the socket's directory its own and `0700`
([access §6.4](agent-memory-access.md#64-handshake-and-access-tokens)). While the server waits for
`Auth` it holds the calls already sent, counting them against the 64 in flight; a call beyond that
answers `busy`.

```mermaid
sequenceDiagram
  autonumber
  participant C as agent-memory
  participant S as agent-memoryd
  C->>S: preface + Hello{key requested} + Call{id 1}
  S->>C: HelloOk{challenge: 32 random bytes}
  Note over S: holds Call id 1 until Auth
  C->>S: Auth{KeyProof over the challenge}
  S->>C: HelloOk{grant: amt_…}
  S->>C: Result{id 1}
```

### 7.5 Enrolling a new machine (device code, RFC 8628 style)

```mermaid
sequenceDiagram
  autonumber
  participant C as agent-memory (new machine)
  participant S as agent-memoryd
  participant A as Admin (agent-memory with an admin key)
  C->>C: generate P-256 device key in the OS keystore
  C->>S: Hello{no credential} + Call EnrollStart{agent, device name, public key}
  S->>C: Result{enrollment id, user code WDJB-MJHT, nonce, 600 s, poll every 2 s}
  Note over C: prints: ask the admin to run<br/>agent-memory enrollment approve WDJB-MJHT
  A->>S: EnrollmentApprove{WDJB-MJHT} (admin token from an admin key proof, 7.6)
  S->>A: Result{device, agent identity}
  loop every 2 s until approved, denied or expired
    C->>S: EnrollPoll{enrollment id, signature over label, enrollment id, nonce}
    S->>C: Result{state pending | approved}
  end
  Note over C: approved: writes the agent identity file<br/>(server id, URLs, TLS pins), then 7.3 or 7.4
```

On the owner's machine the CLI holds the server's owner admin key and plays both parts on one
connection: `EnrollStart`, then `EnrollmentApprove` with an admin token from the owner key (7.6),
then `EnrollPoll`; `auth_log` records `enroll_auto` with the key's id. The peer uid approves
nothing (round 18).

### 7.6 Admin commands: a proof by an admin key

Admin is whoever holds an admin credential (round 18, AM-ADR-77;
[access §6.5](agent-memory-access.md#65-admin-credentials)): the owner admin key file that
`agent-memoryd init` creates, or a host's service admin key. An admin command gets its token exactly
as a device does (7.3 on TLS, 7.4 on the Unix socket), signing with the admin key and an empty
`agent_id`. No OS check takes part: the Unix socket's peer uid only keeps other OS users out.

```mermaid
sequenceDiagram
  autonumber
  participant C as agent-memory (admin command)
  participant K as Admin key file (0600)
  participant S as agent-memoryd
  C->>S: Unix socket: preface + Hello{key requested} + Call{id 1, admin op}
  S->>C: HelloOk{challenge: 32 random bytes}
  Note over S: holds Call id 1 until Auth
  C->>K: sign(canonical bytes: unix label, server_id, challenge, empty agent_id, adm_ id, time)
  K-->>C: ECDSA P-256 signature, 64 bytes r ‖ s
  C->>S: Auth{KeyProof by the admin key}
  Note over S: admin key current? signature valid?<br/>time within ±120 s? challenge matches?
  S->>C: HelloOk{role admin, no grant}
  Note over S: the admin token (5 min) stays with<br/>this connection, never sent
  Note over S: auth_log: admin op, credential adm_…,<br/>kind owner or service
  S->>C: Result{id 1}
  Note over C: holds no admin token: nothing to cache
```

Over TLS the proof signs the connection's exporter value and rides in the first `Hello` (7.3), with
no extra round trip. Either way the admin token is never returned in `HelloOk.grant`: it
authenticates only the connection that proved the key (round 19, audit finding 9). FIDO2 admin keys are an optional later hardening (P2 or later). Round 18
removed the polkit password check this section used to describe; its spike findings stay in
[REVIEW round 8](REVIEW.md#round-8-2026-12-02-spike-s-5-linux-half).

### 7.7 Several calls on one connection (hosts)

A host adapter keeps one connection open and pipelines calls. Reads run in parallel, and writes run
in lane order per agent, so results can come back out of order. At most 64 calls are in flight per
connection; beyond that the server stops reading the socket, and TCP back-pressure slows the
client.

```mermaid
sequenceDiagram
  participant H as Host adapter
  participant S as agent-memoryd
  H->>S: Call{id 7, Recall agent A}
  H->>S: Call{id 8, Remember agent B}
  H->>S: Call{id 9, About agent A}
  S->>H: Result{id 9}
  S->>H: Result{id 7}
  S->>H: Result{id 8}
  Note over H,S: matched by id, not by order
  H->>S: Call{id 10} ... up to 64 in flight
  Note over S: 65th call: the server stops reading<br/>(a lane queue that is full answers busy + retry_after_ms)
```

### 7.8 Streams and cancel

`Subscribe` (admin) streams `MemoryEvent`s, and `AgentExport` streams `ExportChunk`s. Each stream is
one call: `Event` frames carry its id, and its `Result` ends it.

```mermaid
sequenceDiagram
  participant A as Admin client / UI bridge
  participant S as agent-memoryd
  A->>S: Call{id 3, Subscribe{agents [A], after {A: 1041}}}
  S->>A: Event{id 3, MemoryEvent seq 1042 received}
  S->>A: Event{id 3, MemoryEvent seq 1043 appraised}
  S->>A: Event{id 3, MemoryEvent seq 1044 linked}
  A->>S: Cancel{id 3}
  S->>A: Result{id 3, cancelled}
  Note over A: later: Subscribe after {A: 1044}<br/>resumes with no gaps (30-day retention)
```

Over the HTTP/JSON door the same stream is Server-Sent Events (`id: <agent_id>/<seq>`), resumed with
`Last-Event-ID` or the `after` map, and a disconnect is the cancel
([server and CLI §4.5](agent-memory-server-and-cli.md#45-httpjson-api-p3b)).

### 7.9 Offline: spool and replay

```mermaid
sequenceDiagram
  autonumber
  participant C as agent-memory
  participant F as Spool (client disk)
  participant S as agent-memoryd
  C-xS: connect refused (server down)
  C->>F: SpooledCall v2 with bound scope and original key (tmp, fsync, rename)
  Note over C: prints "ok spooled sp-…", exit 0
  Note over S: server restarts
  C->>S: next eligible call
  S->>C: Result
  loop up to 20 records or 50 ms
    Note over C: Verify age, original credential, server and agent
    C->>S: Hello with original credential
    S->>C: Authenticated HelloOk
    C->>S: Call{spooled request, same idempotency key}
    S->>C: Result (applied once: a repeat returns the stored response)
    C->>F: delete record (or move to rejected/ with the reason)
  end
```

### 7.10 Graceful shutdown

```mermaid
sequenceDiagram
  participant C as Client
  participant S as agent-memoryd
  Note over S: SIGTERM
  S->>C: GoAway{reason "shutdown", last_call_id 12}
  Note over S: stops reading new calls,<br/>finishes in-flight calls (writes first, 5 s max)
  S->>C: Result{in-flight ids up to 12}
  S--xC: close
  Note over C: ids above 12 were never processed: safe to retry.<br/>Ids up to 12 without a Result: retry with the<br/>same idempotency key, or spool (writes)
```

## 8. Acknowledgements: what "ok" means

The protocol adds no per-frame acknowledgement: TCP, and TLS on top of it, already deliver bytes
reliably and in order. Acknowledgement happens per call:

| Guarantee | How |
| --- | --- |
| **Every call is answered exactly once** | Each `Call` gets exactly one `Result` with the same id: success, an error, `cancelled` or `deadline_exceeded` (a write that committed first answers its success). A stream's `Event`s come before it. A connection that closes before the `Result` leaves the outcome unknown, and that is what idempotency keys are for |
| **A write's ack means durable** | `remember` answers after intake has committed the row with a group commit (fsync) and indexed it for lexical search: `meta.status = completed`, stage `received`. A crash after the ack loses nothing (50 `kill -9` runs per engine, 0 losses, S-3) |
| **The slow work is acknowledged later, as events** | Encoding, appraisal, linking and consolidation run in the background. Their progress is in `meta.pending` (memories not yet consolidated) and in the event stream (`encoded`, `appraised`, `linked`, `consolidated`, `stage_failed`) |
| **Retries are safe** | `RequestMeta.idempotency_key` (≤ 128 bytes): a repeat by the same caller within 24 h returns the stored response instead of writing again. The light CLI sets one on every write, and reuses it after a token renewal or a spool replay |
| **Offline writes are acknowledged twice** | `ok spooled sp-…` (exit 0) means durable on the client's disk. Server acceptance requires a successful reply within the [bound replay window](agent-memory-server-and-cli.md#72-replay-and-recovery) |
| **Streams are resumable, not acked** | Each `MemoryEvent` has a per-agent `seq`. A subscriber resumes with `after: {agent: seq}`; there is no per-event ack, so a slow subscriber does not hold up writers |
| **Flow control** | At most 64 calls in flight per connection (the server stops reading beyond that); a full lane queue answers `busy` with `retry_after_ms` |

## 9. Versions and limits

| Item | Value | Where it lives |
| --- | --- | --- |
| Frame format | `0x01` in the preface | Changes only if the framing itself changes |
| ALPN | `amp/1` (frames), `http/1.1` or `h2` (HTTP/JSON) | TLS handshake |
| Protocol version | `Hello.input.protocol` lists the client's majors. `HelloOk` returns `protocol_major` and `protocol_minor`. The server supports the previous major for 6 months after a new one ships | [interfaces §6](agent-memory-interfaces.md#6-versioning) |
| Unknown fields | Ignored inside `Frame` (forward compatibility). Refused in `XInput` (`invalid_input`, catches hallucinated flags) | [interfaces §3.3](agent-memory-interfaces.md#33-amp-json-rules) |
| Max frame | 4 MiB (`length` ≤ 4,194,304) | §3.2 |
| Max calls in flight | 64 per connection (calls held for a Unix-socket `Auth` count; a call beyond answers `busy`) | §7.7 |
| Connections | 1,024 live in all and 64 per peer IP on TLS by default (`agent-memoryd serve --max-connections`, `--max-connections-per-ip`; 0: no cap); a connection over a cap is closed at accept, before a thread is spawned (round 19, audit finding 5) | [server and CLI §4.2](agent-memory-server-and-cli.md#42-amp-frame) |
| Hello deadline | 10 s from accept to the first `Hello`, the TLS handshake included: a handshake not done by then is dropped silently, a connection without `Hello` gets `GoAway{"hello_timeout"}` | server and CLI §4.2 |
| Call ids | ≥ 1, strictly increasing per connection; `GoAway.last_call_id` reports the highest accepted | §4 |
| Preface timeout | 2 s after accept, then a silent close | §3.1 |
| Idle and keepalive | TCP keepalive on TLS connections (idle 60 s); the server closes a connection with no call in flight after 5 min (`GoAway{"idle"}`); an open stream counts as a call | [server and CLI §4.2](agent-memory-server-and-cli.md#42-amp-frame) |
| Deadline | `RequestMeta.deadline_ms` only (`Call` field 4 is reserved); a value over 1 h is clamped to 1 h | [interfaces §3.1](agent-memory-interfaces.md#31-request-metadata) |
| Wait for `HelloOk` | 2 s, then the CLI treats the server as offline | [server and CLI §7](agent-memory-server-and-cli.md#7-offline-behaviour) |
| Token | `amt_` + base64url of 32 random bytes (47 characters). Agents 60 min (5 min to 24 h), admins 5 min | [access §6.4](agent-memory-access.md#64-handshake-and-access-tokens) |
| Key proof time window | ±120 s | access §6.4 |
| Idempotency window | 24 h | [interfaces §3.1](agent-memory-interfaces.md#31-request-metadata) |
| Spool | ≤ 256 KiB per record, ≤ 1,000 records, ≤ 64 MiB | server and CLI §7 |

## 10. Errors at the protocol level

| Situation | Server does | Connection |
| --- | --- | --- |
| Wrong preface magic, or no preface within 2 s | Nothing: this is not an AMP client | Closed |
| Right magic, unsupported format byte | `GoAway{"format_unsupported: 1"}` in format 1 | Closed |
| `length` = 0 or > 4 MiB, or a frame that does not decode | `GoAway{"protocol_error: …", last_call_id}` | Closed |
| First frame is not `Hello`; a second `Hello`; a server-only kind from the client; a call id of 0, or not greater than the previous call's | `GoAway{"protocol_error: …", last_call_id}` | Closed |
| Over the connection caps, or no TLS handshake within 10 s of accept | Nothing | Closed |
| No `Hello` within 10 s of accept | `GoAway{"hello_timeout", last_call_id}` | Closed |
| `Call.request` does not decode as the method's `XRequest`, or unknown `method` | `Result{invalid_input}` or `Result{unsupported}` | Open |
| No or bad credential | `HelloOk.error` (`unauthenticated`); calls other than hello, schema and enroll answer `unauthenticated` | Open |
| No common protocol major | `HelloOk.error` = `version_unsupported`; calls answer the same | Open, then closed by the client |
| `Cancel` for a call in flight | `Result{cancelled}`, or the finished result if it won the race | Open |
| `RequestMeta.deadline_ms` passed | `Result{deadline_exceeded}`, unless a write already committed (then its success) | Open |
| Business errors | `Result` with `code`, `exit = REFUSED`, and the `Error` in `XResponse` | Open |
| No call in flight for 5 minutes | `GoAway{"idle", last_call_id}` | Closed |
| Server shutdown | `GoAway{"shutdown", last_call_id}`, then the in-flight calls' `Result`s (5 s max) | Closed |

Business error codes, retry rules and the `{ok, data, meta, error}` JSON shape are in
[interfaces §5](agent-memory-interfaces.md#5-error-model).

## 11. Security properties

- **Bytes never travel in plaintext over TCP.** There is no plaintext TCP listener, loopback
  included. The Unix socket is `0600` in a `0700` directory, and the server refuses peers of
  another OS user: hygiene, never an access right, since every connection still needs a token or a
  key proof (round 18).
- **Server authentication by pin.** The client checks SHA-256 of the server's SubjectPublicKeyInfo
  against `server.tls_pins` before sending any frame. The TLS handshake still proves possession of
  the pinned key.
- **Credentials only inside the channel.** The token rides in `Hello`, inside TLS or over the Unix
  socket. Device proofs sign the TLS exporter (bound to this connection) or a fresh server
  challenge.
- **No replay.** There is no TLS 0-RTT. Proofs are bound to a connection or a challenge, with a
  ±120 s time window. Writes are made idempotent by key, not by luck.
- **Unambiguous proofs.** Signed bytes are length-prefixed fields behind a label per proof kind
  (§7.3), and signatures have one fixed 64-byte form.
- **Size limits before allocation.** The 4 MiB frame cap, the per-field limits of each operation,
  64 calls in flight per connection, the connection caps and the 10 s `Hello` deadline (round 19).
- **No proof relayed between transports.** TLS-exporter and Unix-challenge proofs carry different
  labels, and the light CLI writes nothing to a Unix socket whose peer is another user (round 19).

## 12. Gaps settled here, folded into the IDL in round 6

Writing the protocol down byte by byte exposed points the specs left open. This document adopted
the conventional answers (HTTP/2 practice and common RPC systems), and round 6 folded them into the
IDL ([interfaces §14.9](agent-memory-interfaces.md#149-frameproto)), the frame rules
([server and CLI §4.2](agent-memory-server-and-cli.md#42-amp-frame)) and the proofs
([access §6.4](agent-memory-access.md#64-handshake-and-access-tokens)), as AM-ADR-51.

| # | Gap | Settled as | Folded into |
| --- | --- | --- | --- |
| G1 | `Cancel` and an expired deadline had no result code, so "every call gets one `Result`" could not hold | Add `ERROR_CODE_CANCELLED = 16` (no retry) and `ERROR_CODE_DEADLINE_EXCEEDED = 17` (retry with the same idempotency key). A write that committed before the cancel or the deadline answers its normal success | interfaces §5 and §14.2 |
| G2 | Two deadline fields: `Call.deadline_ms` and `RequestMeta.deadline_ms` | Keep `RequestMeta.deadline_ms`, the one every door carries, including HTTP/JSON. Reserve `Call` field 4 (number and name) | interfaces §3.1 and §14.9 |
| G3 | Call ids: only "chosen by the client" | Ids are ≥ 1 and **strictly increasing** per connection (as HTTP/2 stream ids); a reused or lower id is a protocol error. `GoAway` gains `last_call_id`: calls above it were not processed and are safe to retry | interfaces §14.9; server and CLI §4.2 |
| G4 | What closes a connection was partly unwritten | The table in §10: protocol errors send `GoAway` with a reason and `last_call_id`, then close. Request-level errors keep the connection open | server and CLI §4.2 |
| G5 | Preface or format mismatch | Wrong magic (or no preface within 2 s): close silently. Right magic, unknown format: a format-1 `GoAway` naming the supported formats, then close | server and CLI §4.2 |
| G6 | `HelloOk.auth_error` also carries `version_unsupported` | Renamed `HelloOk.error` (same field number), covering every connection-level refusal | interfaces §14.9 |
| G7 | The signed proof concatenated variable-length strings (`server_id ‖ exporter ‖ agent_id ‖ device_id ‖ time`), which is ambiguous at field boundaries | Each field is prefixed with its length (u16, big-endian). `time` is u64 big-endian Unix milliseconds. The signature is ECDSA P-256 / SHA-256 in fixed 64-byte `r ‖ s` form. The same rule applies to `enroll poll`. **Refined in the fold**: the label is a length-prefixed field too, fixed-size byte fields are prefixed as well (one rule, no exceptions for implementers), and `enroll poll` gets its own label `agent-memory-enroll/1`, so an enrollment signature can never pass as an auth proof (§7.3) | access §6.3 and §6.4; interfaces §14.9 and §14.10 |
| G8 | Idle connections and long streams had no keepalive rule | TCP keepalive on TLS connections (idle 60 s). The server closes a connection with no call in flight after 5 minutes (`GoAway{"idle"}`); an open stream counts as a call in flight | server and CLI §4.2 |
| G9 | `Capabilities.grpc` | Renamed `http` (the HTTP/JSON door is enabled), same field number, as gRPC left the design | interfaces §14.5 |
