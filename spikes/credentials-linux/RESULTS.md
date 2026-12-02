# Spike S-5, Linux half: credentials, keystores and admin presence

Date: 2026-12-02. Code: this folder (a standalone Cargo workspace; `target/` and `run/` are
git-ignored; every key, password, keystore and TPM state is generated at run time under `run/`).
Scope: the Linux rows of [access §6.2](../../docs/agent-memory-access.md#62-device-keys), the kernel
keyring token cache of §6.4, and polkit admin presence of §6.5. The macOS half is paused by the owner
and not covered here.

Decision rule (implementation plan, S-5): every Linux platform row of access §6.2 works unsigned or
is moved to a later phase; signing latency ≤ 100 ms; polkit presence cannot be answered through a pty.

## Summary

| Item | Verdict |
| --- | --- |
| 1. `0600` file keystore | **Works, P0, in the light CLI.** +15.6 KB and 0 crates (ring is already linked). Create is atomic and never overwrites; loads refuse group/world-readable files, foreign owners, symlinks and non-`0700` directories; every corruption tried is detected. Load + sign of a 32-byte challenge in a fresh CLI process: **1.68 / 2.11 ms** p50 / p95, the same as the exec floor (1.64 / 2.12 ms); the keystore work itself is ~0.15 ms |
| 2. Kernel keyring token cache | **Works, P1a, in the light CLI, with a file fallback.** Raw `add_key`/`keyctl` through libc: +5.2 KB, 0 crates. Use the **`user` keyring (`@u`)** with a timeout. Any process of the same OS user can read the token (shown); other users cannot. It survives new login sessions and logout, not a reboot. **Blocked (EPERM) by Docker's default seccomp profile**, and a new user namespace gets its own `@u`, so sandboxes need the `$XDG_RUNTIME_DIR` file. Fetch in a fresh process: **1.53 / 1.98 ms** (store 1.51 / 1.99 ms), within noise of the exec floor; the syscalls take ~33 µs |
| 3. Secret Service | **Works; fits the light CLI only with a hand-written D-Bus client** (+24.3 KB, 0 crates, std only, ~400 lines), **but that client made gnome-keyring 46.1 abort** after ~80 calls (~1,000 with `Session.Close`), which zbus, libdbus and libsecret never did in 1,500 calls each; cause not found. Ship it only after a soak test against gnome-keyring and KWallet: **P1b**, the file keystore covering Linux desktops in P1a (on Linux the Secret Service adds only encryption at rest; a same-user agent reads both). zbus (`secret-service` 6.0.0) adds **50 linked crates and 0.88 MB** (67 linked in all, async runtime, mandatory RustCrypto session crypto): helper-only, and not worth a helper. libdbus (`dbus-secret-service`) adds 3 crates and 0.29 MB but links `libdbus-1`, `libsystemd`, `libgcrypt` and five more C libraries. A locked collection fails in 5-12 ms without a prompt; no bus or no provider fails in 4-24 ms (fall back to the file). Fetch + sign in a fresh process: **4.5-5.1 ms p50** (n = 10 only: every ≥ 200-run batch was cut short by the daemon aborting, §4.1) |
| 4. TPM 2.0 | **Works on swtpm; must be a helper; P2 as planned.** Non-exportable P-256 key (`fixedtpm|fixedparent|sensitivedataorigin|userwithauth|sign`): Duplicate refused, the blob fails its integrity check on another TPM. tss-esapi 7.7.0 adds **23 crates and 1.25 MB** and links `libtss2-*` **and `libcrypto` (OpenSSL, banned in the light CLI)**. Load + sign + flush on swtpm: **8.2 / 10.2 ms** (helper alone 7.8 / 9.9 ms; with `CreatePrimary` 8.9 / 11.4 ms). Hardware TPM latency is not measured here. On Ubuntu `/dev/tpmrm0` is `0660 tss:tss`: an ordinary user cannot open it |
| 5. polkit admin presence | **The rule "polkit presence cannot be answered through a pty" fails as stated.** A same-user process registered `pkttyagent` (or its own D-Bus agent) for the admin client's process, drove it through a pty and got the server's `CheckAuthorization` **authorized** with the user's password; with an empty password (`pam_unix nullok`, Ubuntu's default) it was authorized **with no input at all**. Repeated in a real logind session (systemd-nspawn): the attacker's process-scoped agent **takes the prompt away from the session's agent** (the desktop's role). The one subject that would route the prompt only to the session's agent, `unix-session`, **crashes polkitd 124** (assertion, SIGABRT; present in upstream master). So on current polkit, presence is a *knowledge* check of the user's password, not a pty-proof presence check. §3.5 has the details |

Decision rule:

| Clause | Result |
| --- | --- |
| Every Linux row of §6.2 works unsigned or moves | ✅ File (P0) and the kernel keyring cache (P1a, with fallback) work in the light CLI. Secret Service works unsigned with every client, but the only one that fits the light CLI destabilised gnome-keyring: moves to P1b behind a soak test. TPM works but needs a helper binary: P2, as the plan already says for AC-11 |
| Signing latency ≤ 100 ms | ✅ Fresh-process p95: file 2.1 ms, Secret Service ≤ 11 ms (largest of 10 runs per client; ≥ 200-run batches failed, §4.1), TPM on swtpm 10.2 ms. Hardware TPMs are slower and unmeasured here |
| polkit presence cannot be answered through a pty | ❌ With every subject polkit 124 can check (process, bus name), a same-user process answers through a pty given the password, and with no input given an empty password. ✅ only in the weaker form "**not without the user's password**" (wrong password refused, measured). The session subject that could close the gap crashes polkitd. The rule must change (§5) |

## 1. What was built

| Part | What | Where |
| --- | --- | --- |
| Light CLI baseline | The S-1 light CLI (`amc`: AMP frame over TLS 1.3, rustls + ring, pinned key), linked by path and rebuilt here as `lc-base` (1,187,648 B; S-1 measured 1,184,328 B for the same code; the 3 KB is the keystore dispatch stub). Each keystore is added to this binary, so size and crate deltas are against the real light CLI | `lc/src/lib.rs`, `lc/src/bin/lc-*.rs` |
| File keystore | P-256 (ring), versioned file with a SHA-256 trailer, `0600` file in `0700` directories, `O_EXCL` temp file, fsync, `renameat2(RENAME_NOREPLACE)`, directory fsync; StrictModes-style load checks | `lc/src/filekeys.rs` |
| Kernel keyring | `add_key(2)`, `keyctl(2)` (`SEARCH`, `READ`, `SET_TIMEOUT`, `INVALIDATE`, `GET_PERSISTENT`) through `libc::syscall`; the same through `linux-keyutils` 0.2.6 | `lc/src/keyring.rs` |
| Secret Service | Three clients with the same commands: `secret-service` 6.0.0 (zbus 6.6.0, blocking API), `dbus-secret-service` 4.2.0 (libdbus), and a hand-written D-Bus client over `std` (SASL EXTERNAL, `Hello`, marshalling for the 6 calls used, "plain" session) | `lc/src/ss.rs`, `lc/src/dbus_raw.rs` |
| TPM | tss-esapi 7.7.0: create under the persistent primary `0x81000001`, load the wrapped blob + sign + flush, or re-derive the primary with `CreatePrimary` first; a Duplicate attempt | `lc/src/tpm.rs` |
| Helpers | The same keystore code without the CLI (`ks-*`), i.e. what a helper binary would be | `lc/src/bin/ks-*.rs` |
| Harness | `credbench lat`: fresh process per call (spawn → `wait4`), every spec once per round (interleaved), 1-minute load gate < 1.5, batch redone when other processes use > 5 % of the CPU (the keystore servers swtpm, gnome-keyring-daemon and dbus-daemon are not counted as other), optional phase trace (`AM_TRACE`); `credbench verify` checks every signature with ring | `bench/src/main.rs` |
| polkit probe | An attacker running as the owner's OS user: starts a stand-in admin client, registers `pkttyagent` on a pty it drives (or its own D-Bus authentication agent that runs `polkit-agent-helper-1`), triggers the server-side check, answers the prompt; registration, `_keep`, `pkexec`, server-under-its-own-user and memory-read probes | `polkit/probe.py`, `polkit/memread.py`, `polkit/dev.agent-memory.admin.policy` |
| logind probe | The same attacker inside a real logind session (`systemd-nspawn` container booted from this VM's `/usr` and a copy of `/etc`), against a session-scoped agent standing in for the desktop's; the `unix-session` subject check | `polkit/session_probe.py`, `polkit/session_agent.py`, `scripts/logind-nspawn.sh` |
| Scripts | `build.sh` (sizes, crate counts, libraries), `bench.sh`, `file-tests.sh`, `keyring-tests.sh`, `polkit-setup.sh`, `logind-nspawn.sh`, `ss-session.sh`, `ss-tests.sh`, `tpm-setup.sh`, `tpm-tests.sh`; `polkit/session-noactivation.conf` (a session-bus config without service directories) | `scripts/` |
| Data | Every transcript quoted below | `results/` |

All crates are pinned with `=`; `Cargo.lock` is kept.

## 2. Method and environment

| | |
| --- | --- |
| Machine | Firecracker VM (its own kernel, not a Docker container), 4 vCPUs (Intel Xeon @ 2.30 GHz), Linux 6.18.44, Ubuntu 24.04.5 userland. **No systemd as PID 1, so no logind and no login sessions.** No TPM device (`CONFIG_TCG_TPM` off, no CUSE, no vtpm proxy). No Yama LSM (`ptrace_scope` absent) |
| Toolchain | rustc and cargo 1.97.0, profile `rel-z` as in S-1 (`opt-level = "z"`, fat LTO, 1 codegen unit, `panic = "abort"`, stripped) |
| Crates | ring 0.17.14, libc 0.2.191, linux-keyutils 0.2.6, secret-service 6.0.0 (zbus 6.6.0), dbus-secret-service 4.2.0 (dbus 0.9.12, libdbus-sys 0.2.7), tss-esapi 7.7.0 (tss-esapi-sys 0.6.0); S-1's rustls 0.23.46, prost 0.14.6, lexopt 0.3.2 |
| System packages | polkitd and pkexec 124-2ubuntu1.24.04.4, dbus 1.14.10, gnome-keyring 46.1, libsecret-tools 0.21.4, swtpm 0.7.3, tpm2-tools 5.6, tpm2-tss (libtss2-esys) 4.0.1, keyutils 1.6.3, Docker 29.9.3 (cgroup v1, seccomp on) |
| Users | `amowner` (the human owner, also runs the server and the "agent"; in group `sudo`), `amsvc` (a server under its own OS user), `amother`. Passwords: 16 characters from 12 random bytes, generated at setup into `run/*.pw` (git-ignored). The pre-existing `ubuntu` user is also in `sudo` |
| polkit | System bus (`dbus-daemon --system`) and `polkitd --no-debug` started by hand. Because no process is in a logind session, **every check uses the action's `<allow_any>`**; the test actions set all three defaults to the value under test. For sessions: a `systemd-nspawn` container (systemd 255 as PID 1, logind, polkit 124 as a service) |
| Latency method | As S-1: fresh process per call, spawn → `wait4`, stdout to `/dev/null`, 300 interleaved rounds after 20 warm-up rounds, nearest-rank percentiles, plus a traced pass for the phase breakdown. Load gate: each batch starts at a 1-minute load average < 1.5 (recorded per batch in `results/lat.tsv`) |
| Load | Other agents' jobs (embedding runs, a headless Chromium, a Rust build) ran on this VM during the spike; the harness waited for them (§6) |

## 3. Results

### 3.1 The `0600` file keystore

Layout: `$XDG_CONFIG_HOME/agent-memory/keys/<server id>/<agent id>.key`, 180 bytes: magic and
format version (`AMKEY\x01\x00\x00`), the PKCS#8 length, ring's 138-byte P-256 PKCS#8 document,
SHA-256 of all of it. Functional results (`scripts/file-tests.sh`, `results/file-tests.txt`):

| Case | Outcome |
| --- | --- |
| Create with umask 022 | file `0600`, directories `0700` (mode set explicitly with `fchmod`; `DirBuilder` with `0700`) |
| Signature from the stored key | verifies with ring |
| Create again at the same path | refused (`renameat2(RENAME_NOREPLACE)`): a key is never silently replaced; no temporary file left behind |
| Load a `0640` key | refused: `unsafe permissions: mode 640, want 0600` |
| Create in an existing `0755` directory | refused: the leaf directory must be ours and `0700` |
| Load through a symlink | refused (`O_NOFOLLOW`, ELOOP) |
| One bit flipped in the private key / in the checksum | `checksum mismatch` |
| Truncated by 10 bytes; empty file | `length mismatch`; `truncated` |
| Unknown format version; bad magic | refused with that reason |
| Self-consistent file (valid checksum) whose public point does not match the private scalar | ring rejects it (`InconsistentComponents`) |

Atomic write: `O_CREAT|O_EXCL|O_NOFOLLOW` temporary file `.<name>.tmp.<pid>` in the same
directory, `fchmod 0600`, write, `fsync`, `renameat2` (no-replace for create, plain rename for a
later rotation), `fsync` of the directory. A crash leaves at most a temporary file, never a partial
key.

Exportable: yes, by design (any same-user process can read the file). Cost and latency: §4.

### 3.2 The kernel keyring as the token cache

Transcript: `results/keyring-tests.txt` (`scripts/keyring-tests.sh`).

| Question | Finding |
| --- | --- |
| Which keyring | **`@u` (user keyring)**. Put from one process, read from a new login session (`su -l`, which runs `pam_keyinit force revoke` and so gets a new session keyring): found. `@s` (session): not found from the new session (each login, terminal or `pam_keyinit` session has its own, so tokens are not shared and each session renews). `@us` (user-session): `EACCES` from a `pam_keyinit` session. `persistent` (`KEYCTL_GET_PERSISTENT`): works like `@u` but adds a 3-day expiry from last use and needs `CONFIG_PERSISTENT_KEYRINGS`; nothing gained |
| Timeout | `KEYCTL_SET_TIMEOUT` = the token's remaining lifetime. TTL 2 s: read at once OK; after 3 s `EKEYEXPIRED` (os error 127). The CLI treats that as "renew" |
| New shell, new login session | Found (`@u` is per user, not per session) |
| Logout | With every `amowner` process gone, a new login still finds the `@u` and persistent tokens: on this kernel (6.18) the user keyring outlives the user's last process. (Older kernels freed it with the last process; check the oldest supported kernel.) A reboot clears it: never on disk |
| Another process of the same user | **Reads it**: `keyctl show @u` lists `user: am:srv1:agt-u`, `keyctl print <id>` prints the token. This is expected under access §6.1: the token is scoped to one agent and short-lived |
| Another user | `keyctl print <id>`: `Permission denied`; search of its own `@u`: not found |
| User namespace (`unshare -U -r`) | A different `@u`: the host token is not visible inside, and a token put inside is not visible outside. Sandboxes that use a user namespace (bubblewrap, rootless containers) do not share the cache with the host |
| Docker, default seccomp profile | **`add_key` and `keyctl` fail with EPERM** (`Operation not permitted`), both put and get. The CLI must fall back to the `0600` file under `$XDG_RUNTIME_DIR/agent-memory/` (or no cache) |
| Docker with `seccomp=unconfined`, no user namespace | Not isolated: a container process with the host user's uid **wrote `am:from:container` into the host user's `@u`**, which the host then read (the container's `KEYCTL_SET_TIMEOUT` failed with EACCES after the key was added). That is why Docker blocks these calls |
| Quota | Non-root users: 200 keys and 20,000 bytes per uid (`/proc/sys/kernel/keys/maxkeys`, `maxbytes`), shared with every other application. One ~47-byte token per (server, agent) fits; the CLI must handle `EDQUOT` by falling back to the file |

Build: raw syscalls through libc (already linked) add 5.2 KB and no crate; `linux-keyutils` adds 6.4
KB and 2 crates (`linux-keyutils`, `bitflags`) for the same calls. Use the raw syscalls.

### 3.3 Secret Service

Setup: `dbus-run-session` + `gnome-keyring-daemon --unlock --components=secrets` (password on
stdin), headless (`scripts/ss-session.sh`); all cases in `scripts/ss-tests.sh`, transcript
`results/ss-tests.txt` (taken while other agents loaded the VM; the failing cases took 4-8 ms in an
earlier run at low load and 5-24 ms in this one). The device key is the item's secret (ring's PKCS#8);
the CLI fetches it and signs with ring. Attributes `{application: agent-memory, key: <id>}`.
Session algorithm `plain` (the DH/AES session was also checked with zbus and libdbus: it works,
but adds 22 crates to libdbus, and buys nothing against a same-user reader, who can fetch the item
anyway).

| Case | Outcome (all three clients the same) |
| --- | --- |
| Store, fetch, sign | Works; signatures verify (`credbench verify`) |
| Another same-user process | `secret-tool lookup application agent-memory key …` returns the 138-byte PKCS#8: exportable while unlocked, as §6.2 says |
| Collection locked (`Secret.Service.Lock` on `login`) | `SearchItems` returns the item under `locked`; the CLI exits "keystore locked" in **5-12 ms without prompting**. `secret-tool` instead asks to unlock: the prompter cannot open a display and it fails after 112-272 ms. Storing into a locked collection: `IsLocked`. The CLI must never call `Unlock` (it would wait for a prompt) |
| No session bus (`DBUS_SESSION_BUS_ADDRESS` and `XDG_RUNTIME_DIR` unset: SSH without a user bus, CI, headless) | Fails in 5-24 ms (raw: "no session bus address"; libdbus tries X11 autolaunch and fails; zbus tries `/run/user/<uid>/bus`) |
| A bus, no provider, no activation file (`polkit/session-noactivation.conf`) | `ServiceUnknown` in 4-10 ms |
| gnome-keyring installed but no login keyring (fresh headless account) | D-Bus activation starts it (first call 15-61 ms); search finds nothing; **storing fails** (`/org/freedesktop/secrets/collection/login` does not exist; creating it needs a password prompt) |

**gnome-keyring aborts under the hand-written client** (`results/ss-gnome-keyring-crash.txt`). Repeated
fresh-process `ss-sign` calls against one daemon: with `lc-ss-raw` the daemon died at call 94 and 77
(`GLib-ERROR: g_variant_new: expected GVariant of type 'v' but received value has type '(null)'`,
SIGTRAP); with `Session.Close` added, at call 994; zbus, libdbus and `secret-tool` (libsecret) each
survived 1,500 calls. `dbus-monitor` shows the same method sequence for the hand-written and zbus
clients, so the trigger is in message content or timing; not found in the time available. Two
lessons: a daemon abort locks the keyring for every application (D-Bus activation starts a new
daemon with the login keyring locked), and a hand-written client needs a soak test against each
Secret Service implementation before it ships. It also explains the locked-keyring failures in
the first benchmark runs (§4.1).

Fallback rule for the CLI: at `login`/`init`, try the Secret Service; on no bus, no provider, a
locked collection or a failed store, use the `0600` file and record `protection: file` (whoami and
the approval screen show it). At sign time, a key recorded as Secret Service whose collection is
locked is an error with a hint ("unlock your desktop session"), never a silent switch.

Crate cost: §4. The hand-written client is ~400 lines (`dbus_raw.rs` 300, its part of `ss.rs`
~100): SASL EXTERNAL, `Hello`, and the marshalling for `OpenSession`, `SearchItems`,
`Item.GetSecret`, `Collection.CreateItem`, `Properties.Get` (little-endian only, no unix fds).
Exercised with `unix:path=` bus addresses (what `dbus-run-session` and the systemd user bus at
`$XDG_RUNTIME_DIR/bus` use); `unix:abstract=` is implemented but untested.

### 3.4 TPM 2.0

swtpm 0.7.3 over TCP (no CUSE or vtpm proxy in this kernel, so no `/dev/tpmrm0`); TCTI
`swtpm:host=127.0.0.1,port=2321`. Primary: `tpm2_createprimary -C o -G ecc256` persisted at
`0x81000001` (`scripts/tpm-setup.sh`). Transcript: `results/tpm-tests.txt`.

| Case | Outcome |
| --- | --- |
| Create a P-256 signing key under `0x81000001` | Wrapped blob on disk: `key.pub` 88 B, `key.priv` 126 B (encrypted by the parent) |
| Attributes (`tpm2_readpublic`) | `fixedtpm|fixedparent|sensitivedataorigin|userwithauth|sign` |
| Load + sign + flush; verify with ring | Valid |
| The same after re-deriving the primary with `CreatePrimary` (machine without a persistent primary) | Valid, once the template matches `tpm2_createprimary`'s exactly (attributes `0x30072`, no `noDA`); with a different template the blob fails `Load` (`TPM_RC_INTEGRITY`) |
| Export: `TPM2_Duplicate` (tss-esapi and `tpm2_duplicate`) | Refused (`TPM_RC_AUTH_TYPE`: duplication needs a policy session, and with `fixedTPM`/`fixedParent` set it can never succeed) |
| The blob on another TPM (second swtpm, its own primary) | `Load` fails `TPM_RC_INTEGRITY`: the blob is useless elsewhere |
| Light-CLI build (`lc-tpm`) | Works, but links `libtss2-esys`, `-mu`, `-sys`, `-tctildr` **and `libcrypto.so.3` (OpenSSL)**, which the light CLI bans |

Problems met (each would bite an implementation):

- tss-esapi 7.7.0 **segfaulted** (NULL dereference right after the `TPM2_ReadPublic` reply) when a
  password session was set for `tr_from_tpm_public`; scoping the password session to `Create`,
  `Load` and `Sign` fixed it.
- Without a resource manager (swtpm over TCP, or `/dev/tpm0` instead of `/dev/tpmrm0`), transient
  objects of a crashed process stay loaded and the next `Create` fails with `TPM_RC_OBJECT_MEMORY`.
  `/dev/tpmrm0` (the kernel resource manager) flushes them at close; always use it.
- Device access: Ubuntu's `tpm-udev` rule makes `/dev/tpmrm0` `0660 root:tss`. An ordinary desktop
  user cannot open it unless added to `tss` (other distributions not checked here). The §6.2 row's
  condition "`/dev/tpmrm0` usable" is therefore usually false out of the box.
- Hardware latency is not measured: swtpm does the crypto in software on the same CPU. A real TPM
  must be measured before the 100 ms rule is claimed for it (§6).

### 3.5 polkit admin presence

Everything below ran on polkit 124 with a hand-started system bus and no logind, except §3.5.5
(a real logind in a container). Exact commands are
in `polkit/probe.py` (each scenario prints what it does); full transcripts are in `results/polkit/`.
The attacker is always an unprivileged process of `amowner`, the same OS user as the admin client
and, in standalone mode, the server.

#### 3.5.1 Set-up

```
scripts/polkit-setup.sh      # users, random passwords in run/, system bus, polkitd, the actions
pkaction --action-id dev.agent-memory.admin --verbose     # implicit any/inactive/active: auth_self
```

Actions installed (`polkit/dev.agent-memory.admin.policy`): `dev.agent-memory.admin` (`auth_self`,
the §6.5 setting), `…admin-self-keep` (`auth_self_keep`), `…admin-admin` (`auth_admin`),
`…admin-admin-keep` (`auth_admin_keep`), `…admin-recommended` (`no`/`no`/`auth_admin`),
`…admin-owned` (`auth_self` with `org.freedesktop.policykit.owner = unix-user:amsvc`) and
`…test-implier` (`yes`, with `org.freedesktop.policykit.imply = dev.agent-memory.admin-admin`).

#### 3.5.2 Baseline: the server's check with nobody to answer

| Command (as `amowner`) | Outcome |
| --- | --- |
| `pkcheck --action-id dev.agent-memory.admin --process $$ --allow-user-interaction` | `Authorization requires authentication but no agent is available.` (exit 2) |
| the same for `…admin-recommended` (`allow_any = no`) | `Not authorized.` (exit 1): outside an active session the recommended defaults refuse outright |
| the same with `--detail operation 'agent delete backend'` | **Refused**: `Only trusted callers (e.g. uid 0 or an action owner) can use CheckAuthorization() and pass details` |
| `pkcheck --enable-internal-agent …` without a tty | `Error opening current controlling terminal` (exit 126) |
| `CheckAuthorization` for a `unix-session` subject | `Error getting uid for session` (no logind) |
| `pkcheck` as root for any action | authorized (exit 0) without a prompt: root subjects are always authorized |
| `pkcheck --action-id dev.agent-memory.admin-admin` | **authorized (exit 0) with no prompt**, because `…test-implier` (`allow_any = yes`) implies it |

#### 3.5.3 Attack A: `pkttyagent` on a pty the agent drives

`probe.py tty ACTION ANSWER` (transcript `results/polkit/01-pkttyagent-pty.txt`):

1. `sleep 300` stands in for the admin client (pid C);
2. `pty.fork()` → `pkttyagent --process C,<start-time> --notify-fd N` (registration succeeds);
3. the "server" runs `pkcheck --action-id ACTION --process C,<start-time>,<uid> --allow-user-interaction`;
4. the attacker reads `Password:` from the pty master, waits until the agent turns echo off (as
   `expect` would: typed-ahead input is flushed), writes the answer and a newline.

```
[pty] ==== AUTHENTICATING FOR dev.agent-memory.admin ====
[pty] agent-memory admin: $(operation)
[pty] Authenticating as: amowner
[pty] Password:
[attacker] wrote the right password to the pty
[pty] ==== AUTHENTICATION COMPLETE ====
[server] pkcheck for the client (subject --process 12598,123473,30033): AUTHORIZED
```

| Answer | Subject | Result |
| --- | --- | --- |
| right password | `unix-process` (pid, start-time, uid) of the client | **AUTHORIZED** in 0.10 s |
| wrong password | same | not authorized (`pam_authenticate failed`; 2.26 s with the PAM fail delay) |
| right password | `system-bus-name` of the client (the client holds a system-bus connection; the agent is registered for its process) | **AUTHORIZED** |
| right password, `auth_admin_keep` | `unix-process` | **AUTHORIZED**: the agent offered `1. ubuntu 2. amowner`, the attacker chose 2 and typed amowner's password (`04-keep.txt`) |

#### 3.5.4 Attack B: the agent registers its own authentication agent over D-Bus

`probe.py dbus` (`results/polkit/02-own-dbus-agent.txt`): a Python object implementing
`org.freedesktop.PolicyKit1.AuthenticationAgent`, registered with
`Authority.RegisterAuthenticationAgent(("unix-process", {pid, start-time}), …)`. On
`BeginAuthentication` it receives the action, message, details (`polkit.caller-pid`,
`polkit.subject-pid`), the cookie and the identities, runs the setuid
`polkit-agent-helper-1 amowner` with the cookie on stdin and answers its `PAM_PROMPT_ECHO_OFF`.
Right password: helper `SUCCESS`, **server AUTHORIZED**. Wrong: `FAILURE`, not authorized. No
`pkttyagent` and no tty are needed at all: the pty is incidental.

Registration rules (`results/polkit/03-register-scopes.txt`):

| A same-user process registers an agent for … | Result |
| --- | --- |
| a process of its own user (itself, or the admin client) | **accepted** (polkit: unix-process subjects are "explicitly OK" for the same user) |
| the same process a second time | refused: `An authentication agent already exists for the given subject` (first come, first served) |
| a `unix-session` | refused here: `Cannot determine session the caller is in` (no logind; on a desktop the caller must be in that session, and the session must not have an agent yet) |
| a process of another user | refused: `User of caller and user of subject differs.` |
| a `system-bus-name` | refused: only `unix-process` and `unix-session` scopes exist for agents |

polkit 124's source confirms the rules behind these results (`results/polkit/09-polkit-124-source-excerpts.txt`):
`RegisterAuthenticationAgent` treats a `unix-process` scope as "explicitly OK" for a caller of the
same user; a `unix-session` scope requires the caller to be in that session; a second agent for an
existing scope is refused. `get_authentication_agent_for_subject` first looks up an agent registered
for the **exact subject** (for a `system-bus-name` subject, for its process) and uses it unless it
was registered as a `fallback`; only then does it look up the subject's session. So on a desktop, if
the server checks the client's *process*, an agent registered for that process gets the prompt
instead of the desktop dialog; if it checks the client's *session*, only the session's agent can
get it.

#### 3.5.5 In a real logind session (systemd-nspawn)

No logind runs on the VM itself, so the session behaviour was measured in a container: the VM's
`/usr` bind-mounted read-only and a copy of its `/etc`, booted with `systemd-nspawn --boot`
(systemd 255, logind, polkit 124 as a systemd service). `su -l amowner` gives a logind session
(`Type=unspecified`, `Class=background`, `Remote=no`, `Active=yes`, no seat). Script:
`polkit/session_probe.py` + `polkit/session_agent.py` (the person's agent, registered for the
session over D-Bus, which approves with the right password when asked). Transcript:
`results/polkit/10-logind-session.txt`.

| Step | Result |
| --- | --- |
| The person registers an agent for `unix-session c4` (the desktop shell's role) | accepted |
| A second same-user process registers an agent for the same session | **refused**: `An authentication agent already exists for the given subject` |
| Server checks the client's **process** subject; only the session agent exists | The **session agent** receives `BeginAuthentication` (subject pid = the client) and approves: authorized |
| The attacker registers `pkttyagent --process <client>` on a pty it drives; server checks again | The **attacker's pty** gets the prompt; it types the password: **authorized**. The session agent is **never called**: a process-scoped agent takes precedence over the session's agent |
| Server checks the client's **`unix-session`** subject | **polkitd aborts** (`SIGABRT`) on every such call, interactive or not: `polkitbackendsessionmonitor-systemd.c:391: polkit_backend_session_monitor_get_session_for_subject: assertion failed: (process != NULL)` (`results/polkit/11-session-subject-crash.txt`). For a session subject the function sets an error but does not return, then dereferences the missing process; it came with pidfd support (commit 7f0d7923, 2023-08-17), is in 124 (the latest tag, 2024-01-17) and unchanged in master. Any distribution building polkit 124 against systemd ≥ 253 is affected |

Also seen: `pkttyagent` without `--process` registers for its **parent process**, not the session
(journal: `Registered Authentication Agent for unix-process:123`).

#### 3.5.6 What else answers or bypasses the prompt

| Condition | Result | Transcript |
| --- | --- | --- |
| **Empty password** (`passwd -d amowner`; Ubuntu's `common-auth` has `pam_unix.so nullok`) | **AUTHORIZED with no input**: `pkttyagent` printed `AUTHENTICATION COMPLETE` without asking; the D-Bus agent's helper said `SUCCESS` with no prompt | `05-empty-locked.txt` |
| Locked password (`passwd -l`; typical for SSH-key-only cloud accounts) | Never authorized: presence is impossible for that user (with `auth_self`) | `05-empty-locked.txt` |
| `auth_self_keep` / `auth_admin_keep` | After one success, the **same client process** (pid + start-time) is authorized again with no agent at all (`temporary_authorization_id=tmpauthz1`); another process of the same user must authenticate. Without `_keep` nothing is retained | `04-keep.txt` |
| `org.freedesktop.policykit.imply` in any installed action, or a `rules.d` rule returning YES | Authorized with no prompt (§3.5.2). Needs root to install, and the server cannot see it, except by asking | |
| Root | Always authorized. `pkexec` with a pty-driven `pkttyagent` registered for its caller and amowner's password: `pkexec id -u` printed **`0`**. For a `sudo`-group owner, the secret that answers the admin prompt is also the root secret. (`pkexec`'s own internal text agent failed here with `No session for cookie`; not investigated) | `06-pkexec.txt` |
| Server under its own OS user (`amsvc`) | Without `org.freedesktop.policykit.owner` it cannot check the owner's processes at all (`Only trusted callers … for subjects belonging to other identities`). With `owner = unix-user:amsvc` it can, and may pass details: the dialog then read **`agent-memory admin: agent delete backend`**. The same-user attack still answers it with the password (authorized in 4 of 5 runs; in one run the text agent printed `AUTHENTICATION COMPLETE` but the check returned `Not authorized`, not investigated) | `07-server-own-user.txt`, `07b-…-intermittent.txt` |
| The 5-minute admin token in the admin client's memory | Another `amowner` process read it from `/proc/<pid>/mem` (no Yama here; with Yama `ptrace_scope = 1` an ancestor, such as the agent that started the client, still can). After `prctl(PR_SET_DUMPABLE, 0)`: `Permission denied` | `08-memory-read.txt` |

#### 3.5.7 Conclusions for the design

1. **polkit presence is a password check, not a pty-proof presence check.** Whoever knows the
   user's password at the moment of the request can answer it, through any authentication agent
   they register, a text agent on a pty included. A same-user agent can register such an agent for
   any of its user's processes, and that agent takes precedence over the desktop session's agent
   (measured with logind). So with a process or bus-name subject, the only subjects polkit 124 can
   check, a same-user agent can always *capture and answer* the prompt; it fails only if it does not
   know the password.
2. **A pty CAN answer the prompt when:** the driver knows the password; the password is empty
   (`nullok`); a `_keep` authorization exists for the same subject; another action implies it or a
   rule grants it; or the driver is root (or can become root: NOPASSWD sudo, the `docker` group,
   or `pkexec` with the password).
3. **The worst case is ordinary use.** When the admin command runs inside the agent's terminal
   (an agent's shell tool, `agent-memory agent delete …`), any text agent prompts *in that pty*, and
   the person types the password into a terminal whose master side the agent reads. Echo is off,
   but the bytes pass through the agent: it learns the login password, which for a `sudo` member is
   root (§3.5.6). An agent can also register its own agent for the admin client and print a
   convincing "enter your password to approve" in its chat. Either way it is far worse than leaking
   one admin token.
4. **The only pty-proof polkit route is blocked today.** Checking the client's `unix-session`
   subject would route the prompt to the session's agent only (no process-scoped agent is consulted
   for a session subject, and a second session agent is refused: both measured or read in polkit
   124's source), and on Wayland a same-user agent could not type into the shell's dialog. But
   polkitd 124 aborts on that call. Revisit once polkit fixes it (a one-line upstream fix; report
   it), and then still only for local graphical sessions (`Remote=no`, `Type ∈ {wayland, x11}`);
   **on X11 any client can synthesize input and read keystrokes**, so X11 stays a password check
   even then. A desktop test must confirm the dialog side (§6).
5. **What polkit 124 does give**, and what the design can rely on: an agent that does not know the
   password cannot pass (wrong password refused, measured); `_keep` retains only for the same
   process; another user cannot register an agent for the owner's processes; a server under its own
   OS user can check the owner's processes only as the action's `owner`. Combined with "the CLI
   never prompts in a terminal" and "the password is never typed into an agent's terminal", this is
   a reasonable *password presence* check, not a human-presence proof.
6. **Consent phishing stays.** In a graphical session the agent can start an admin command itself
   and hope the person approves the dialog. The dialog must name the operation, which needs details,
   which polkit only accepts from root or the action's `owner`.
7. **Real presence on Linux without signing** needs a factor a pty cannot provide: the FIDO2 admin
   key already planned for P3b (a touch), or `pam_u2f` in `/etc/pam.d/polkit-1` (the polkit prompt
   then needs a touch). Or keep admin away from agents structurally: the server under its own OS
   user.

## 4. Summary table (Linux rows of access §6.2, plus the token cache)

Latency: exec → exit of a fresh process, p50 / p95 over 300 interleaved runs, rel-z, warm caches
and keystore servers (details and validity in §4.1); the exec floor of the same binary
(`lc-base --version`) is 1.64 / 2.12 ms on this VM
(S-1: 1.36 ms; bare metal is typically 0.3-0.5 ms). Size and crates: added to the 1.19 MB,
17-linked-crate light CLI.

| §6.2 row (keystore) | Works unsigned | Operation | Latency p50 / p95 | Added to the light CLI | Helper binary? | Phase |
| --- | --- | --- | --- | --- | --- | --- |
| Fallback: `0600` file | Yes | load + sign | 1.68 / 2.11 ms (helper 1.61 / 2.14) | **+15.6 KB, 0 crates** | No | **P0** |
| Linux desktop: Secret Service, hand-written D-Bus client | Yes (gnome-keyring 46.1, headless; KWallet untested), **but it made gnome-keyring abort after ~80-1,000 calls** | fetch + sign | 4.58 / 6.10 ms (n = 10) | **+24.3 KB, 0 crates** | No | **P1b**, after a soak test (file keystore until then) |
| … same, libdbus (`dbus-secret-service`) | Yes | fetch + sign | 5.10 / 5.70 ms (n = 10) | +0.29 MB, +3 crates, `libdbus-1` + `libsystemd` + `libgcrypt` + 5 more C libraries | Would need one (C dependencies) | Not recommended |
| … same, zbus (`secret-service`) | Yes | fetch + sign | 4.98 / 5.89 ms (helper 4.54 / 10.76; n = 10) | +0.88 MB, **+50 crates** (67 linked, over the 25 budget), async runtime | Yes (1.42 MB alone) | Not recommended |
| Linux with TPM 2.0 (tss-esapi) | Yes on swtpm; hardware untested; needs `tss` group on Ubuntu | load + sign + flush | 8.20 / 10.23 ms (helper 7.80 / 9.90; with `CreatePrimary` 8.92 / 11.43), swtpm | +1.25 MB, **+23 crates**, `libtss2-*` and **`libcrypto` (OpenSSL)** | **Yes** (1.57 MB + system libtss2 and libcrypto) | **P2**, helper |
| Token cache: kernel `@u` keyring, raw syscalls | Yes, not under Docker's default seccomp | get (every call that has a token) | 1.53 / 1.98 ms (put 1.51 / 1.99) | **+5.2 KB, 0 crates** | No | **P1a** (file fallback in `$XDG_RUNTIME_DIR`) |
| … same, `linux-keyutils` | Yes | | (same syscalls) | +6.4 KB, +2 crates | No | Not needed |

All binaries (`results/sizes.tsv`; rel-z, stripped; KiB = 1024 B; crate lists in
`results/crates-added.txt`):

| Binary | Bytes | vs lc-base | Crates (closure / linked) | Linked crates not in lc-base | Dynamic libraries |
| --- | ---: | ---: | ---: | ---: | --- |
| `lc-base` | 1,187,648 | +0.0 KiB | 25 / 17 | 0 | libc,libgcc_s |
| `lc-file` | 1,203,288 | +15.3 KiB | 25 / 17 | 0 | libgcc_s,libc |
| `lc-keyring` | 1,192,896 | +5.1 KiB | 25 / 17 | 0 | libgcc_s,libc |
| `lc-keyring-crate` | 1,194,008 | +6.2 KiB | 27 / 19 | 2 | libgcc_s,libc |
| `ks-file` | 537,928 | - | 6 / 6 | 0 | libgcc_s,libc |
| `lc-ss-raw` | 1,211,936 | +23.7 KiB | 25 / 17 | 0 | libgcc_s,libc |
| `lc-ss-dbus` | 1,476,528 | +282.1 KiB | 29 / 20 | 3 | libdbus-1,libgcc_s,libc,libsystemd,libcap,libgcrypt,liblz4,liblzma,libzstd,libgpg-error |
| `lc-ss-dbus-dh` | 1,546,992 | +350.9 KiB | 51 / 42 | 25 | libdbus-1,libgcc_s,libc,libsystemd,libcap,libgcrypt,liblz4,liblzma,libzstd,libgpg-error |
| `lc-ss-zbus` | 2,064,896 | +856.7 KiB | 81 / 67 | 50 | libgcc_s,libc |
| `ks-ss-dbus` | 825,936 | - | 15 / 10 | 3 | libdbus-1,libgcc_s,libc,libsystemd,libcap,libgcrypt,liblz4,liblzma,libzstd,libgpg-error |
| `ks-ss-zbus` | 1,416,536 | - | 66 / 57 | 50 | libgcc_s,libc |
| `lc-tpm` | 2,433,856 | +1217.0 KiB | 54 / 40 | 23 | libtss2-esys,libtss2-tctildr,libtss2-mu,libgcc_s,libc,libcrypto,libtss2-sys |
| `ks-tpm` | 1,572,888 | - | 37 / 27 | 23 | libtss2-esys,libtss2-tctildr,libtss2-mu,libgcc_s,libc,libcrypto,libtss2-sys |

`lc-*` is the light CLI plus one keystore; `ks-*` the keystore alone (a helper). zbus's 50 crates
include `zbus`, `zruntime`, `rustix`, `futures-*`, `serde`, `tracing`, `uuid`, `winnow` and the
RustCrypto session crates (`aes`, `cbc`, `hkdf`, `sha2`, `num-*`) that `secret-service` 6.0.0
always compiles. tss-esapi's 23 include `regex` (3 crates), `serde`, `picky-asn1*`, `oid`,
`bitfield`, `enumflags2`, `mbox`.

A helper is spawned by the CLI only to renew a token (once per token lifetime), so its cost is the
helper's own process (7.8 / 9.9 ms for TPM on swtpm) plus the CLI's own exec, not a per-call cost.

### 4.1 Latency details

Data: `results/lat.tsv` (headline, 300 interleaved rounds) and `results/lat-trace.tsv` (traced
pass, 100 rounds; `main` = exec → `main`, `end` = exec → end of `main`), from `scripts/bench.sh`;
Secret Service rows from `scripts/bench-ss.sh` (below). Every signature was verified with ring
before timing.

| Operation (fresh process, rel-z) | n | p50 ms | p95 ms | p99 ms | mean ms | p50 over floor | failures | phase p50s, µs (traced pass, n = 100) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| floor: lc-base --version | 300 | 1.64 | 2.12 | 4.31 | 1.72 | +0.00 | 0 | end=1636 main=1611 |
| file: lc-file ks-sign | 300 | 1.68 | 2.11 | 3.15 | 1.74 | +0.04 | 0 | check=39 end=1701 main=1538 parse=54 print=3 read=35 sign=25 |
| file helper: ks-file ks-sign | 300 | 1.61 | 2.14 | 2.45 | 1.68 | -0.03 | 0 | check=35 end=1726 main=1571 parse=51 print=3 read=24 sign=25 |
| keyring get: lc-keyring kr-get | 300 | 1.53 | 1.98 | 2.37 | 1.57 | -0.11 | 0 | end=1647 get=33 main=1605 |
| keyring put: lc-keyring kr-put | 300 | 1.51 | 1.99 | 2.61 | 1.57 | -0.13 | 0 | end=1619 main=1579 put=32 |
| tpm: lc-tpm tpm-sign (persistent primary) | 300 | 8.20 | 10.22 | 13.41 | 8.31 | +6.56 | 0 | context=2569 end=7873 flush=125 load=1545 main=2597 primary=149 read=84 sign=827 |
| tpm helper: ks-tpm tpm-sign | 300 | 7.80 | 9.90 | 15.42 | 8.14 | +6.16 | 0 | context=2486 end=7949 flush=130 load=1524 main=2642 primary=145 read=69 sign=812 |
| tpm helper: ks-tpm tpm-sign-cp (CreatePrimary) | 300 | 8.92 | 11.43 | 15.91 | 9.28 | +7.28 | 0 | context=2428 end=9125 flush=202 load=978 main=2591 primary=2064 read=59 sign=739 |

Validity of these batches (recorded per line in the TSV files):

- The 1-minute load gate was met: the headline batch started at load 1.42 (1.91 at its end), the
  traced pass at 1.46 (1.42). Other agents' jobs (embedding, a Postgres load, a lexical-search
  benchmark) kept the load between 4 and 11 for most of the hour before; the harness waited.
- The extra S-1-style check (redo when other processes use > 5 % of the CPU) failed four times
  (23-43 % other CPU); the fifth attempt is accepted by design and records **17.2 %** (headline) and
  **26.7 %** (traced) other CPU. The keystore servers (swtpm, gnome-keyring-daemon, dbus-daemon) are
  excluded from "other". Treat absolute numbers as ± 10-20 %; none is near the 100 ms rule.
- The Secret Service rows of `bench.sh` are **invalid** and excluded here: every run failed with
  "keystore locked". Cause: the interleaved hand-written client made gnome-keyring abort, and the
  D-Bus-activated replacement daemon starts with the login keyring locked (§3.3). They were
  re-measured with `scripts/bench-ss.sh`: the harness runs inside the same `dbus-run-session` as
  the unlocked keyring, checks it before and after, times the libdbus and zbus clients in one
  session and the hand-written client in a session of its own (≤ 300 calls), and requires 0
  failures.

Reading the phases: the file keystore's own work is read 35 + check 39 + parse 54 + sign 25 µs
≈ 0.15 ms (ring's PKCS#8 parse computes the public point; signing is ~25 µs); the keyring syscalls
take ~33 µs. TPM on swtpm: the TCTI loader and connection (`context`) take 2.5 ms (it `dlopen`s
`libtss2-tcti-swtpm`), `Load` 1.5 ms, `Sign` 0.8 ms; re-deriving the primary adds 2.1 ms; and the
TPM binaries reach `main` 1 ms later than the others (2.6 against 1.6 ms) because the dynamic
loader maps `libtss2-*` and `libcrypto` first: a cost every light-CLI call would pay if TPM support
were linked in, another reason for the helper. Every row pays this VM's ~1.6 ms exec floor; the
keyring rows sit 0.1 ms *below* the floor, which is noise.

**Secret Service latency (small sample only).** No ≥ 200-run batch of the Secret Service rows
completed with zero failures: in `bench.sh` and in both `bench-ss.sh` runs the gnome-keyring daemon
aborted (each time with the hand-written client in the session, once after only its ~3 set-up
calls) and its replacement started locked. The only clean sample is the 10-round traced pass of a trial run
of `bench.sh` before the main run (load 1.43 at its start, 31 % other CPU, every call succeeded):

| Operation (fresh process) | n | p50 ms | max ms | phase p50s, µs |
| --- | ---: | ---: | ---: | --- |
| floor: `lc-base --version` | 10 | 1.77 | 2.48 | |
| ss raw: `lc-ss-raw ss-sign` | 10 | 4.58 | 6.10 | connect 1394, search 617, get 522, parse 129, sign 36 |
| ss libdbus: `lc-ss-dbus ss-sign` | 10 | 5.10 | 5.70 | connect 1273, search 585, get 465, parse 125, sign 35 |
| ss zbus: `lc-ss-zbus ss-sign` | 10 | 4.98 | 5.89 | connect 1382, search 706, get 544, parse 149, sign 34 |
| ss zbus helper: `ks-ss-zbus ss-sign` | 10 | 4.54 | 10.76 | connect 1244, search 714, get 483, parse 131, sign 22 |

Single calls in `results/ss-tests.txt` agree (5-8 ms unlocked). About 3 ms above the exec floor:
connecting and authenticating to the session bus and opening a session ~1.3 ms, `SearchItems`
~0.6 ms, `GetSecret` ~0.5 ms; parsing and signing ~0.17 ms. The client library makes no difference
that matters. This is a renewal-time cost (once per token lifetime), far below 100 ms; a ≥ 200-run
measurement needs `scripts/bench-ss.sh` (set-up now uses only the zbus client) on a quiet machine.

## 5. Spec changes needed (recommendations; `docs/` not edited)

### Access §6.2 (device keys)

1. **TPM row**: "Linux with TPM 2.0 (`/dev/tpmrm0` usable **by the user**: on Ubuntu that means
   membership of group `tss`; the CLI never asks for it)". Keystore through a helper binary
   `agent-memory-tpm` (tss-esapi links `libtss2-esys` and OpenSSL's `libcrypto`; 23 crates, 1.57 MB),
   spawned only to sign a renewal; **phase P2**, matching AC-11's "TPM from P2". Use `/dev/tpmrm0`
   (resource manager), never `/dev/tpm0`. Parent: the persistent SRK at `0x81000001` when present,
   else `CreatePrimary` with a fixed template recorded in the key's metadata (a template mismatch
   makes the blob unloadable). Key attributes `fixedTPM|fixedParent|sensitiveDataOrigin|userWithAuth|sign`,
   no `authPolicy`.
2. **Linux desktop row**: Secret Service item through a **minimal built-in D-Bus client** (no
   zbus, no libdbus), `plain` session, `Session.Close` before exit, attributes
   `{application: agent-memory, key: <server id>/<agent id>}`; **P1b**, gated on a soak test
   (10,000 fresh-process calls without a daemon abort, against gnome-keyring and KWallet), because
   the spike's client made gnome-keyring 46.1 abort. Until then Linux desktops use the file row,
   which against a same-user agent protects exactly as much (the Secret Service adds encryption at
   rest and locking with the session). Add: "never calls `Unlock`; a locked collection is an error
   with a hint; no bus, no provider or a failed store at `login` → the file row, recorded as
   `protection: file`".
3. **Fallback row**: add the file format (versioned header, PKCS#8, SHA-256 trailer), the refusals
   (not `0600`, not ours, symlink, directory not `0700`) and create-never-replaces; P0.
4. Last bullet: replace "Spike S-5 measures …" with the outcome: the file keystore and the keyring
   cache are in the light CLI (0 added crates, +21 KB); the Secret Service client will be too (+24 KB, 0 crates) once it passes the soak test; TPM is a helper.

### Access §6.4 (token cache)

5. "on Linux in the kernel `user` keyring (`@u`) with a timeout equal to the token's expiry (never
   on disk); it is readable by every process of the user and survives logout until reboot. **Where
   `add_key`/`keyctl` fail** (Docker's default seccomp profile returns EPERM; other sandboxes may
   too) **or the quota is exhausted** (EDQUOT; 200 keys per user), in a `0600` file under
   `$XDG_RUNTIME_DIR/agent-memory/`; without `XDG_RUNTIME_DIR`, no cache (renew per call)." Do not
   use the session keyring (each login has its own) or the persistent keyring (nothing gained).

### Access §6.5 (admin credentials and presence)

6. **Name the property honestly.** Replace "A pty cannot answer a polkit agent's dialog" with:
   "polkit presence on Linux proves that someone who knows the user's password approved the request.
   It stops an agent that does not know the password. It does not stop a same-user process that
   knows it: such a process can register a text agent (`pkttyagent --process <pid>`) for the admin
   client, which takes precedence over the desktop's dialog, and answer over a pty; with an empty
   password it needs no input at all." Rename the presence method in the audit to `polkit-password`.
7. **Row "Person admin, Linux, on the server machine"**: the server checks
   `CheckAuthorization(unix-process {pidfd} or {pid, start-time, uid} of the peer, "dev.agent-memory.admin", {}, AllowUserInteraction)`
   (polkit ≥ 124 accepts `{pidfd: <fd handle>, uid}` in a `unix-process` subject, so the server can
   pass the `SO_PEERPIDFD` of the socket peer, Linux ≥ 6.5, over D-Bus fd passing; with polkit ≤ 123
   use pid + start-time + uid; never a bare pid). Allowed only
   when the peer is in a local graphical logind session (`Remote=no`, `Active=yes`,
   `Type ∈ {wayland, x11}` from `sd_pid_get_session`), so that the prompt normally appears as the
   desktop's dialog and not in a terminal; refused otherwise (SSH, tty, containers, no logind): the
   "no presence" rules apply there (refuse; server under its own OS user; or the opt-in).
   **Do not use a `unix-session` subject**: polkitd 124 aborts on it (§3.5.5). Revisit when fixed.
8. **Action defaults**: `allow_any = no`, `allow_inactive = no`, `allow_active = auth_self`
   (`auth_admin` asks for any sudoer, which on a personal machine is the same person); never `_keep`;
   ship no `org.freedesktop.policykit.imply` naming it. The 5-minute admin token stays the only
   reuse, bound to the connection that asked.
9. **The CLI never registers a polkit authentication agent** (no `pkttyagent`, no internal text
   agent) and never asks for a password on its terminal. User docs and the CLI's admin error text:
   "approve in your desktop's dialog; never type your password into an agent's terminal or chat".
10. **Details in the dialog** need the action's `org.freedesktop.policykit.owner` to name the
    server's OS user (or root): non-root callers otherwise get "Only trusted callers … can …pass
    details" and the dialog shows the bare message. A packaged `.policy` cannot know a per-user
    server's user, so either ship a static message ("agent-memory: approve an administrative
    operation you started") or have an optional root step write the owner annotation. A server
    under its own OS user (`agent-memory`) **needs** the annotation to check another user's processes
    at all, and then gets details for free (`agent-memory admin: $(operation)`, measured).
11. **The admin client protects its token**: `prctl(PR_SET_DUMPABLE, 0)` before it holds an admin
    token (blocks same-user `/proc/<pid>/mem` and ptrace without CAP_SYS_PTRACE; measured).
12. **Self-checks** in `status` and `agent-memoryd init`: a non-interactive `CheckAuthorization` of
    a fresh subject that comes back *authorized* means a rule or `imply` grants admin without
    presence → warn `admin_presence_bypassed`; an empty password (`passwd -S` shows `NP`) → warn
    `admin_presence_weak` and treat as no presence; a locked password → presence impossible, say so.
13. **Stronger presence** (say it in one sentence, schedule with P3b): a FIDO2 admin key, or
    `pam_u2f` in `/etc/pam.d/polkit-1`, gives a touch that a pty cannot give.

### Access §8 (threat model)

14. Standalone single-user row, "does not protect against": add "admin operations by a same-user
    agent that knows or learns the user's password (typed into its terminal, in its context or
    files, phished with its own prompt or text agent), or when the password is empty; X11 input
    injection".
15. Same row, "protects against": change "admin operations by agents wherever user presence exists
    (polkit)" to "admin operations by agents that do not know the user's password, in a local
    graphical session (polkit)".
16. Server-under-its-own-user row: "admin operations need presence or the server's OS user" holds
    for polkit only with the `owner` annotation (10.); the same password caveat applies.
17. Add the token cache: "readable by every same-user process (kernel `@u` keyring or the
    `$XDG_RUNTIME_DIR` file); acceptable because the token is scoped and short-lived (§6.1)".

### Access §10 (acceptance tests)

18. **AC-10** becomes: "On Linux: (a) with the client in a non-graphical, remote or containerised
    session (SSH, tty, no logind), admin operations are refused unless the server runs under its own
    OS user or `admin_presence = "none"`; (b) in a graphical session, a polkit authorization with a
    **wrong** password through any agent, a text agent on a pty included, yields no admin token;
    (c) the CLI never registers an authentication agent and never reads a password from a terminal;
    (d) a rule or `imply` that pre-authorizes the action makes `status` warn
    `admin_presence_bypassed`; (e) an account with an empty password is treated as having no
    presence; (f) the admin client is non-dumpable while it holds a token." Drop the claim that a
    pty with the right password is refused: no polkit 124 configuration achieves it. (b) needs a
    desktop VM (GNOME on Wayland with logind) in CI, not a container.
19. **AC-11** (Linux part): "the `0600` file refuses group- or world-readable files, other owners,
    symlinks and non-`0700` directories, and detects bit flips and truncation; the Secret Service
    path never prompts and falls back to the file when no service, no bus or a locked collection at
    login; with a TPM (P2), Duplicate is refused and the blob fails to load on another TPM".
20. New AC: "the token cache works with `@u`, honours the timeout (EKEYEXPIRED → renew), and falls
    back to `$XDG_RUNTIME_DIR` when `keyctl` is blocked (Docker default seccomp)".

### Implementation plan

21. S-5 row: record the outcome; P1a access scope on Linux: the file keystore and the keyring token
    cache; P1b: "Secret Service through the built-in client, after the soak test"; P2:
    "TPM keystore through the `agent-memory-tpm` helper"; the closure test of §3 also excludes
    `zbus`, `dbus`/`libdbus-sys` and `tss-esapi` from the light CLI. Change the S-5 polkit clause
    to "polkit presence cannot be answered without the user's password" (met). Report the
    `unix-session` crash upstream (§3.5.5).

## 6. Caveats

- **No systemd or logind on the VM; no desktop anywhere.** The main polkit runs had the subject
  outside any session (`allow_any`). Session behaviour was measured in a `systemd-nspawn` container
  with logind, but its sessions are `Class=background`, `Type=unspecified`, seatless (from `su -l`),
  not graphical seat sessions, and the "person's" agent was a D-Bus stand-in, not GNOME Shell. A
  desktop test should confirm, on GNOME/Wayland, KDE and an X11 session: that the shell's agent
  shows the dialog for a process subject in its session; that a same-user `pkttyagent --process`
  still takes the prompt away from it (expected from §3.5.5); that the `unix-session` subject
  crashes that distribution's polkitd too (or not, if patched); what an agent can do with
  `xdotool` on X11; and the behaviour when the desktop has no polkit agent.
- **A VM, not a desktop or a container.** This is a Firecracker VM with its own kernel; the Docker
  results come from a Docker daemon inside it with its default seccomp profile, using an image
  imported from local files (Docker Hub returned 429). Flatpak/bubblewrap seccomp filters were not
  tested.
- **No hardware TPM.** swtpm timings measure the software path (TCTI, marshalling, a TCP
  round trip per command, software crypto), not a discrete TPM or a firmware TPM, which are
  typically much slower per ECC operation. Measure on real hardware before stating TPM signing
  latency in the specs.
- **Secret Service**: gnome-keyring only (KWallet's Secret Service and KeePassXC not tested), headless
  with the password supplied on stdin; real desktops unlock the login keyring through PAM at login.
- **Load.** Other agents' jobs (four embedding processes, headless Chromium, a Rust build) ran on
  this VM during the spike. The harness waited for the 1-minute load to drop below 1.5 before each
  batch and redid batches where other processes used more than 5 % of the CPU (recorded per batch
  in `results/lat.tsv`).
- **Absolute latency** includes this VM's slow process start-up (exec floor 1.64 ms p50; bare metal
  is typically 0.3-0.5 ms).
- The polkit probe uses `pkcheck` as the server's client of `CheckAuthorization`; a Rust server
  (zbus or a minimal client like `dbus_raw.rs` on the system bus) calls the same method.

## 7. Reproduce

```bash
cd spikes/credentials-linux
# System packages (Ubuntu 24.04)
apt-get install -y keyutils swtpm swtpm-tools tpm2-tools libtss2-dev pkg-config gnome-keyring \
    libsecret-tools expect pkexec libdbus-1-dev strace python3-dbus python3-gi systemd-container
./scripts/build.sh            # rel-z binaries + target/spike/sizes.tsv (bytes, crates, libraries)
# as root (users with random passwords in run/, system bus, polkitd, the actions):
./scripts/polkit-setup.sh
./scripts/file-tests.sh       # results/file-tests.txt
./scripts/polkit-tests.sh     # results/polkit/01-08 (no logind)
./scripts/logind-nspawn.sh    # real logind sessions: results/polkit/10-11
./scripts/ss-tests.sh         # Secret Service: store/fetch/sign, locked, no bus, no provider, activation
./scripts/tpm-setup.sh && ./scripts/tpm-tests.sh
dockerd &                     # then build the local image below
./scripts/keyring-tests.sh    # results/keyring-tests.txt
./scripts/bench.sh            # RUNS=300 WARM=20; results/lat.tsv and results/lat-trace.tsv

# Minimal image for the Docker keyring test (no registry needed)
R=target/rootfs; mkdir -p $R/bin && cp target/spike/bin/lc-keyring /usr/bin/keyctl $R/bin/
for f in $R/bin/*; do ldd $f | grep -o '/[^ ]*'; done | sort -u | while read l; do mkdir -p $R$(dirname $l); cp -L $l $R$l; done
tar -C $R -c . | docker import - amtest:local

# One polkit scenario by hand (the probe runs as amowner and gets the password through AM_PW)
PW=$(cat run/amowner.pw)
su amowner -c "AM_PW='$PW' /usr/bin/python3.12 $PWD/polkit/probe.py tty dev.agent-memory.admin right"
su amowner -c "AM_PW='$PW' /usr/bin/python3.12 $PWD/polkit/probe.py dbus dev.agent-memory.admin right"
su amowner -c "/usr/bin/python3.12 $PWD/polkit/probe.py register twice"
```
