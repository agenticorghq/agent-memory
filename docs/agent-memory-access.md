# agent-memory: access, agent identity and credentials

Status: design (rounds 4 to 8, 2026-12-02; round 18, 2026-12-08: access by credential only; round 19: the Unix-socket client rules, the Unix proof label, admin tokens kept on their connection, the id grammar; round 21: admin fan-out and hook trust as P1b built them, see [REVIEW.md](REVIEW.md#current-decisions)). This spec owns
who may call what (the two roles), how an agent is named and found (agent identity files and
resolution), how the light CLI holds and uses credentials, enrollment, admin credentials, the admin
management API at the access level, and the threat model. Listeners and framing are in
[server and CLI](agent-memory-server-and-cli.md); the operations and their IDL in
[interfaces](agent-memory-interfaces.md).

## 1. Decision

| Topic | Decision |
| --- | --- |
| Principle | "The memory does not care about the agent access, just the agent access in relation to it" (the owner, round 18, AM-ADR-77). agent-memoryd has no concept of OS users: it enforces one thing, what a **credential** may do to memory. An agent credential reaches its own agent's memory only; an admin credential reaches everything. How agents are isolated from each other and from files (sandboxes, OS users) is the host's job, not the memory server's |
| Roles | Exactly two. **`agent`**: sees and writes only its own memory. **`admin`** (the owner): sees and manages everything. There is no manager, team lead, viewer, grant or any other access concept. "Principal" in earlier rounds means the admin |
| Hosts | A host (Agentic Org or any other) is an **admin client**: it manages agents through the admin API and hands agent ids and credentials to its agents. agent-memory knows nothing about any particular host |
| Agent identity | A committed file `.agents/agent-memory/<handle>/agent-memory.json` per agent in a repository, with **no secrets**. The same file on another machine or instance means the same agent and the same memory |
| Resolution | Explicit choice (`--agent`, `AGENT_MEMORY_AGENT`, a host-injected token) → the user says "you are X" → the only identity file in the repository → otherwise `ambiguous_agent` with candidates and a last-used hint; the agent asks the user |
| Credentials | **Usable but not exportable where hardware allows, scoped, short-lived, revocable, audited**: a device key pair per (machine, agent) in the OS keystore (on Linux the `0600` key file, a TPM from P2; on macOS the login Keychain), challenge-response in the handshake, short-lived access tokens cached in the kernel keyring, which is a cache, not a keystore (spike S-5) |
| Enrollment | Device-code login approved by an admin credential; on the owner's own machine the CLI approves its own request with the owner admin key (zero setup). The OS user never approves anything |
| Admin credentials | **Admin is whoever holds an admin credential** (round 18): a **service admin key** for hosts such as Agentic Org, kept in the host's private directory, which its sandbox hides from agents, or the **owner admin key**, a `0600` key file that `agent-memoryd init` creates for personal and standalone use. Every admin action is recorded in `auth_log` with the credential id. There is no OS-level presence check (the round-8 polkit password check is dropped); FIDO2 admin keys are an optional later hardening (P2 or later) |
| HTTP and browsers | The HTTP/JSON API (P3b) takes the same bearer access tokens on every request. The browser UI uses a same-origin, HttpOnly cookie session started with a one-time code from `ui login`, with a same-origin check and a 5-minute window for admin writes; CORS is off by default (§6.9) |
| Signed builds | Out of the current scope (owner decision, OQ-5): nothing in P0-P1b needs a signed or notarized binary, entitlements or an Apple Developer ID. Secure Enclave keys, Keychain access groups, the signed `agent-memory-auth` helper and Touch ID presence wait for a later "signed builds" milestone (§6.8) |
| Isolation | **The server isolates by credential.** Isolation between agents on one host, and between agents and the server's files, is the host sandbox's responsibility, with a broker or injected short-lived per-agent tokens. Without a sandbox, agents running as the same OS user are not isolated from each other's stores, and the server does not pretend otherwise (§8) |
| Unix socket peer uid | Hygiene only: the socket is `0600` in a `0700` directory and the server refuses peers of another OS user, so other OS accounts cannot connect. A token (or a key proof) is still required on every connection, and the peer uid is never an access right |

## 2. Roles

### 2.1 The two roles

| Role | Bound to | May | May not |
| --- | --- | --- | --- |
| `agent` | Exactly one `agent_id`, fixed by its credential | Every agent-scoped operation on its own store: the agent verbs (`remember`, `recall`, `about`, `relations`, `reflect`, `forget` of its own memories, sources and people, `check`, `context`, `note`, `watch`, `get`, `list`, `status`), `capture` through harness hooks, `feedback`, `trajectory resolve`, `identity show\|explain\|changes` for itself, `whoami`, `logout` | Read or write another agent's store; write or confirm rules; edit or revert identity; manage agents, devices or tokens; fan out; assert any trust above `agent` |
| `admin` | The server: every agent | Everything: any operation on any agent (as admin, or acting as that agent), rules, identity edits and reverts, `forget` on any store and fanned out, agent lifecycle, enrollment approval, credential issue and revocation, export, import and move, models, maintenance, admin search, the event stream, status | (nothing is withheld) |

Every operation is marked with the role it needs ([interfaces §7](agent-memory-interfaces.md#7-operation-catalogue)).
**Fan-out as built** (P1b, round 21): an admin may call any operation marked `fan_out` (`forget`,
`rule apply`, `rule retract`, `identity changes`, `admin search`, `source changed`, `subscribe`)
without `meta.agent`; the operation then takes its agents from its input. An agent credential is
always bound to its own agent, fan-out operations included. A harness hook's capture is the
agent's own call at `agent` trust and source kind `hook`; an admin connection may not relay a hook
payload (`forbidden`), and only an admin connection creates a node for an unknown author identity
(AM-ADR-85).
An agent credential that names another agent gets `not_found` from the server, indistinguishable
from a missing or archived agent; the server never answers `forbidden` for it. The light CLI raises
`forbidden` itself, before any call, when an explicit `--agent` differs from the agent of an
injected token (§4).

### 2.2 Roles and trust are different things

Roles decide who may call what. **Trust** records where a memory's content came from and how much it
is believed ([architecture §2.2](agent-memory-architecture.md#22-trust-and-authority)):
`admin` > `system` > `person` > `agent` > `external`.

- An agent connection writes at `agent` trust (or `external`, for content it marks as fetched).
- Only an admin connection may assert another trust, for content it relays: `system` for
  deterministic results (CI, tests, merges, task verdicts), `person` for the words of a person whose
  authorship it verified, `admin` for the admin's own statements (rules, identity edits).
- A person who is not the admin has no access role at all. Their words reach an agent's memory only
  through an admin client (for example a host capturing a conversation), as `person`-trust content
  with the person as author.
- Who in a host's organization asked for something (a rule, a forget request) is recorded as data
  (`attribution.author`), never as an access right.

### 2.3 Admin clients and brokers

- A host is an admin client holding a service admin key (§6.5). It authenticates its own users
  however it likes; agent-memory sees only the admin credential and the attribution data.
- **Acting as an agent**: an admin connection sets `meta.act_as = AGENT` to run a call with the
  agent's semantics and role (`agent` trust, that agent's store only, the agent's rate limits, and
  `admin` operations refused with `forbidden`). This is how a broker forwards an agent's own
  `remember` or `recall` without giving the agent a credential.

## 3. Agent identity files

### 3.1 Location and contents

`<repository root>/.agents/agent-memory/<handle>/agent-memory.json`, committed with the repository.
One directory per agent; several agents can live in one repository (for example a UI agent and a
backend agent).

```json
{
  "schema": "agent-memory/agent-identity/1",
  "handle": "backend",
  "agent_id": "agt_01je8q3v7w5x2y9z0a1b2c3d4e",
  "display_name": "Backend agent",
  "server": {
    "id": "srv_01je8p9k2m3n4p5q6r7s8t9v0w",
    "urls": ["unix:default", "tls://127.0.0.1:7720"],
    "tls_pins": ["sha256:5d9c1e7a03b4f2c8a1e6d0b9f4c3a2e1d5b8c7f6a9e0d3c2b1a4f5e6d7c8b9a0"]
  },
  "created_at": "2026-12-02T10:00:00Z"
}
```

| Field | Rules |
| --- | --- |
| `schema` | `agent-memory/agent-identity/<n>`; an unknown major is refused with an upgrade hint |
| `handle` | `[a-z0-9][a-z0-9-]{0,31}`; equals the directory name; unique within the repository; what people and agents type (`--agent backend`) |
| `agent_id` | The server's stable id for the agent: opaque, **1 to 128 bytes of `[A-Za-z0-9_-]`** (round 19, AM-ADR-79: it becomes part of key and device file names, so a committed file must not reach outside the keys directory; the server accepts no other id either), generated as `agt_<ulid>` unless the admin chose one when creating the agent. Memory is keyed by it, never by the handle |
| `display_name` | At most 64 characters; informational |
| `server.id` | The server's stable id (`srv_<ulid>`; the same grammar as `agent_id`), compared with `HelloOk.server_id` on every connection: a mismatch refuses the connection (`wrong_server`), so a reused address never mixes memories |
| `server.urls` | Tried in order. Only `unix:default`, `unix:/absolute/path` or `tls://<host>:<port>` (round 19, audit finding 1: a relative or odd socket path in a shared file could point at a socket someone else serves). A `unix:` URL is used only when that socket exists on this machine, passes the peer checks of §6.4 and its server id matches; `tls://` otherwise |
| `server.tls_pins` | SHA-256 of the server's TLS public key (its SubjectPublicKeyInfo), one or two entries (current and next, for rotation). SHA-256, not blake3, because the light CLI's TLS provider (`ring`) has it and other-language clients and browsers use the same pin form. The CLI accepts a TLS connection only when the presented key matches a pin; the handshake signature is still verified with that key; no certificate authority is involved |
| `created_at` | RFC 3339 |

Nothing else is allowed: the schema refuses unknown fields, and the file never holds a key, token,
password, user name or machine-specific path. The repository ships a `gitleaks` rule for `amt_`
tokens and key material so a mistake is caught in CI.

### 3.2 Same file, same agent

- The file names the agent, not a machine. In another clone, worktree or machine, the same file
  means the same `agent_id` on the same server, so the same memory. **Another instance is started by
  reusing the file and logging in on that machine** (`agent-memory login`, §5.3).
- Moving the agent to another server (`agent move`, §7) keeps its `agent_id`; the command returns
  the new `server` block, and the updated file is committed.
- A file copied into another repository names the same agent there: this is how one agent works
  across repositories on purpose. A fork that must not share memory runs `agent-memory init` for its
  own agents.
- Deleting the file deletes nothing on the server (that is the admin's `agent delete`).

### 3.3 Several agents in one repository

Each agent has its own directory (`.agents/agent-memory/ui/`, `.agents/agent-memory/backend/`). A
harness that always runs one of them sets `AGENT_MEMORY_AGENT=<handle>` in that agent's harness
configuration; sub-agents inherit their parent's environment, so they resolve to the same agent.
Otherwise the agent is chosen per conversation (§4).

## 4. Identity resolution

The light CLI and the MCP bridge determine the agent before every call. The first rule that applies
wins:

| # | Source | Notes |
| --- | --- | --- |
| 1 | Explicit: `--agent <handle \| agent_id>`, `AGENT_MEMORY_AGENT`, or a host-injected token (`AGENT_MEMORY_TOKEN` or `AGENT_MEMORY_TOKEN_FILE`, bound to one agent) | Set by a person, a harness configuration or a host. A host token wins: an explicit choice naming another agent is refused (`forbidden`) |
| 2 | The user says "you are X" | The agent passes `--agent X` (the primer tells it to); mechanically the same as rule 1 |
| 3 | Exactly one identity file in the repository | That agent |
| 4 | Several identity files and no choice | **`ambiguous_agent`**: the error lists the candidates (handle, display name) and the last-used hint; the agent asks the user which agent it is. The CLI never guesses |
| 5 | No identity file and no choice | `invalid_input` (field `agent`) with the fix: `agent-memory init <handle>`, or ask the user which agent you are |

- The repository root is the nearest ancestor of the working directory that contains `.git` (a
  directory or a file, so worktrees work), or `AGENT_MEMORY_ROOT`.
- A handle resolves only through the repository's identity files; an `agent_id` works anywhere the
  machine holds a credential for it.
- **Last-used hint**: after a call with an explicit choice, the CLI records `{key → handle}` in
  `<state dir>/agent-memory/last-used.json` (per machine, never committed; at most 200 entries, the
  oldest dropped), where the key is the first 16 bytes of SHA-256 of the repository root's path, in
  hex (SHA-256 because the light CLI links `ring`, not `blake3`; P0 as built, round 19). It is
  shown, never applied.

```
$ agent-memory recall "deploy steps"
error ambiguous_agent: 2 agents in this repository; say which one you are
  backend  Backend agent   (last used here)
  ui       UI agent
hint: ask the user which agent you are, then: agent-memory --agent <handle> recall ...
```

In JSON: `{"ok": false, "error": {"code": "ambiguous_agent", "field": "agent", "candidates":
[{"ref": "backend", "name": "Backend agent", "kind": "agent", "summary": "last used here"}, {"ref":
"ui", "name": "UI agent", "kind": "agent", "summary": ""}]}}`.

## 5. Commands: init, whoami, login, logout

### 5.1 `agent-memory init <handle> [--name <display name>] [--server <url>]`

1. Finds the repository root; refuses when `<handle>` already exists there.
2. Chooses the server: `--server`, else the server of another identity file in the repository, else
   the local server (`unix:default`).
3. Creates the device key (§6.2) and sends `enroll start` with `create: {handle, display_name}`.
4. When this machine holds the server's owner admin key (the person's own machine, §6.5), the CLI
   approves its own request with it: the agent is created and this machine enrolled. Otherwise it
   waits for the admin's approval, which creates the agent (§6.3).
5. Writes the identity file from the server's answer (agent id, server id, URLs, pins) and prints:
   the file to commit, the one line to add to the agent's instructions, and the optional hook setup
   ([server and CLI §8](agent-memory-server-and-cli.md#8-zero-setup-story-standalone)).

### 5.2 `agent-memory whoami`

Resolves the agent without guessing (§4), then asks the server to confirm the credential:

```
backend (agt_01je8q3v7w…) "Backend agent"   from: the only identity file in this repository
server  srv_01je8p9k… tls://127.0.0.1:7720 (pin ok)
device  dev_01je8r2s… on this machine, login Keychain; token valid 41 min
role    agent
```

It fails with the resolution errors of §4, or with `unauthenticated` and the hint
`agent-memory login`.

### 5.3 `agent-memory login [--agent <handle>]`

Makes sure this machine holds an enrolled device key for the agent: it reuses an existing one, or
creates one and enrolls it (§6.3). When approval is needed it prints the user code and the admin's
command and waits up to 10 minutes (`--no-wait` returns at once; a later `login` resumes). It is
idempotent.

### 5.4 `agent-memory logout [--agent <handle>] [--all]`

Revokes this machine's device credential on the server (when the server is unreachable, the local
key and tokens are deleted anyway and the admin can revoke the device later), and deletes the device
key and cached tokens from the keystore. `--all` does this for every agent on this machine.

## 6. Credentials

### 6.1 The honest premise

A same-OS-user agent that can run the CLI can always **use** whatever the CLI uses, and anything the
CLI can read, the agent can read too. No file mode, keychain or environment trick changes that. The
design therefore makes credentials **usable but not exportable, scoped, short-lived, revocable and
audited**, gives admin power only to the holders of an admin credential (§6.5), and leaves
isolation between agents, and between agents and the server's files, to the host's sandbox (§6.6,
§8): agent-memoryd isolates by credential, never by OS user (round 18).

### 6.2 Device keys

One key pair per (machine, agent, server), ECDSA P-256 (the curve TPM 2.0 and, later, the Secure
Enclave support). The private key never leaves its keystore where hardware allows it, never enters
a repository and is never sent anywhere. Everything below works with unsigned builds (owner
decision, OQ-5).

| Platform | Keystore, in order of preference | Exportable? | Usable by |
| --- | --- | --- | --- |
| macOS (unsigned, current scope) | A generic-password item in the login Keychain holding the software key, with an access list naming the `agent-memory` binary; the `0600` file below when the Keychain is unavailable (SSH sessions without an unlocked login Keychain, CI) | Yes, by the CLI itself; any other binary that asks triggers a Keychain prompt the person sees. After an upgrade the new binary must be re-allowed once (the macOS half of spike S-5, paused by the owner, will measure how often) | The listed binary, so any same-user process that runs the CLI |
| Linux with TPM 2.0 (**P2, built in round 43**: a primary re-derived with `CreatePrimary` from template 1 on every call, no persistent handle needed; the key file is format version 2; the CLI uses it when the helper is installed and reaches a TPM, or as `AGENT_MEMORY_KEYSTORE=tpm` asks, and enrollment reports protection `tpm`; unchanged in round 18; `/dev/tpmrm0` usable by the user: on Ubuntu it is `0660 tss:tss`, so the user must be in group `tss`, which the CLI never asks for) | A TPM-resident P-256 key (attributes fixedTPM, fixedParent, sensitiveDataOrigin, userWithAuth, sign; no `authPolicy`) under the persistent SRK `0x81000001`, or under a primary re-derived with `CreatePrimary` from a fixed template recorded in the key's metadata; its wrapped blob in `$XDG_CONFIG_HOME/agent-memory/keys/`. Through the `agent-memory-keys` helper (§6.5), spawned only to sign a renewal; always `/dev/tpmrm0` (the kernel resource manager), never `/dev/tpm0` | No (hardware): `Duplicate` is refused and the blob fails to load on another TPM (S-5, on swtpm) | Any same-user process that can open the TPM device |
| Linux (**P0**; the device keystore), and the fallback everywhere | File `0600` in `$XDG_CONFIG_HOME/agent-memory/keys/<server id>/<agent id>.key` (directories `0700`), in the format below, with the device id the server gave it in `<agent id>.device` next to it (`0600`; P0 as built, round 19). A new key is created under `keys/pending/` and moved into place once the server has named the agent and the device. The Secret Service keystore planned for P1b was dropped in round 18: a desktop keyring item is as readable to a same-user process as the file, and the spike's client made gnome-keyring abort | Yes, to any same-user process | The OS user |

- **The TPM key file** (round 43, format version 2): the magic `AMKEY\x02\x00\x00`, the parent
  template (1: the ECC P-256 storage primary of `tpm2_createprimary -C o -G ecc256`), the
  marshalled `TPM2B_PUBLIC` and `TPM2B_PRIVATE` (each with a u16 length), the 65-byte public point
  and a SHA-256 trailer; the same `0600` checks as the file key. The CLI reads the point itself and
  spawns `agent-memory-keys sign <file>` (the message on stdin, `r ‖ s` in hex back) for each
  proof, and verifies the signature against the point before using it. On swtpm a fresh-process
  signature through the helper takes 10.8 / 13.7 ms p50 / p95; hardware is not measured yet.
- **The key file**: 180 bytes: the magic and format version `AMKEY\x01\x00\x00`, the PKCS#8 length,
  the P-256 PKCS#8 document, and SHA-256 of all of it. Created atomically: an
  `O_CREAT|O_EXCL|O_NOFOLLOW` temporary file in the same directory, `fchmod 0600`, write, `fsync`,
  `renameat2(RENAME_NOREPLACE)`, `fsync` of the directory; **an existing key is never replaced** (a
  rotation renames over it explicitly), and a crash leaves at most a temporary file. Admin key files
  (§6.5) use the same format and checks. Loading
  **refuses** a file whose mode is not `0600`, one owned by another user, a symlink (`O_NOFOLLOW`),
  and a directory that is not the user's and `0700`; a wrong magic, version, length or checksum, or
  a public point that does not match the private scalar, is refused as corrupt. In the light CLI it
  adds 15.6 KB and no crate (`ring` is already linked); loading and signing in a fresh process take
  1.68 / 2.11 ms p50 / p95, the exec floor of the spike's VM.
- `whoami`, `status` and the admin's approval screen show which keystore holds a key and whether it
  is hardware-bound.
- The Linux kernel keyring holds cached access tokens (§6.4), not keys: it is a cache, not a
  keystore, and it does not survive a reboot.
- Windows is out of scope for v1. Secure Enclave keys are the signed-builds milestone (§6.8).
- **Spike S-5 (Linux half) settled where each backend lives.** The file keystore and the keyring
  token cache are in the light CLI (+21 KB together, no crate). There is no Secret Service client
  (round 18). TPM support (`tss-esapi`) links `libtss2-*` and OpenSSL's `libcrypto`, which the
  light CLI bans, so it lives in the `agent-memory-keys` helper (P2; FIDO2 admin keys could join it
  later as optional hardening). Fresh-process signing p95: file 2.1 ms, TPM on swtpm
  10.2 ms; hardware TPMs are slower and are measured before a TPM latency is stated.

### 6.3 Enrollment

Device-code login, adapted from the OAuth 2.0 device authorization grant (RFC 8628):

```
 CLI on the new machine                         server                                  admin
 enroll start {agent_id | create {handle, name},
   device_name, platform, public_key, protection} ──▶
                         ◀── {enrollment_id, user_code "WDJB-MJHT", expires_in 600 s, interval 2 s}
 prints: ask the admin to run: agent-memory enrollment approve WDJB-MJHT
                                                         ◀── enrollment approve WDJB-MJHT (admin credential)
                                                                  sees agent, device name, platform,
                                                                  key protection, source address
 enroll poll {enrollment_id, signature over ("agent-memory-enroll/1", enrollment_id, nonce)} ──▶
                         ◀── {device_id, agent_id, server_id, urls, tls_pins}
```

- User codes: 8 characters from an alphabet without vowels or look-alike characters, single use,
  valid 10 minutes.
- `enroll poll` proves possession of the private key, so a leaked user code alone enrolls nothing.
  Its signature covers the canonical bytes of §6.4 with the label `agent-memory-enroll/1`.
- Limits: at most 10 pending enrollments per source address and 100 per server; five approvals with
  a wrong code within 5 minutes lock approvals for 5 minutes, server-wide: `enrollment approve`
  answers `busy` with `retry_after_ms` (the time left) until then. Each wrong code is audited
  `enroll_wrong_code`, the fifth `enroll_locked` (P1a A6, round 19; the count is kept in memory, so
  a restart clears it). Denied and expired requests leave only their audit entry.
- An additional admin key (for example the owner's key on another machine) enrolls the same way
  with target `admin_key`; only an existing admin credential can approve it, and never automatically.
- **Automatic enrollment on the owner's machine** (round 18): when the CLI can read the server's
  owner admin key (§6.5), `init` and `login` approve their own request with it, on one connection:
  `enroll start`, then `enrollment approve` with an admin token from that key, then `enroll poll`.
  It is audited as `enroll_auto` with the owner key's id. The server tells a self-approval from an
  admin approving by hand by the connection: an approval is `enroll_auto` when an **owner** key
  approves an enrollment that was started **on the same connection**; any other approval, a service
  key's on the same connection included, is `enroll_approved` (round 19, as built). It adds no risk
  beyond §6.1 and §8: a process that can read the owner key is an admin anyway. Nothing is approved because of the peer
  uid, the listener or the address: the round-4 single-user rule (approval by the Unix socket's
  peer uid) is withdrawn.

### 6.4 Handshake and access tokens

- **The Unix socket's peer uid is hygiene, never an access right** (round 18). The socket is `0600`
  in a `0700` directory and the server refuses a peer of another OS user (`SO_PEERCRED`,
  `getpeereid`), so other OS accounts cannot connect; a connection from the server's own user still
  gets nothing but `hello`, `schema`, `enroll start` and `enroll poll` without a token or a key
  proof.
- **The light CLI checks the server's end of a Unix socket before writing anything** (round 19,
  audit finding 1): the peer's uid (`SO_PEERCRED`) must equal the CLI's effective uid, and the
  socket's directory must be owned by that user with mode `0700`; otherwise the CLI sends neither a
  cached token nor a signature and fails with `wrong_server` (never offline, nothing spooled).
  Without that check a socket someone else serves could take the cached token or relay a challenge.
  Where Linux has no `XDG_RUNTIME_DIR`, the default socket is the per-user
  `$TMPDIR/agent-memory-<uid>/agent-memoryd.sock`, never a shared `/tmp/agent-memory/` another user
  could create first.
- Every call carries an **access token** in `Hello.auth` (on the HTTP API, in the `Authorization`
  header, §6.9): `amt_<base64url of 32 random bytes>`,
  stored only as a blake3 hash on the server, bound to (server, agent, device, role). Lifetime: 60
  minutes for agents (configurable from 5 minutes to 24 hours), 5 minutes for admins.
- **Getting a token is a challenge-response.**
  - On TLS the challenge is the connection's exporter value (TLS 1.3 exporter, label
    `EXPORTER-agent-memory-auth`, 32 bytes). The client signs the proof's canonical bytes (below)
    with the device key and sends the proof as `Hello.auth.key` (a `KeyProof`).
    The server checks the device, the signature, the time (±120 s) and its own exporter value, and
    returns a token in `HelloOk.grant`. Legacy reads can travel with Hello. Calls requiring
    identity or capability checks wait for the final authenticated HelloOk
    ([protocol §7](agent-memory-protocol.md#choosing-when-to-send-the-first-call)).
    The proof is valid only on that connection. **An admin key's proof is never answered with
    a grant**: the admin token stays with the connection that proved the key (§6.5).
  - On the Unix socket the server answers `HelloOk.challenge` (32 random bytes) and the client signs
    it in an `Auth` frame: one extra round trip, needed only when a token is renewed.
- **Canonical bytes of a proof** (round 6, protocol gap G7). Concatenated strings are ambiguous at
  field boundaries, so every field is prefixed with its length:

  | # | Field | Encoding |
  | --- | --- | --- |
  | 1 | Label: `agent-memory-auth/1` for a proof over the TLS exporter, `agent-memory-auth-unix/1` for a proof over a Unix-socket challenge (round 19, audit finding 1); the server takes the label from the transport the proof arrived on | u16 big-endian length, then ASCII |
  | 2 | `server_id` | u16 length, then UTF-8 |
  | 3 | Binding: the TLS exporter value (TLS) or `HelloOk.challenge` (Unix socket), 32 bytes | u16 length, then the bytes |
  | 4 | `agent_id`, empty for an admin key | u16 length, then UTF-8 |
  | 5 | `credential_id`: the device id (`dev_…`) or the admin key id (`adm_…`) | u16 length, then UTF-8 |
  | 6 | `KeyProof.at` | u64 big-endian Unix milliseconds (fixed, no prefix) |

  The signature is ECDSA P-256 with SHA-256 over these bytes, sent as a fixed 64-byte `r ‖ s`
  (two 32-byte big-endian integers), never DER; any other length is refused. `enroll poll` signs
  (`agent-memory-enroll/1`, `enrollment_id`, `nonce`) the same way with the new device key. The three
  labels keep a proof of one kind from ever being accepted as another: in particular a fake socket
  that hands the CLI a challenge cannot relay the signature to the real server's TLS listener, whose
  proofs carry the other label. An admin key (§6.5) signs
  the same bytes with an empty `agent_id`. (`KeyProof.authenticator_data` is kept for FIDO2 admin
  keys, a later option.)
- Tokens are cached so that ordinary calls need no signature: on macOS in a login-Keychain
  generic-password item (the same access list as the key); on Linux in the kernel **user keyring
  (`@u`)** through raw `add_key`/`keyctl` system calls (+5.2 KB, no crate), with a timeout equal to
  the token's remaining lifetime (`EKEYEXPIRED` means renew). It is never on disk and survives
  logout until reboot, and **every process of the same user can read it**: acceptable under §6.1,
  because a token is scoped to one agent and short-lived. Not the session keyring (each login has
  its own) nor the persistent keyring (nothing gained). Where `add_key` or `keyctl` fail (Docker's
  default seccomp profile returns `EPERM`; other sandboxes may too) or the quota is exhausted
  (`EDQUOT`: 200 keys and 20,000 bytes per user, shared with other applications), the cache is a
  `0600` file under `$XDG_RUNTIME_DIR/agent-memory/tokens/` (a tmpfs); without `XDG_RUNTIME_DIR`, there is
  no cache and the CLI renews per call. A device token uses the keyring entry
  `agent-memory:token:<hash>`. The suffix and fallback filename are the first 12 bytes
  of SHA-256 of `server_id/agent_id`, in hex. Each payload also records the issuing
  device ID. The client renews on a device mismatch, an old unbound cache entry or
  five seconds or less of remaining token lifetime. A keyring refusal falls back to
  the private runtime file. `AGENT_MEMORY_KEYRING=off` exercises that fallback.
  A user namespace (bubblewrap, rootless containers) has its
  own `@u`, so a sandboxed agent never shares the host's cache.
  There is no TLS session resumption: every connection does a full TLS 1.3 handshake (spike S-1).
- An expired or revoked token answers `unauthenticated`; the CLI renews once with the device key and
  retries the call with the same idempotency key. A token is valid while the server's clock is
  before `expires_at`; at `expires_at` it has expired. The server reads time through the engine's
  `Clock` port, so the bench tests expiry on its virtual clock.
- Tokens are never logged. `ops_log.caller` records the credential id (`dev_…`, `tok_…`, `adm_…`).

### 6.5 Admin credentials

**Admin is whoever holds an admin credential** (owner decision, round 18, AM-ADR-77). agent-memoryd
knows no OS users, sessions or passwords: it checks the credential, records it, and nothing else.

| Kind | Held where | For |
| --- | --- | --- |
| Owner admin key | A P-256 key file `0600` in the format of §6.2 at `$XDG_CONFIG_HOME/agent-memory/keys/<server id>/<adm id>.key` (directories `0700`), created by `agent-memoryd init` (the default for personal and standalone use) or added with `admin key add --kind owner` | The person who runs the server, on that machine; on another machine through an owner key enrolled with target `admin_key` (§6.3), over TLS |
| Service admin key | The same format in the host's private directory, created by `agent-memoryd init --service-admin <path>` (which also writes the key's id to `<path>.id`, not a secret) or `admin key add --kind service` | Agentic Org and other hosts. The host's sandbox hides the file from its agents (§8) |

- **An admin token comes from a proof by an admin key** (§6.4, with an empty `agent_id`), as a
  device token does, but it **never leaves the server**: `HelloOk` carries no `grant` for it, and
  the token authenticates only the connection that proved the key, for 5 minutes (round 19, audit
  finding 9: P0 returned it, and it worked on any connection). The admin CLI signs a fresh proof for
  each admin command (about 2 ms), so there is nothing to cache; `agent-memory shell --admin` keeps
  its one connection for an interactive session.
- **Which key the CLI uses.** By default the admin key file under
  `$XDG_CONFIG_HOME/agent-memory/keys/<server id>/`, whose name is its id (`<adm id>.key`). A host's
  service key lives elsewhere: `AGENT_MEMORY_ADMIN_KEY` names the file, and its credential id is
  read from `<file>.id` next to it (written by `agent-memoryd init --service-admin <path>`), else
  from the file's name when that is `adm_<…>.key` (round 19, as built).
- **Whoever can read an admin key file is an admin.** Where agents run as the person without a
  sandbox, they can read the owner key as they can read the store files, and the server does not
  pretend otherwise (§8). Keeping agents away from admin is the host's job (a sandbox that hides the
  key file, the data root and the Unix socket) or the owner's (the server and its key under another
  OS user).
- **Audit**: every admin action is recorded in `auth_log` with the credential id and its kind
  (`owner`, `service`); `admin key list` shows each key's kind and state; `admin key revoke`
  ends that key's tokens on the next call.
- **Later, optional hardening (P2 or later; not designed now):** FIDO2 admin keys, a touch per admin
  token. The IDL keeps `ADMIN_KEY_KIND_FIDO2`, `KEY_PROTECTION_FIDO2` and
  `KeyProof.authenticator_data` for them.
- **Removed in round 18**: the polkit password check and its rules (subject, local graphical
  session, action defaults, `PR_SET_DUMPABLE`, self-checks, the action package), the
  `auth.admin_presence` setting with its `none` opt-in, the `unprotected` and `polkit` admin
  kinds and the presence warnings of `status`. Round 8's measurements stay in REVIEW as history.

### 6.6 Tokens for sandboxed agents

- A host that runs agents in sandboxes issues each agent a short-lived token with the admin API
  (`token issue {agent_id, ttl ≤ 24 h, session?}`) and injects it into the sandbox:
  `AGENT_MEMORY_SERVER` (a TLS URL), `AGENT_MEMORY_SERVER_ID`, `AGENT_MEMORY_SERVER_PIN`, and
  `AGENT_MEMORY_TOKEN`, or `AGENT_MEMORY_TOKEN_FILE` naming a file the host rewrites before expiry.
  The light CLI then needs no device key and no identity file.
- Or the host brokers: agents call the host (Agentic Org's `agent-os memory`), and the host calls
  agent-memory with its admin credential and `act_as = AGENT`.
- **An agent seeing its own scoped token is acceptable**: the token grants nothing beyond that
  agent's own memory, for at most its lifetime, and the host can revoke it at any time.

### 6.7 Revocation and audit

- `device revoke`, `token revoke` and `logout` take effect on the next call: revocation is checked on
  every token use, and revoking a device revokes all its tokens. `agent delete` revokes every
  credential of the agent.
- `auth_log` in the registry records: enrollment requested, approved (by which admin credential),
  approved automatically (by the owner key), denied, expired, a wrong user code and the lockout;
  tokens issued, renewed, revoked; failed proofs (aggregated per source address per minute); every
  admin operation with its credential id and kind (`owner`, `service`), with its own event for admin
  keys added and revoked, `tls rotate`, and an agent archived, purged, exported, uploaded, imported,
  detached or attached ([storage §7.5](agent-memory-storage.md#75-registry-ddl-registrydb) lists the
  events).
  It never contains a token, key or signature, and is kept one year.

### 6.8 Later milestone: signed builds

Out of the current scope by owner decision (OQ-5, AM-ADR-43); nothing in P0, P1a or P1b depends on
it. When the owner schedules it, a signed and notarized macOS release (Developer ID, an
application-identifier entitlement, a Keychain access group) adds:

| Addition | Effect |
| --- | --- |
| Secure Enclave device keys in the release's Keychain access group | Non-exportable agent keys on Macs (keystore `secure_enclave`) |
| The signed helper `agent-memory-auth` | Holds Secure Enclave keys if the CLI binary cannot carry the entitlement |
| A Secure Enclave admin key with the `userPresence` access control | Touch ID or the login password for every admin token: an optional hardening, like FIDO2 (§6.5) |

The identity file, the protocol (`KeyProtection.SECURE_ENCLAVE` is already defined), enrollment and
the threat model need no change; machines re-enroll with `agent-memory login` to move to the new
keystore.

### 6.9 HTTP clients and browser sessions

The HTTP/JSON API (P3b, [server and CLI §4.5](agent-memory-server-and-cli.md#45-httpjson-api-p3b))
adds no credential and no role.

- **Bearer tokens.** Every request carries `Authorization: Bearer amt_…`, checked as in §6.4 (hash
  lookup, expiry, revocation on every request); the token decides the role and the agent. HTTP has
  no handshake, so a client gets its token over the AMP frame (a device or admin key
  proof) or is handed one (`token issue`, as for sandboxed agents in §6.6). Key proofs
  over HTTP are not offered in v1; a challenge-signed exchange like the Unix socket's can be added
  later without changing the token model. Tokens never travel in URLs.
- **The browser page** (the inspector, `[inspect_http]`, off by default) never keeps a bearer token:
  1. The admin runs `agent-memoryd ui login`, or `agent-memory ui login` with an admin credential.
     The operation mints a **one-time login code** (32 random bytes, single use, valid 60 s, stored
     as a hash, bound to the admin credential that asked) and returns
     `<inspector address>/#login=<code>`, which the CLI prints.
  2. The page reads the code from the URL fragment, which browsers never send to the server, so it
     stays out of request logs and `Referer`; it removes it from the address bar and posts it to
     `POST /api/inspect/login`. A person who may see one bank logs in there with that bank's `amk_`
     key or token instead, and their session is bound to that bank.
  3. The server answers with the session cookie `__Host-am_session` (`Secure`, `HttpOnly`,
     `SameSite=Strict`, `Path=/`, no `Domain`; 32 random bytes, stored as a hash). Plaintext on
     loopback, the only place it is allowed, uses `am_session` without `Secure`. The session ends
     after 30 minutes idle, 8 hours in all, at `POST /api/inspect/logout`, when the credential that
     started it is revoked, or with the server process.
  4. The cookie is accepted only for the page's own origin: `Origin` must be the address the request
     was sent to, or `Sec-Fetch-Site` must be `same-origin` or `none` when `Origin` is absent. A
     write must also be `application/json`, which another site cannot send without a preflight that
     is refused. The three checks close forgery, so there is no separate CSRF token.
  5. **Admin writes need a recent login**: an admin session reads for its whole life, but a write
     more than 5 minutes after its login answers 403 (`login_expired_for_writes`), so a browser
     session never holds more write power than a 5-minute admin token.
  6. The page sets a strict Content Security Policy (`default-src 'self'`, no inline script,
     `frame-ancestors 'none'`) and renders memory text as text, never as HTML: memories hold
     untrusted content.
  7. Logins, logouts and every pin, feedback and forget from the inspector are rows of the access
     log (`ui_login`, `ui_logout`, `ui_action`). An admin who lists the banks leaves an `admin_op`
     row, for the session's whole life; the open page's refresh of the numbers lists none. An admin
     who reads a bank leaves a `ui_read` row naming the bank and the part: `memories`, `graph`,
     `recall`, `memory m-…` or `entity n-…`, never a text, a name or a question. The same part read
     again by the same login within 30 minutes adds no row, so reloading, filtering and paging do not.
     The overview's counts are not a read of a bank.

  Why a cookie and not a short-lived bearer token in the page's memory: the UI displays untrusted
  memory text, so script injection is the main risk, and an `HttpOnly` cookie cannot be read or
  carried away by script, while a bearer in JavaScript can be copied out and used elsewhere until it
  expires. Cross-site request forgery, the cookie's own risk, is closed by `SameSite=Strict`, the
  origin check and the JSON body together. `EventSource` cannot send an `Authorization` header but
  sends same-origin cookies. The session is server-side state, revocable at once.
- **Other web apps** (a host's web UI, such as Agentic Org's) never put agent-memory credentials in a
  browser: their back end calls agent-memory server to server with its own credential, over either
  door (Agentic Org's office uses the AMP frame). **CORS** is off by
  default; `http.cors_origins` admits exact origins for bearer-token calls (development tools), and
  the cookie never works cross-origin.
- **Certificates.** Browsers do not pin: they need a certificate they trust. Over the self-signed
  default they show a warning, acceptable only on loopback. For a network address, configure a
  certificate from a CA the browsers trust (an internal CA, or a locally trusted one such as mkcert
  on a personal machine) for the same key, so the light CLI's pins keep working
  ([server and CLI §4.3](agent-memory-server-and-cli.md#43-tls)).
- `auth_log` records UI logins (with the admin credential), logouts,
  expiries and refused CSRF or origin checks; admin operations from the UI are audited with the
  session's id (`uis_…`) and the credential that started it.

## 7. Admin management API

The operations a host (Agentic Org included) uses to manage agents and hand out identities and
credentials ([interfaces §8.16](agent-memory-interfaces.md#816-admin-management-api)):

| Operation | Does |
| --- | --- |
| `agent create {display_name, agent_id?, handle?}` | Creates the agent and its store; returns the agent id and the identity file for a repository |
| `agent list`, `agent show` | Agents with state, size, devices and last use |
| `agent delete [--purge]` | Archives (restorable for 30 days) or purges; revokes the agent's credentials |
| `agent export`, `agent import` | One logical stream per agent ([storage §14](agent-memory-storage.md#14-export-and-import)) |
| `agent move <agent_id> --to <url[,url]>` | Client-side: export here, upload and import on the target server with the same agent id, archive here; prints the new `server` block for the identity file. `--to-pin sha256:<hex>[,…]` pins the target's TLS key; the target's server id is learned from an anonymous `whoami` there, or given with `--to-server-id` when that cannot be reached first; the CLI needs an admin key for the target too (its key directory, or `AGENT_MEMORY_ADMIN_KEY`); `--policy` as for import (round 19, as built) |
| `agent detach`, `agent attach` | File-level move between data roots of the embedded backend |
| `enrollment list\|approve\|deny` | Device-code approvals (§6.3) |
| `device list\|revoke` | Device credentials per agent |
| `token issue\|list\|revoke` | Short-lived agent tokens for hosts (§6.6) |
| `admin key add\|list\|revoke` | Admin credentials: owner keys and service keys for hosts (§6.5) |
| `tls rotate` | Rotates the server's TLS key; returns the pins for identity files |
| `ui login` | A one-time login code and URL for the browser UI (§6.9, P3b) |
| `status` | Server, stores, model state and download progress, pipeline depth, warnings |

## 8. Threat model

**The principle** (owner, round 18, AM-ADR-77): the memory server isolates by credential. An agent
credential reaches its own agent's memory only; an admin credential reaches everything. Isolation
between agents running on one host, and between agents and the server's files (store files, key
files, the Unix socket), is the host sandbox's responsibility, with per-agent short-lived tokens
injected (§6.6) or a broker. **Without a sandbox, agents running as the same OS user are not
isolated from each other's stores or from the owner admin key, and the server does not pretend
otherwise**: such an agent can read the files directly, so an OS-level presence check would protect
nothing there. The Unix socket's peer-uid check keeps other OS accounts out; it is hygiene, never an
access right (§6.4).

| Mode | Protects against | Does not protect against |
| --- | --- | --- |
| **Standalone, single user**: server and agents run as you; Unix socket and loopback TLS | Accidental mixing of agents (identity files, fail-closed resolution, server id and pin checks); secrets in repositories (identity files hold none); a stolen token beyond its lifetime (≤ 60 min) and after revocation; other OS users (file modes, the peer-uid check, TLS); the network (loopback by default, TLS 1.3, pinned key); injected instructions in memory text (the fence) and poisoning of rules and identity (trust rules); every admin action attributable to a credential (`auth_log`) | **A hostile agent running as you**: it can use any agent's credentials through the CLI (`--agent`), read the store files directly, read the device and owner admin key files and the cached tokens (kernel keyring or runtime file), act as admin with the owner key, edit the configuration or stop the server. This is the absence of a sandbox, stated rather than hidden. Root |
| **Standalone on unsigned macOS** (the current scope): as above, with device keys in the login Keychain | Everything in the row above; device keys never in plain files while the login Keychain is available, and a binary other than `agent-memory` that reads one triggers a Keychain prompt the person sees | Everything in the row above (the owner admin key is a `0600` file); device key export by a process that runs the `agent-memory` binary itself (software keys); a copied Keychain on another machine once its password is known. Secure Enclave keys come with the signed-builds milestone (§6.8) |
| **Standalone, server under its own OS user** (or on another machine); agents run as you and reach it over loopback TLS (the Unix socket admits only the server's user) | Everything above, plus: agents cannot read the store files, the server's keys or an owner admin key kept under that account | Agents running as the same OS user can still use one another's device keys through the CLI (they share one keystore). Isolation between them needs separate OS users or a host sandbox |
| **Host-sandboxed** (Agentic Org): agents in sandboxes that deny the server's private directory, its Unix socket and the host's admin key; agents reach the server over TLS with injected per-agent tokens, or through the host's broker | One agent reading or writing another's memory; agents performing admin operations; exfiltration of long-lived credentials (an agent holds at most its own short-lived token); everything in the first row | The agent's use of its own memory (by design); a compromised host (it is an admin); a sandbox escape; misuse of the agent's own token during its lifetime (limited to its own memory) |
| **Browser UI** (P3b): the v2 UI served by `agent-memoryd`, a cookie session started from `ui login` | Script on the page reading the credential (`HttpOnly`); cross-site request forgery (`SameSite=Strict`, CSRF header, origin check); other sites calling the API (CORS off by default); a long-lived browser session making changes (5-minute write window after login); codes in logs (fragment, single use, 60 s) | A compromised browser or OS account; injected script acting while the page is open, within the session's rights and write window; a person who clicks through a certificate warning on a network address |
| **Shared or remote server**: TLS on a network address; machines enrolled by the admin | Network attackers (TLS 1.3 only, pinned key, no plaintext listener); unenrolled machines (admin-approved device code plus proof of key possession); stolen tokens (short-lived, renewal needs the device key, revocable); stolen identity files (no secrets) | A compromised enrolled machine (it can use its agents until revoked); an admin who approves the wrong code (the approval shows device, platform, key protection and address); denial of service beyond the rate limits |

## 9. Server-side records

| Record | Where | Holds |
| --- | --- | --- |
| Server identity | `<data root>/server/`: `server_id`, TLS keys (current and next), `0600` | Created by `agent-memoryd init`; `tls rotate` (admin) promotes the next key and creates a new next, swaps the running listener's certificate without a restart, returns both pins and is audited `tls_rotated` |
| `devices` | Registry ([storage §7.5](agent-memory-storage.md#75-registry-ddl-registrydb)) | Device id, agent id, public key, protection, name, platform, enrolled by, state |
| `enrollments` | Registry | Pending device-code requests (hashed user code, public key, requested agent or creation, expiry) |
| `access_tokens` | Registry | Token hash, credential, agent, role, expiry, revocation |
| `admin_credentials` | Registry | Admin credential id, kind (`owner`, `service`; `fido2` later), public key, state |
| `ui_sessions` | Registry (P3b) | Browser UI login codes and cookie sessions as hashes, the CSRF token's hash, the admin credential that started them, login, last use and expiry (§6.9) |
| `auth_log` | Registry | §6.7 |

## 10. Acceptance tests

| Id | Test |
| --- | --- |
| AC-1 | Identity file: the schema refuses unknown fields; a file with a token or key pattern fails the shipped `gitleaks` rule; `handle` must equal the directory name; an `agent_id` or `server.id` outside `[A-Za-z0-9_-]{1,128}` and a `unix:` URL other than `unix:default` or an absolute path are refused (round 19) |
| AC-2 | Resolution: each rule of §4 in order; a host token beats `--agent` naming another agent (`forbidden`, raised by the light CLI before any call; the server answers `not_found` for another agent); two files without a choice → `ambiguous_agent` with both candidates and the last-used hint, and nothing is called on the server |
| AC-3 | Transfer: the same identity file on a second machine (or container) logs in and reads the memory written from the first; a file whose `server.id` differs from the server's → `wrong_server` |
| AC-4 | TLS pinning: a server key that matches no pin is refused before `Hello` is sent; rotation with a `next` pin works without editing the file |
| AC-5 | Automatic enrollment only through the owner admin key: `init` and `login` on a machine that holds it approve their own request (`enroll_auto` in `auth_log` with the key's id); without it the request waits for an admin, on the Unix socket from the server's own OS user too; the Unix socket refuses a peer of another OS user, and a connection from the server's own user without a token or key proof can call only `hello`, `schema`, `enroll start` and `enroll poll` |
| AC-6 | Device code: approve, deny, expiry, single use, lockout after five wrong codes; `enroll poll` without a valid signature never returns a device |
| AC-7 | Challenge-response: a device proof replayed on another TLS connection fails; a stale timestamp fails; a revoked device cannot renew; a proof whose bytes shift a field boundary (same concatenation, different fields) fails; a DER or other non-64-byte signature is refused; an enroll-poll signature is never accepted as an auth proof, nor a proof over a Unix-socket challenge on TLS; the light CLI writes nothing to a Unix socket served by another uid or in a directory that is not the user's and `0700` (round 19) |
| AC-8 | Tokens: expiry, renewal once and retry with the same idempotency key (no duplicate write); revocation effective on the next call; tokens never appear in logs, `ops_log` or exports |
| AC-9 | Roles: an agent credential cannot call any admin operation, cannot name another agent (`not_found`) and cannot assert trust above `agent`; an admin connection with `act_as = AGENT` writes at `agent` trust into that agent only |
| AC-10 | Admin by credential only (round 18): an admin token comes only from a proof by a current admin key (owner or service); no OS signal (peer uid, OS user, session, password) grants admin or any agent's access; an agent credential calling an admin operation gets `forbidden`, a connection without a credential `unauthenticated`; an admin key's proof yields no `HelloOk.grant`, and its token works on no other connection (round 19); every admin operation has its `auth_log` entry with the credential id and kind; `status` has no presence warnings |
| AC-11 | Keystores: the `0600` key file (P0; the Linux device keystore, and the format of admin key files) refuses group- or world-readable files, other owners, symlinks and directories that are not `0700`, never replaces an existing key, and detects bit flips, truncation and a public point that does not match; on macOS (unsigned) the key is a login-Keychain item that another binary cannot read without a Keychain prompt, with the `0600` file fallback when the Keychain is unavailable; with a TPM (P2, through the helper) `Duplicate` is refused and the blob fails to load on another TPM; `whoami` reports the protection. No test needs a signed binary |
| AC-12 | Host tokens: an injected token is bound to one agent; `AGENT_MEMORY_TOKEN_FILE` rotation is picked up by the next call; an expired injected token answers `unauthenticated` with a hint for the host |
| AC-13 | Audit: every enrollment, approval (automatic ones with the owner key's id), token issue, renewal, revocation and admin operation has its `auth_log` entry with the credential id, and for admin operations its kind (`owner`, `service`) |
| AC-14 | `logout` deletes the local key and tokens and revokes the device; `agent delete` revokes every credential of the agent |
| AC-15 | HTTP and browser (P3b): a bearer token gives the same role and agent as on the frame; a token in a URL is refused; the `ui login` code works once, within 60 s, from the fragment; the cookie is `__Host-`, `Secure`, `HttpOnly`, `SameSite=Strict`; a request without the CSRF header or with a foreign `Origin` gets 403; a write more than 5 minutes after login gets 403; idle and absolute expiry; revoking the admin credential ends its sessions; CORS refuses unlisted origins and never allows credentials |
| AC-16 | Token cache (P1a, Linux), a cache and not a keystore: tokens go to the `@u` keyring with a timeout equal to their remaining lifetime, and `EKEYEXPIRED` triggers a renewal; under Docker's default seccomp profile (`EPERM`) and on `EDQUOT` the cache falls back to the `$XDG_RUNTIME_DIR` file, and without `XDG_RUNTIME_DIR` to no cache (renew per call); another OS user cannot read a cached token; nothing is written to persistent storage; admin tokens are never cached |
| AC-17 | Admin key files: `agent-memoryd init` creates the owner admin key (`0600`, the AC-11 format and checks) and never overwrites one; `init --service-admin <path>` and `admin key add --kind owner\|service` add keys; `admin key revoke` ends that key's tokens on the next call; with every admin key lost or revoked, a one-shot `agent-memoryd admin key add --kind owner` with the server stopped adds a new one (direct access to the data root is admin, [server and CLI §2](agent-memory-server-and-cli.md#2-binaries)); FIDO2 admin keys (a later option) get their own test when scheduled |
