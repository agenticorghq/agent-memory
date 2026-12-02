# agent-memory: access, agent identity and credentials

Status: design (rounds 4 to 8, 2026-12-02, see [REVIEW.md](REVIEW.md#current-decisions)). This spec owns
who may call what (the two roles), how an agent is named and found (agent identity files and
resolution), how the light CLI holds and uses credentials, enrollment, admin credentials, the admin
management API at the access level, and the threat model. Listeners and framing are in
[server and CLI](agent-memory-server-and-cli.md); the operations and their IDL in
[interfaces](agent-memory-interfaces.md).

## 1. Decision

| Topic | Decision |
| --- | --- |
| Roles | Exactly two. **`agent`**: sees and writes only its own memory. **`admin`** (the owner): sees and manages everything. There is no manager, team lead, viewer, grant or any other access concept. "Principal" in earlier rounds means the admin |
| Hosts | A host (Agentic Org or any other) is an **admin client**: it manages agents through the admin API and hands agent ids and credentials to its agents. agent-memory knows nothing about any particular host |
| Agent identity | A committed file `.agents/agent-memory/<handle>/agent-memory.json` per agent in a repository, with **no secrets**. The same file on another machine or instance means the same agent and the same memory |
| Resolution | Explicit choice (`--agent`, `AGENT_MEMORY_AGENT`, a host-injected token) → the user says "you are X" → the only identity file in the repository → otherwise `ambiguous_agent` with candidates and a last-used hint; the agent asks the user |
| Credentials | **Usable but not exportable, scoped, short-lived, revocable, audited**: a device key pair per (machine, agent) in the OS keystore (on Linux a `0600` key file from P0, the Secret Service from P1b, a TPM from P2), challenge-response in the handshake, short-lived access tokens cached in the kernel keyring (spike S-5) |
| Enrollment | Device-code login approved by the admin; automatic for the same OS user on a local single-user server |
| Admin credentials | Behind a presence check, never held by agents. On Linux the zero-setup default is the **polkit password check**: the person approves in the desktop's dialog with their login password, which stops an agent that does not know the password but not one that knows or learns it (spike S-5). The strong option, recommended on Linux, is a **FIDO2 security key** (a touch, from P2), which the owner can make mandatory. Elsewhere (macOS in the current scope, headless machines without a FIDO2 key) only through the explicit, audited `admin_presence = "none"` opt-in or a server under its own OS user; a host holds a service admin key where its sandbox denies agents |
| HTTP and browsers | The HTTP/JSON API (P3b) takes the same bearer access tokens on every request. The browser UI uses a same-origin, HttpOnly cookie session started with a one-time code from `ui login`, with CSRF protection and a 5-minute window for writes; CORS is off by default (§6.9) |
| Signed builds | Out of the current scope (owner decision, OQ-5): nothing in P0-P1b needs a signed or notarized binary, entitlements or an Apple Developer ID. Secure Enclave keys, Keychain access groups, the signed `agent-memory-auth` helper and Touch ID presence wait for a later "signed builds" milestone (§6.8) |
| Isolation | Real isolation between agents only with a host sandbox plus a broker or injected short-lived per-agent tokens. A same-OS-user agent that can run the CLI can use whatever the CLI can use |

## 2. Roles

### 2.1 The two roles

| Role | Bound to | May | May not |
| --- | --- | --- | --- |
| `agent` | Exactly one `agent_id`, fixed by its credential | Every agent-scoped operation on its own store: the agent verbs (`remember`, `recall`, `about`, `relations`, `reflect`, `forget` of its own memories, sources and people, `check`, `context`, `note`, `watch`, `get`, `list`, `status`), `capture` through harness hooks, `feedback`, `trajectory resolve`, `identity show\|explain\|changes` for itself, `whoami`, `logout` | Read or write another agent's store; write or confirm rules; edit or revert identity; manage agents, devices or tokens; fan out; assert any trust above `agent` |
| `admin` | The server: every agent | Everything: any operation on any agent (as admin, or acting as that agent), rules, identity edits and reverts, `forget` on any store and fanned out, agent lifecycle, enrollment approval, credential issue and revocation, export, import and move, models, maintenance, admin search, the event stream, status | (nothing is withheld) |

Every operation is marked with the role it needs ([interfaces §7](agent-memory-interfaces.md#7-operation-catalogue)).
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
| `agent_id` | The server's stable id for the agent: opaque, at most 128 bytes, generated as `agt_<ulid>` unless the admin chose one when creating the agent. Memory is keyed by it, never by the handle |
| `display_name` | At most 64 characters; informational |
| `server.id` | The server's stable id (`srv_<ulid>`), compared with `HelloOk.server_id` on every connection: a mismatch refuses the connection (`wrong_server`), so a reused address never mixes memories |
| `server.urls` | Tried in order. `unix:default` or `unix:<path>` is used only when that socket exists on this machine and its server id matches; `tls://<host>:<port>` otherwise |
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
- **Last-used hint**: after a call with an explicit choice, the CLI records `{blake3(repository
  root) → handle}` in `<state dir>/agent-memory/last-used.json` (per machine, never committed). It is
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
4. On a local single-user server, from the server's own OS user over the Unix socket, the request is
   approved at once: the agent is created and this machine enrolled. Otherwise it waits for the
   admin's approval, which creates the agent (§6.3).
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
audited**, keeps the admin's power behind a presence check (the user's password, or a FIDO2 touch,
§6.5), and gets real isolation between agents only from a host sandbox (§6.6, §8).

### 6.2 Device keys

One key pair per (machine, agent, server), ECDSA P-256 (the curve TPM 2.0 and, later, the Secure
Enclave support). The private key never leaves its keystore where hardware allows it, never enters
a repository and is never sent anywhere. Everything below works with unsigned builds (owner
decision, OQ-5).

| Platform | Keystore, in order of preference | Exportable? | Usable by |
| --- | --- | --- | --- |
| macOS (unsigned, current scope) | A generic-password item in the login Keychain holding the software key, with an access list naming the `agent-memory` binary; the `0600` file below when the Keychain is unavailable (SSH sessions without an unlocked login Keychain, CI) | Yes, by the CLI itself; any other binary that asks triggers a Keychain prompt the person sees. After an upgrade the new binary must be re-allowed once (the macOS half of spike S-5, paused by the owner, will measure how often) | The listed binary, so any same-user process that runs the CLI |
| Linux with TPM 2.0 (**P2**; `/dev/tpmrm0` usable by the user: on Ubuntu it is `0660 tss:tss`, so the user must be in group `tss`, which the CLI never asks for) | A TPM-resident P-256 key (attributes fixedTPM, fixedParent, sensitiveDataOrigin, userWithAuth, sign; no `authPolicy`) under the persistent SRK `0x81000001`, or under a primary re-derived with `CreatePrimary` from a fixed template recorded in the key's metadata; its wrapped blob in `$XDG_CONFIG_HOME/agent-memory/keys/`. Through the `agent-memory-keys` helper (§6.5), spawned only to sign a renewal; always `/dev/tpmrm0` (the kernel resource manager), never `/dev/tpm0` | No (hardware): `Duplicate` is refused and the blob fails to load on another TPM (S-5, on swtpm) | Any same-user process that can open the TPM device |
| Linux desktop (**P1b**, after a soak test) | Secret Service item (GNOME Keyring, KWallet) through a minimal built-in D-Bus client (no zbus, no libdbus): `plain` session, `Session.Close` before exit, attributes `{application: agent-memory, key: <server id>/<agent id>}`. It ships only after 10,000 fresh-process calls without a daemon abort against gnome-keyring and KWallet: the spike's client made gnome-keyring 46.1 abort, cause not found. It never calls `Unlock`: a locked collection is an error with the hint "unlock your desktop session"; no bus, no provider or a failed store at `login` falls back to the file row, recorded as `protection: file`. Until P1b, Linux desktops use the file row | Yes, to any same-user process while the collection is unlocked | The user's session |
| Fallback, and every Linux machine until the rows above ship (**P0**) | File `0600` in `$XDG_CONFIG_HOME/agent-memory/keys/<server id>/<agent id>.key` (directories `0700`), in the format below | Yes, to any same-user process | The OS user |

- **The key file**: 180 bytes: the magic and format version `AMKEY\x01\x00\x00`, the PKCS#8 length,
  the P-256 PKCS#8 document, and SHA-256 of all of it. Created atomically: an
  `O_CREAT|O_EXCL|O_NOFOLLOW` temporary file in the same directory, `fchmod 0600`, write, `fsync`,
  `renameat2(RENAME_NOREPLACE)`, `fsync` of the directory; **an existing key is never replaced** (a
  rotation renames over it explicitly), and a crash leaves at most a temporary file. Loading
  **refuses** a file whose mode is not `0600`, one owned by another user, a symlink (`O_NOFOLLOW`),
  and a directory that is not the user's and `0700`; a wrong magic, version, length or checksum, or
  a public point that does not match the private scalar, is refused as corrupt. In the light CLI it
  adds 15.6 KB and no crate (`ring` is already linked); loading and signing in a fresh process take
  1.68 / 2.11 ms p50 / p95, the exec floor of the spike's VM.
- `whoami`, `status` and the admin's approval screen show which keystore holds a key and whether it
  is hardware-bound.
- The Linux kernel keyring holds cached access tokens (§6.4), not keys: it does not survive a
  reboot.
- Windows is out of scope for v1. Secure Enclave keys are the signed-builds milestone (§6.8).
- **Spike S-5 (Linux half) settled where each backend lives.** The file keystore and the keyring
  token cache are in the light CLI (+21 KB together, no crate); the Secret Service client will be
  too (+24 KB, no crate, std only) once it passes its soak test. zbus (+50 linked crates, over the
  25-crate budget) and libdbus (eight C libraries) do not fit. TPM support (`tss-esapi`) links
  `libtss2-*` and OpenSSL's `libcrypto`, which the light CLI bans, so it lives in the
  `agent-memory-keys` helper with FIDO2 (§6.5). Fresh-process signing p95: file 2.1 ms, TPM on swtpm
  10.2 ms; hardware TPMs are slower and are measured before a TPM latency is stated.

### 6.3 Enrollment

Device-code login, adapted from the OAuth 2.0 device authorization grant (RFC 8628):

```
 CLI on the new machine                         server                                  admin
 enroll start {agent_id | create {handle, name},
   device_name, platform, public_key, protection} ──▶
                         ◀── {enrollment_id, user_code "WDJB-MJHT", expires_in 600 s, interval 2 s}
 prints: ask the admin to run: agent-memory enrollment approve WDJB-MJHT
                                                         ◀── enrollment approve WDJB-MJHT (admin presence)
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
  a wrong code lock approvals for 5 minutes. Denied and expired requests leave only their audit
  entry.
- An additional admin key (for example a FIDO2 key from P3b) enrolls the same way with target
  `admin_key`; only an existing admin can approve it, and never automatically.
- **Automatic enrollment** (`auth.single_user = true`, the default `agent-memoryd init` proposes for
  a personal machine): a request that arrives on the Unix socket from the server's own OS user (peer
  uid) is approved at once, including `create` for `init`, and audited as `auto`. Over TLS it never
  is, even on loopback, because the peer's OS user is unknown there. It adds no risk beyond §6.1: such
  a caller can read the store files anyway.

### 6.4 Handshake and access tokens

- Every call carries an **access token** in `Hello.auth` (on the HTTP API, in the `Authorization`
  header, §6.9): `amt_<base64url of 32 random bytes>`,
  stored only as a blake3 hash on the server, bound to (server, agent, device, role). Lifetime: 60
  minutes for agents (configurable from 5 minutes to 24 hours), 5 minutes for admins.
- **Getting a token is a challenge-response.**
  - On TLS the challenge is the connection's exporter value (TLS 1.3 exporter, label
    `EXPORTER-agent-memory-auth`, 32 bytes). The client signs the proof's canonical bytes (below)
    with the device key and sends the proof as `Hello.auth.key` (a `KeyProof`).
    The server checks the device, the signature, the time (±120 s) and its own exporter value, and
    returns a token in `HelloOk.grant` while the pipelined call runs: no extra round trip, and a
    captured proof is useless on any other connection.
  - On the Unix socket the server answers `HelloOk.challenge` (32 random bytes) and the client signs
    it in an `Auth` frame: one extra round trip, needed only when a token is renewed.
- **Canonical bytes of a proof** (round 6, protocol gap G7). Concatenated strings are ambiguous at
  field boundaries, so every field is prefixed with its length:

  | # | Field | Encoding |
  | --- | --- | --- |
  | 1 | Label `agent-memory-auth/1` | u16 big-endian length, then ASCII |
  | 2 | `server_id` | u16 length, then UTF-8 |
  | 3 | Binding: the TLS exporter value (TLS) or `HelloOk.challenge` (Unix socket), 32 bytes | u16 length, then the bytes |
  | 4 | `agent_id`, empty for an admin key | u16 length, then UTF-8 |
  | 5 | `credential_id`: the device id (`dev_…`) or the admin key id (`adm_…`) | u16 length, then UTF-8 |
  | 6 | `KeyProof.at` | u64 big-endian Unix milliseconds (fixed, no prefix) |

  The signature is ECDSA P-256 with SHA-256 over these bytes, sent as a fixed 64-byte `r ‖ s`
  (two 32-byte big-endian integers), never DER; any other length is refused. `enroll poll` signs
  (`agent-memory-enroll/1`, `enrollment_id`, `nonce`) the same way with the new device key. The two
  labels keep a proof of one kind from ever being accepted as the other. A FIDO2 admin key (§6.5)
  signs its authenticator data followed by SHA-256 of these bytes, and the proof carries the
  authenticator data.
- Tokens are cached so that ordinary calls need no signature: on macOS in a login-Keychain
  generic-password item (the same access list as the key); on Linux in the kernel **user keyring
  (`@u`)** through raw `add_key`/`keyctl` system calls (+5.2 KB, no crate), with a timeout equal to
  the token's remaining lifetime (`EKEYEXPIRED` means renew). It is never on disk and survives
  logout until reboot, and **every process of the same user can read it**: acceptable under §6.1,
  because a token is scoped to one agent and short-lived. Not the session keyring (each login has
  its own) nor the persistent keyring (nothing gained). Where `add_key` or `keyctl` fail (Docker's
  default seccomp profile returns `EPERM`; other sandboxes may too) or the quota is exhausted
  (`EDQUOT`: 200 keys and 20,000 bytes per user, shared with other applications), the cache is a
  `0600` file under `$XDG_RUNTIME_DIR/agent-memory/` (a tmpfs); without `XDG_RUNTIME_DIR`, there is
  no cache and the CLI renews per call. A user namespace (bubblewrap, rootless containers) has its
  own `@u`, so a sandboxed agent never shares the host's cache.
  There is no TLS session resumption: every connection does a full TLS 1.3 handshake (spike S-1).
- An expired or revoked token answers `unauthenticated`; the CLI renews once with the device key and
  retries the call with the same idempotency key. A token is valid while the server's clock is
  before `expires_at`; at `expires_at` it has expired. The server reads time through the engine's
  `Clock` port, so the bench tests expiry on its virtual clock.
- Tokens are never logged. `ops_log.caller` records the credential id (`dev_…`, `tok_…`, `adm_…`).

### 6.5 Admin credentials

| Kind | Held where | Presence | For |
| --- | --- | --- | --- |
| Person admin, Linux, at the server machine (the zero-setup default) | No key: each admin token on the Unix socket is authorized by the **polkit password check** (below) | The user's login password, typed into the desktop's polkit dialog | The owner in a local graphical session |
| Person admin with a FIDO2 security key (**P2**; recommended on Linux) | A FIDO2 credential on a security key (a hardware passkey, USB or NFC), added with `admin key add --kind fido2` or enrolled as an admin key; used through the `agent-memory-keys` helper | A touch on the key for every admin token (CTAP2 user presence) | The owner on the server machine, or on another enrolled machine over TLS: also headless and remote servers |
| Service admin (hosts) | A P-256 key file `0600` in the host's private directory, created by `agent-memoryd init --service-admin <path>` or `admin key add --kind service` | None: a service | Agentic Org and other hosts. Protected by the host's sandbox (§8), not by agent-memory |
| Unprotected admin (explicit opt-in) | A P-256 key in the login Keychain (macOS) or a `0600` key file in the user's configuration directory, with `auth.admin_presence = "none"` | None | Machines without a presence mechanism that accept the risk: **macOS in the current scope**, Linux outside a local graphical session without a FIDO2 key. `status` warns `admin_unprotected`, and the audit flags every admin change `unprotected`. `agent-memoryd init` never chooses it silently: on such a machine it explains the risk and asks the person to type the opt-in, or to run the server under its own OS user |

**The polkit password check (Linux, zero setup).** It proves that someone who knows the user's
login password approved the request, nothing more. It stops an agent that does not know the
password: a wrong password is refused. It does **not** stop a same-user process that knows or
learns it (typed into its terminal, found in its context or files, or phished with its own
prompt): such a process can register an authentication agent for the admin client
(`pkttyagent --process <pid>` on a pty it drives, or its own D-Bus agent), which takes the prompt
away from the desktop's dialog, and answer it; with an empty password (`pam_unix nullok`, Ubuntu's
default) it needs no input at all. Spike S-5 measured all of this on polkit 124, also inside a real
logind session. It is a knowledge check, not proof that a human is present. The server applies it
under these rules:

- **Subject**: the admin client's process, from the Unix socket's peer: `{pidfd}` from
  `SO_PEERPIDFD` (Linux ≥ 6.5) on polkit ≥ 124, else `{pid, start-time, uid}`, never a bare pid;
  `CheckAuthorization(subject, "dev.agent-memory.admin", {}, AllowUserInteraction)`.
- **Only in a local graphical session**: the peer's logind session must be `Remote=no`,
  `Active=yes` and of type `wayland` or `x11`, so the prompt is the desktop's dialog, never a
  terminal. Elsewhere (SSH, a tty, containers, no logind) there is no polkit presence: a FIDO2 key,
  the server under its own OS user, or the opt-in applies, else admin operations are refused.
- **Never the session subject** (`unix-session`): it would route the prompt to the session's agent
  only, but polkitd 124 aborts on it (an upstream bug, present in master; reporting it is a
  follow-up). Revisit when polkit is fixed, and then only for Wayland: on X11 any client can inject
  input into the dialog.
- **Action defaults** `allow_any = no`, `allow_inactive = no`, `allow_active = auth_self`; never an
  `auth_*_keep` default; agent-memory ships no `org.freedesktop.policykit.imply` naming its action.
  The 5-minute admin token, bound to the connection that asked, is the only reuse.
- **The CLI never registers a polkit authentication agent** (no `pkttyagent`, no internal text
  agent) **and never reads a password from a terminal.** Its admin error text and the user docs
  say: "approve in your desktop's dialog; never type your password into an agent's terminal or
  chat".
- **The admin client sets `PR_SET_DUMPABLE=0`** before it holds an admin token, so another
  same-user process can neither read the token from `/proc/<pid>/mem` nor ptrace the client
  (measured).
- **Self-checks** in `status` and `agent-memoryd init`: a non-interactive check of a fresh subject
  that comes back authorized means a rule or an `imply` grants admin without presence (warning
  `admin_presence_bypassed`); an empty password (`passwd -S` shows `NP`) is treated as no presence
  (`admin_presence_weak`); a locked password makes the polkit check impossible
  (`admin_presence_unavailable`).
- **Server under its own OS user**: the action's `org.freedesktop.policykit.owner` annotation must
  name the server's user (an optional root step at install writes it); without it polkit refuses
  to check another user's processes. With it the dialog also names the operation
  (`agent-memory admin: agent delete backend`); a per-user server's packaged action shows a fixed
  message ("agent-memory: approve an administrative operation you started").

**FIDO2 strong presence (P2; the strong opt-in, recommended on Linux).** A FIDO2 security key (a
hardware passkey, CTAP2 over USB or NFC) gives a touch that no pty, no knowledge of a password and
no same-user process can supply. To get an admin token, the `agent-memory-keys` helper asks the key
for an assertion with user presence required, for the relying party `agent-memory:<server id>`,
over the SHA-256 of the proof's canonical bytes (§6.4: label, server id, TLS exporter or Unix-socket
challenge, credential id, time). The `KeyProof` carries the authenticator data; the server checks
the signature, the user-presence flag, the relying-party hash and that the signature counter
increased. A PIN (user verification) is not required: possession and a touch are the factor. FIDO2
works on the server machine and remotely over TLS, so headless and remote servers get real presence
too. Phone passkeys over the hybrid (Bluetooth) transport are not supported in v1.

- **The owner can make it mandatory**: `auth.admin_presence = "fido2"` refuses the polkit check and
  the opt-in for person admins (service admin keys are unaffected).
- **Where the code lives**: CTAP2 needs a USB HID transport and a CBOR codec, and the mature
  implementation, libfido2 (the library OpenSSH uses), is a C library. The light agent CLI stays
  small and free of C libraries, so FIDO2 shares the **`agent-memory-keys` helper** with the TPM
  keystore (§6.2). The light CLI spawns it only for admin commands and token renewals, never on an
  ordinary call; the closure test keeps CTAP, HID and TPM libraries out of the light CLI.
- **Phase P2**, pulled forward from P3b: the helper is built in P2 for the TPM keystore anyway, so
  FIDO2 costs no new binary, packaging or spawning protocol, and Linux owners get real presence a
  phase earlier. Remote administration with it needs only the TLS path, which exists from P1a.
- On macOS the helper needs no signing either; whether it also ships there is decided with the
  macOS half of S-5, paused by the owner.

- Admin tokens are never cached on disk. Each admin command asks for presence once (where presence
  exists) and holds a 5-minute token in non-dumpable memory; `agent-memory shell --admin` keeps one
  for an interactive session.
- With no presence mechanism and no opt-in, admin operations are refused (`forbidden`) with the fix:
  approve in a local graphical session, use a FIDO2 key, run the server under its own OS user, or
  opt in.
- The audit records the presence method of every admin token and operation: `polkit-password`,
  `fido2`, `service` (a host's service key) or `unprotected` (the opt-in); `touch-id` comes with
  signed builds (§6.8).
- This replaces the round-3 terminal confirmation and `principal_unverified` semantics (AM-ADR-31 is
  superseded by AM-ADR-40); round 8 corrected the earlier claim that a pty cannot answer the polkit
  dialog (AM-ADR-58). On macOS in the current scope there is no presence check: admin operations are
  refused unless the person opted in, which the audit records.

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
- `auth_log` in the registry records: enrollment requested, approved (by which admin credential and
  presence method), approved automatically, denied, expired; tokens issued, renewed, revoked; failed
  proofs (aggregated per source address per minute); every admin operation with its presence method
  (`polkit-password`, `fido2`, `service`, `unprotected`; `touch-id` with signed builds).
  It never contains a token, key or signature, and is kept one year.

### 6.8 Later milestone: signed builds

Out of the current scope by owner decision (OQ-5, AM-ADR-43); nothing in P0, P1a or P1b depends on
it. When the owner schedules it, a signed and notarized macOS release (Developer ID, an
application-identifier entitlement, a Keychain access group) adds:

| Addition | Effect |
| --- | --- |
| Secure Enclave device keys in the release's Keychain access group | Non-exportable agent keys on Macs (keystore `secure_enclave`) |
| The signed helper `agent-memory-auth` | Holds Secure Enclave keys if the CLI binary cannot carry the entitlement |
| A Secure Enclave admin key with the `userPresence` access control | Touch ID or the login password for every admin token, so macOS gets admin presence and leaves the opt-in |

The identity file, the protocol (`KeyProtection.SECURE_ENCLAVE` is already defined), enrollment and
the threat model need no change; machines re-enroll with `agent-memory login` to move to the new
keystore. The FIDO2 presence of §6.5 needs no signed build.

### 6.9 HTTP clients and browser sessions

The HTTP/JSON API (P3b, [server and CLI §4.5](agent-memory-server-and-cli.md#45-httpjson-api-p3b))
adds no credential and no role.

- **Bearer tokens.** Every request carries `Authorization: Bearer amt_…`, checked as in §6.4 (hash
  lookup, expiry, revocation on every request); the token decides the role and the agent. HTTP has
  no handshake, so a client gets its token over the AMP frame (device proof, admin presence, a
  service admin key) or is handed one (`token issue`, as for sandboxed agents in §6.6). Key proofs
  over HTTP are not offered in v1; a challenge-signed exchange like the Unix socket's can be added
  later without changing the token model. Tokens never travel in URLs.
- **The browser UI** (when `agent-memoryd` serves the v2 UI itself at `/ui/`) is an admin client,
  and it never holds a bearer token:
  1. The admin runs `agent-memory ui login`, with presence as for every admin command. The
     operation mints a **one-time login code** (32 random bytes, single use, valid 60 s, stored as a
     hash, bound to the admin credential that asked) and returns `https://<server>/ui/#login=<code>`.
     The CLI opens it in the default browser, or prints it.
  2. The page reads the code from the URL fragment, which browsers never send to the server, so it
     stays out of request logs and `Referer`; it removes it from the address bar and posts it to
     `POST /ui/login`.
  3. The server answers with the session cookie `__Host-am_session` (`Secure`, `HttpOnly`,
     `SameSite=Strict`, `Path=/`, no `Domain`; 32 random bytes, stored as a hash) and a CSRF token
     in the body. The session ends after 30 minutes idle, 8 hours in all, at `POST /ui/logout`, or
     when the admin credential that started it is revoked.
  4. Every API request from the page sends the CSRF token in the `X-AM-CSRF` header, and the server
     also requires `Origin` to be its own origin (or `Sec-Fetch-Site: same-origin` when `Origin` is
     absent). The `GET` stream routes, which `EventSource` uses, accept the cookie only for
     same-origin requests.
  5. **Writes need a recent login**: the session reads for its whole life, but a write more than 5
     minutes after its login answers 403 (`forbidden`, hint: `agent-memory ui login`), so a browser
     session never holds more write power than a 5-minute admin token.
  6. The page sets a strict Content Security Policy (`default-src 'self'`, no inline script,
     `frame-ancestors 'none'`) and renders memory text as text, never as HTML: memories hold
     untrusted content.

  Why a cookie and not a short-lived bearer token in the page's memory: the UI displays untrusted
  memory text, so script injection is the main risk, and an `HttpOnly` cookie cannot be read or
  carried away by script, while a bearer in JavaScript can be copied out and used elsewhere until it
  expires. Cross-site request forgery, the cookie's own risk, is closed by `SameSite=Strict`, the
  CSRF header and the origin check together. `EventSource` cannot send an `Authorization` header but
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
- `auth_log` records UI logins (with the admin credential and its presence method), logouts,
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
| `agent move --to <server>` | Export, import on the target server with the same agent id, archive here; returns the new `server` block for the identity file |
| `agent detach`, `agent attach` | File-level move between data roots of the embedded backend |
| `enrollment list\|approve\|deny` | Device-code approvals (§6.3) |
| `device list\|revoke` | Device credentials per agent |
| `token issue\|list\|revoke` | Short-lived agent tokens for hosts (§6.6) |
| `admin key add\|list\|revoke` | Admin credentials: FIDO2 keys for person admins and service keys for hosts (§6.5) |
| `tls rotate` | Rotates the server's TLS key; returns the pins for identity files |
| `ui login` | A one-time login code and URL for the browser UI (§6.9, P3b) |
| `status` | Server, stores, model state and download progress, pipeline depth, warnings |

## 8. Threat model

| Mode | Protects against | Does not protect against |
| --- | --- | --- |
| **Standalone, single user**: server and agents run as you; Unix socket and loopback TLS | Accidental mixing of agents (identity files, fail-closed resolution, server id and pin checks); secrets in repositories (identity files hold none); key theft by copying files to another machine where keys are hardware-bound (TPM); a stolen token beyond its lifetime (≤ 60 min) and after revocation; other OS users (file modes, peer uid, TLS); the network (loopback by default, TLS 1.3, pinned key); admin operations by agents that do not know the user's password, in a local graphical session (the polkit password check), and by any same-user process where a FIDO2 key is required (a touch); reads of an admin token from the admin client's memory by other same-user processes (`PR_SET_DUMPABLE=0`); injected instructions in memory text (the fence) and poisoning of rules and identity (trust rules) | **A hostile agent running as you**: it can use any agent's credentials through the CLI (`--agent`), read the store files directly, read Secret Service or file keys and the cached tokens (kernel keyring or runtime file; scoped and short-lived, §6.1), edit the configuration or stop the server. With the polkit password check: **admin operations by a same-user agent that knows or learns the user's password** (typed into its terminal, in its context or files, phished with its own prompt or authentication agent), **or with no input when the password is empty**; on X11, input injected into the dialog by any client. Admin operations when presence is unavailable and `admin_presence = "none"` was chosen. Root or a ptrace-capable process reading the admin client's memory |
| **Standalone on unsigned macOS** (the current scope): as above, with keys in the login Keychain and no presence check | Everything in the row above that does not need presence or hardware keys; keys never in plain files while the login Keychain is available, and a binary other than `agent-memory` that reads a key triggers a Keychain prompt the person sees; every admin change is audited, and flagged `unprotected` under the opt-in | Everything in the row above, plus: **admin operations by a same-user agent** once the person opted in (`admin_presence = "none"`), because nothing asks for presence; key export by a process that runs the `agent-memory` binary itself (software keys); a copied Keychain on another machine once its password is known. Secure Enclave keys and Touch ID come with the signed-builds milestone (§6.8). Running the server under its own OS user keeps admin operations away from agents without signing |
| **Standalone, server under its own OS user** (or on another machine); agents run as you | Everything above, plus: agents cannot read the store files, the server's keys or the admin credential; admin operations need presence (a FIDO2 touch, or the polkit password check, which needs the action's `owner` annotation for the server's user and keeps its password caveat) or the server's OS user | Agents running as the same OS user can still use one another's device keys through the CLI (they share one keystore). Isolation between them needs separate OS users or a host sandbox |
| **Host-sandboxed** (Agentic Org): agents in sandboxes that deny the server's private directory, its Unix socket and the host's admin key; agents reach the server over TLS with injected per-agent tokens, or through the host's broker | One agent reading or writing another's memory; agents performing admin operations; exfiltration of long-lived credentials (an agent holds at most its own short-lived token); everything in the first row | The agent's use of its own memory (by design); a compromised host (it is an admin); a sandbox escape; misuse of the agent's own token during its lifetime (limited to its own memory) |
| **Browser UI** (P3b): the v2 UI served by `agent-memoryd`, a cookie session started from `ui login` | Script on the page reading the credential (`HttpOnly`); cross-site request forgery (`SameSite=Strict`, CSRF header, origin check); other sites calling the API (CORS off by default); a long-lived browser session making changes (5-minute write window after login); codes in logs (fragment, single use, 60 s) | A compromised browser or OS account; injected script acting while the page is open, within the session's rights and write window; a person who clicks through a certificate warning on a network address |
| **Shared or remote server**: TLS on a network address; machines enrolled by the admin | Network attackers (TLS 1.3 only, pinned key, no plaintext listener); unenrolled machines (admin-approved device code plus proof of key possession); stolen tokens (short-lived, renewal needs the device key, revocable); stolen identity files (no secrets) | A compromised enrolled machine (it can use its agents until revoked); an admin who approves the wrong code (the approval shows device, platform, key protection and address); denial of service beyond the rate limits |

## 9. Server-side records

| Record | Where | Holds |
| --- | --- | --- |
| Server identity | `<data root>/server/`: `server_id`, TLS keys (current and next), `0600` | Created by `agent-memoryd init`; `tls rotate` (admin) promotes the next key and creates a new next |
| `devices` | Registry ([storage §7.5](agent-memory-storage.md#75-registry-ddl-registrydb)) | Device id, agent id, public key, protection, name, platform, enrolled by, state |
| `enrollments` | Registry | Pending device-code requests (hashed user code, public key, requested agent or creation, expiry) |
| `access_tokens` | Registry | Token hash, credential, agent, role, expiry, revocation |
| `admin_credentials` | Registry | Admin credential id, kind (`fido2`, `polkit`, `service`, `unprotected`), public key (and the FIDO2 credential id), state |
| `ui_sessions` | Registry (P3b) | Browser UI login codes and cookie sessions as hashes, the CSRF token's hash, the admin credential that started them, login, last use and expiry (§6.9) |
| `auth_log` | Registry | §6.7 |

## 10. Acceptance tests

| Id | Test |
| --- | --- |
| AC-1 | Identity file: the schema refuses unknown fields; a file with a token or key pattern fails the shipped `gitleaks` rule; `handle` must equal the directory name |
| AC-2 | Resolution: each rule of §4 in order; a host token beats `--agent` naming another agent (`forbidden`, raised by the light CLI before any call; the server answers `not_found` for another agent); two files without a choice → `ambiguous_agent` with both candidates and the last-used hint, and nothing is called on the server |
| AC-3 | Transfer: the same identity file on a second machine (or container) logs in and reads the memory written from the first; a file whose `server.id` differs from the server's → `wrong_server` |
| AC-4 | TLS pinning: a server key that matches no pin is refused before `Hello` is sent; rotation with a `next` pin works without editing the file |
| AC-5 | Automatic enrollment only on the Unix socket from the server's OS user with `single_user = true`; never over TLS, loopback included |
| AC-6 | Device code: approve, deny, expiry, single use, lockout after five wrong codes; `enroll poll` without a valid signature never returns a device |
| AC-7 | Challenge-response: a device proof replayed on another TLS connection fails; a stale timestamp fails; a revoked device cannot renew; a proof whose bytes shift a field boundary (same concatenation, different fields) fails; a DER or other non-64-byte signature is refused; an enroll-poll signature is never accepted as an auth proof |
| AC-8 | Tokens: expiry, renewal once and retry with the same idempotency key (no duplicate write); revocation effective on the next call; tokens never appear in logs, `ops_log` or exports |
| AC-9 | Roles: an agent credential cannot call any admin operation, cannot name another agent (`not_found`) and cannot assert trust above `agent`; an admin connection with `act_as = AGENT` writes at `agent` trust into that agent only |
| AC-10 | Admin presence. On Linux (P1a), the polkit password check **cannot be answered without the user's password**: in a local graphical session a wrong password through any authentication agent, a pty-driven text agent included, yields no admin token; outside one (SSH, tty, container, no logind) admin operations are refused unless a FIDO2 key, the server under its own OS user or the opt-in applies; **the CLI never registers an authentication agent and never reads a password from a terminal**; a rule or `imply` that pre-authorizes the action makes `status` warn `admin_presence_bypassed`, and **an empty password is flagged** `admin_presence_weak` and treated as no presence; the check never uses a `unix-session` subject; the admin client is non-dumpable while it holds a token; the audit records `polkit-password`. The graphical part needs a desktop VM (GNOME on Wayland with logind) in CI, not a container. On macOS (unsigned, current scope) and on machines without presence, admin operations are refused until `admin_presence = "none"` is set, then succeed and are flagged `unprotected` in the audit, and `status` warns `admin_unprotected`; `agent-memoryd init` never sets the opt-in without the person typing it |
| AC-11 | Keystores: the `0600` key file (P0) refuses group- or world-readable files, other owners, symlinks and directories that are not `0700`, never replaces an existing key, and detects bit flips, truncation and a public point that does not match; the Secret Service path (P1b) never prompts, falls back to the file when there is no bus, no service or a locked collection at login, and passes its soak test (10,000 fresh-process calls without a daemon abort, gnome-keyring and KWallet); with a TPM (P2, through the helper) `Duplicate` is refused and the blob fails to load on another TPM; on macOS (unsigned) the key is a login-Keychain item that another binary cannot read without a Keychain prompt, with the `0600` file fallback when the Keychain is unavailable; `whoami` reports the protection. No test needs a signed binary |
| AC-12 | Host tokens: an injected token is bound to one agent; `AGENT_MEMORY_TOKEN_FILE` rotation is picked up by the next call; an expired injected token answers `unauthenticated` with a hint for the host |
| AC-13 | Audit: every enrollment, approval, token issue, renewal, revocation and admin operation has its `auth_log` entry with credential and presence method (`polkit-password`, `fido2`, `service`, `unprotected`) |
| AC-14 | `logout` deletes the local key and tokens and revokes the device; `agent delete` revokes every credential of the agent |
| AC-15 | HTTP and browser (P3b): a bearer token gives the same role and agent as on the frame; a token in a URL is refused; the `ui login` code works once, within 60 s, from the fragment; the cookie is `__Host-`, `Secure`, `HttpOnly`, `SameSite=Strict`; a request without the CSRF header or with a foreign `Origin` gets 403; a write more than 5 minutes after login gets 403; idle and absolute expiry; revoking the admin credential ends its sessions; CORS refuses unlisted origins and never allows credentials |
| AC-16 | Token cache (P1a, Linux): tokens go to the `@u` keyring with a timeout equal to their remaining lifetime, and `EKEYEXPIRED` triggers a renewal; under Docker's default seccomp profile (`EPERM`) and on `EDQUOT` the cache falls back to the `$XDG_RUNTIME_DIR` file, and without `XDG_RUNTIME_DIR` to no cache (renew per call); another OS user cannot read a cached token; nothing is written to persistent storage |
| AC-17 | FIDO2 presence (P2): an admin token through a FIDO2 key needs a touch: an assertion without the user-presence flag, for another relying party, over another TLS exporter or challenge, or with a signature counter that did not increase is refused; with `admin_presence = "fido2"` the polkit check and the opt-in are refused for person admins; the audit records `fido2`; the closure test finds no CTAP, HID or TPM library in the light CLI |
