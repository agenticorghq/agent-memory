# Deploying `agent-memory`

This guide covers installing `agent-memory` on pure CPU, installing and enabling the local models (`granite-embedding-97m-multilingual-r2`, `verifier-v5-multilingual`, `verifier-deep-v1`, and `curator-0.5b-v3-q8`), connecting agents, backing up and restoring data, updating a server, and going back to a previous version.

Agents connect through the **3-layer integration stack**:
1. **Layer 1 · Light CLI + Portable Skill (`agent-memory` + `skills/agent-memory/SKILL.md`)** — works in any terminal, SSH box, CI job, or container (`~1.2–1.7 MB` binary, zero ML runtime in the CLI).
2. **Layer 2 · Passive Harness Hooks (`agent-memoryd setup --harness claude-code|codex`)** — automatically captures tool outcomes and turn transcripts in the background and distills them subconsciously via the local CPU Curator.
3. **Layer 3 · MCP (`agent-memory mcp` over stdio, or `POST /mcp` over HTTPS)** — plug-and-play MCP integration for Claude Desktop, Cursor, Windsurf, Antigravity, and remote MCP clients.

---

## 1. Install the Two Binaries

### Option A · Pre-built Linux Binaries *(Recommended)*

Download the matching architecture (`x86_64` or `aarch64`) and `SHA256SUMS` from [GitHub Releases](https://github.com/agenticorghq/agent-memory/releases), verify the checksums, and unpack both binaries onto your `PATH`:

```sh
VERSION=v2.2.0-alpha.5
ARCH=x86_64   # or aarch64
BASE="https://github.com/agenticorghq/agent-memory/releases/download/${VERSION}"

curl -fLO "${BASE}/SHA256SUMS"
curl -fLO "${BASE}/agent-memory-${ARCH}-unknown-linux-gnu.tar.gz"
curl -fLO "${BASE}/agent-memoryd-${ARCH}-unknown-linux-gnu.tar.gz"
sha256sum -c --ignore-missing SHA256SUMS

mkdir -p /opt/agent-memory/"${VERSION}"
tar -xzf "agent-memory-${ARCH}-unknown-linux-gnu.tar.gz" -C /opt/agent-memory/"${VERSION}"
tar -xzf "agent-memoryd-${ARCH}-unknown-linux-gnu.tar.gz" -C /opt/agent-memory/"${VERSION}"

# Put both binaries on your PATH via symlinks (makes updating and going back a symlink switch)
ln -sfn "/opt/agent-memory/${VERSION}/agent-memoryd" /usr/local/bin/agent-memoryd
ln -sfn "/opt/agent-memory/${VERSION}/agent-memory" /usr/local/bin/agent-memory
```

Keep versioned folders with symlinks (or add `/opt/agent-memory/${VERSION}` to `PATH`) so updating and going back only switch a path. Verify with:

```sh
agent-memoryd --version
agent-memory --version
```

### Option B · Build from Source

```sh
# 1. Server daemon with pure-Rust CPU SIMD embedder, 5-class verifier, deep verifier, and GGUF curator
cargo build --locked --release -p agent-memoryd --features agent-memoryd/embed

# 2. Tiny light CLI (zero SQLite/ML/async bloat) — also serves `agent-memory mcp`
cargo build --locked --profile cli -p agent-memory
```

Place `target/release/agent-memoryd` on your server/host `PATH` and `target/cli/agent-memory` on every agent's `PATH`.

---

## 2. Initialize the Daemon & Install Models

### 2.1 Initialize the data root and keys

```sh
# Create data root (~/.local/share/agent-memory), server identity, TLS cert, and owner admin key
agent-memoryd init
```

`init` writes the owner admin key (`0600`) under `~/.config/agent-memory/keys/<server_id>/` and prints the server ID, TLS certificate pins, Unix socket path, and TLS address (`tls://127.0.0.1:7720`).

> **Custom socket path:** By default the Unix socket lives under `$XDG_RUNTIME_DIR/agent-memory/agent-memoryd.sock` (or `/tmp/agent-memory-<uid>/agent-memoryd.sock`). If you pass `--socket <path>` to `init` and `serve`, keep the path under ~100 bytes (Linux `SUN_LEN` limit). `init --socket <path>` records the socket in `<data_root>` so `agent-memoryd` admin commands (`model install`, `agent list`, `maintain backup`) find it automatically; for `agent-memory` client commands, pass `--server unix:<path>` or set `AGENT_MEMORY_SERVER=unix:<path>`.

### 2.2 Download the model archives

The daemon can download the embedder from Hugging Face automatically (`--download auto`, the default), or you can install every model offline from the [`models-v2.2-alpha`](https://github.com/agenticorghq/agent-memory/releases/tag/models-v2.2-alpha) release (or tarballs built with `tools/package-models.sh`):

```sh
MBASE="https://github.com/agenticorghq/agent-memory/releases/download/models-v2.2-alpha"
mkdir -p ./models-download && cd ./models-download

curl -fLO "${MBASE}/SHA256SUMS"
curl -fLO "${MBASE}/granite-embedding-97m-multilingual-r2.tar"
curl -fLO "${MBASE}/verifier-v5-multilingual.tar"
curl -fLO "${MBASE}/verifier-deep-v1.tar"          # optional second reader (24 MB)
curl -fLO "${MBASE}/curator-0.5b-v3-q8.tar"         # optional local curator (512 MB)
sha256sum -c --ignore-missing SHA256SUMS
```

### 2.3 Start the server, install models, and restart

`agent-memoryd model install` sends an admin request to the **running** daemon, which verifies every file's size and `blake3` hash before placing it in `<data_root>/models/<blake3>`. Because `--from` is resolved by the **daemon** (not the CLI), always pass an absolute path readable by the daemon process. Start the daemon first (use `--download manual` if you are installing the embedder from the `.tar` offline):

```sh
# 1. Start the daemon for initial model installation (in another terminal, or temporarily in the background)
agent-memoryd serve --download manual &
DAEMON_PID=$!
sleep 1   # wait for the local socket to bind

# 2. Install the embedder (skip if using --download auto from Hugging Face)
agent-memoryd model install --name granite-embedding-97m-multilingual-r2 \
  --from "$PWD/granite-embedding-97m-multilingual-r2.tar"

# 3. Install the verifier (checks which memories answer a question, and finds outdated facts & conflicts):
#    - `verifier-v5-multilingual` (229 MB tar, recommended): English, Spanish, Portuguese and other languages
#    - `verifier-v5` (68 MB tar): English only, when disk/RAM is tight
#    Both are Apache 2.0 (see docs/plans/v2.2-open-checkers.md).
agent-memoryd model install --name verifier-v5-multilingual \
  --from "$PWD/verifier-v5-multilingual.tar"

# 4. Optional, with `verify_on_read = true`: `verifier-deep-v1` (24 MB tar) reads the best memories again
#    before Recall answers with them, cutting wrong answers on unanswerable questions. It shares the embedder's
#    word vectors and turns on automatically once installed.
agent-memoryd model install --name verifier-deep-v1 \
  --from "$PWD/verifier-deep-v1.tar"

# 5. Optional System-2 local GGUF Curator (500.8 MiB Q8_0, full 152k multilingual vocab)
agent-memoryd model install --name curator-0.5b-v3-q8 \
  --from "$PWD/curator-0.5b-v3-q8.tar"

# 6. Verify all installed models and stop the bootstrap daemon before writing config.toml
agent-memoryd model list
kill -TERM "$DAEMON_PID"
```

After writing `config.toml` in Section 3, start `agent-memoryd serve` normally. On startup, `agent-memoryd` **auto-discovers** `verifier-v5-multilingual` (falling back to `verifier-v5`), `verifier-deep-v1`, and `curator-0.5b-v3-q8` (falling back to `curator-0.5b-v2-q8`) from `<data_root>/models/` with zero manual file paths. Check the startup log to confirm:

- `Recall has the best memories read again by ...` confirms `verifier-deep-v1` is active.
- `runtime ... verify_on_read=true curator=local` confirms your active profile.
- If no embedding model is installed (for example with `--download manual` and no `--model-dir`), the startup log warns: `no embedding model is installed: Recall searches by words only and is much weaker...`.
- If no verifier is installed, the startup log warns: `no verifier is installed: Recall does not check its answers...`.

**Program and verifier belong together.** The verifiers of `models-v2.2-alpha` need `v2.2.0-alpha.3` or newer (`verifier-deep-v1` needs `v2.2.0-alpha.4` or newer). Earlier alphas refuse them (`blake3 does not match the manifest`).

**Coming from an older version?** The verifiers up to `v4.5` are no longer in the code: they descend from data that allows non-commercial use only
([details](plans/v2.2-open-checkers.md)). The daemon does not use one that is still installed. Until `verifier-v5` or `verifier-v5-multilingual` is
installed, Recall answers without checking, and outdated facts and conflicts are not found by meaning. So:

1. Install `verifier-v5-multilingual` (and optionally `verifier-deep-v1`) right after the update.
2. If `recall.verifier_model_dir` or `AGENT_MEMORY_VERIFIER_DIR` names the folder of an older one, remove that setting. Such a verifier still checks answers, but it no longer compares memories by meaning.
3. Restart the daemon. `agent-memoryd model gc` then removes the older one, and the two cross-encoders (`ms-marco-*`) that earlier versions downloaded for
   recall. They are no longer used either, and settings that begin with `recall.rerank` can go from the configuration file.

A correction that was saved in between leaves both facts current, and Recall calls them ambiguous. The [background review](#background-review-of-older-memories-off-by-default) finds them, if it is on, as soon as a verifier is there.

---

## 3. Choose a Production `config.toml` Profile

Config location: `$AGENT_MEMORY_CONFIG`, else `~/.config/agent-memory/config.toml` (Linux) or `~/Library/Application Support/agent-memory/config.toml` (macOS).

### Profile A · Fast Async-Only + Subconscious Distillation *(Recommended for Frontier-LLM Agents)*
- **Live `Recall`:** `~3.7 ms` p50 (`0.0 ms` synchronous ML, `100%` recall@10).
- **Background CPU:** the verifier (`~6 ms` p50 for 6 neighbors) bi-temporally supersedes outdated facts and links conflicts on `Remember`; `curator-0.5b-v3-q8` distills captured conversation episodes asynchronously off-path using hybrid semantic + entity + IDF-lexical retrieval over the full memory bank.

```toml
[embedding]
unload_after_minutes = 0     # Keep granite-r2 resident in RAM (~90 MiB with INT8 weights) to avoid idle reload spikes
quant = "int8"               # "bf16" holds the original weights at twice the size

[recall]
# verifier_quant = "bf16"   # exact weights: slower, and about 20 MiB more while loaded. Default "int16" stays within 0.006 of their scores
verify_on_read = false
verifier_unload_after_minutes = 15  # Load on the first background check, unload after 15m idle; 0 = always loaded

[curator]
mode = "local"               # Requires curator-0.5b-v3-q8. Set to "off" if you skipped the optional curator (valid values: "off", "local", "command")
threads = 1                  # The default. More threads need more processor time for the same work
auto_curate_writes = false   # true: a `command` or API curator also says what a Remember replaces or contradicts. With `mode = "local"` it does what `check_saved_facts` does
# check_saved_facts = true   # also ask the curator which older facts a Remember ends: about 1 to 3 s of processor time for each. Off, it is asked only about facts that the verifier is sure disagree with another, or that name an item of a stored list
unload_after_minutes = 15    # Load for the first conversation or saved fact it has to read, unload after 15m idle; 0 = always warm

[worker]
extractor = "curator"        # Distills captured episodes & hook transcripts asynchronously on CPU (set "none" if curator.mode = "off")
```

What learning from a conversation costs is in [Learning from conversations](plans/v2.2-capture-cost.md): `0.4` to `1.3 s` of processor
time for a short talk, about `4 s` for a long agent turn with tool calls (up to ~`14 s` for a long report without tool calls), and about `0.9 s` to load the curator after an idle unload, on one thread that lets other programs go first (Linux). The log has a line for
each pass, with the bank, the number of conversations and the time.
Set `extractor = "none"` to have none of it. Conversations captured meanwhile are never learned from, also not later.

With the verifier and the curator idle, the daemon holds about **110 MiB** (`granite-r2` stays loaded).
`verifier_unload_after_minutes` defaults to 15 here and to 0 (always loaded) with `verify_on_read = true`.
If you set it there anyway, reads during a reload skip verification and report `verifier_late`.
`AGENT_MEMORY_VERIFIER_UNLOAD_MINUTES` overrides the file.

#### Background review of older memories (off by default)
```toml
[curator]
rem_interval_minutes = 60    # 0 (default) = off
```
Every interval, each agent gets a short round that continues where the last one stopped and gives every
memory a second look. The verifier compares it with the closest in meaning in the whole bank. If one of them
says the same thing, or the newer one surely updates the older one, the older one's `valid_to` is closed:
`as_of` reads still return it, and nothing is deleted. A fix that was
needed twice can become a lesson. The model only chooses; the text that stays is always one the bank
already held. Rules, external and pinned memories, events and forgotten people are left alone.

- It needs the verifier. With the verifier alone it only closes outdated facts; the curator settles duplicates.
- A round lasts at most 2 seconds, plus loading an idle model. With every core taken by other work the longest
  took 3. A review that ran out of time is continued 5 seconds later. `Recall` does not wait for it. A curator
  with `mode = "command"` or an API cannot be stopped halfway, so its rounds last as long as its answer.
- A round reviews about 10 memories, so a large bank takes many rounds to walk the first time. Afterwards
  only new memories are reviewed.
- Each round loads the models if they are idle. An interval shorter than `unload_after_minutes` keeps
  them in memory.
- `Status` reports `rem_rounds`, `rem_merged` and `rem_procedures` under `metrics.curator`.

### Profile B · Recall That Checks Every Answer *(Recommended Default)*
- **Live `Recall`:** about `25 ms` p50 on 4 idle AVX2 cores with `verifier-v5-multilingual` (plus ~`3 ms` with `verifier-deep-v1`). The verifier reads each candidate before Recall answers, so fewer questions that
  memory cannot answer get an answer: on a blind set 50 of 128 with `verifier-v5-multilingual` and 65 with `verifier-v5`, all 128 without `verify_on_read`.
  They also decline 15 and 25 of 208 that memory can answer. [Results](plans/v2.2-open-checkers.md).
- **Take `verifier-v5-multilingual` unless size counts.** On English it is as good as `verifier-v5`, and only it can answer a question in another language than the memory.
- **How to turn on both answer checks:**
  1. Install `verifier-v5-multilingual` and `verifier-deep-v1` (Section 2.3).
  2. Set `verify_on_read = true` under `[recall]` (also the daemon default). Both models are auto-discovered from `<data_root>/models/` on startup — or point `verifier_model_dir` and `deep_verifier_model_dir` at unpacked folders when running with `--model-dir`.
  3. Confirm in the startup log: `Recall has the best memories read again by ...` and `verify_on_read=true`.
- **RAM:** about **`144 MiB`** right after start with both answer checks loaded (`verifier-v5-multilingual` + `verifier-deep-v1`), peaking around **`466 MiB`** while learning with the curator loaded.
- **To fill a model's context instead**, ask for more than 50 memories (`k` 60 and `max_tokens` 3,000 are enough for most questions, 100 and 6,000 to count or add up, and up to `k` 200 is possible).
  Such a call skips the verifier and returns every candidate in rank order. That is the safest way to count, add up or
  order events, and the second step when a smaller call did not bring enough. A smaller call returns the memories that answer first, then up to `10` related conversation excerpts in `30%` of remaining tokens under `EVIDENCE`, and then related memories up to `k` (default 20)
  and `max_tokens` (default 1,000) — or nothing when no memory answers. Text replies end with a single verdict line (`ANSWERED BY m-...`, `THESE DISAGREE: ...`, `NO MEMORY ANSWERS THIS`, `NOT CHECKED`, etc.). When the check read something and none of it answers, that line also says how to ask once more, and nearly all agents that we measured then do.

```toml
[embedding]
unload_after_minutes = 0     # Keep granite-r2 resident in RAM (~90 MiB with INT8 weights)
quant = "int8"

[recall]
verify_on_read = true        # Default; uses verifier-v5-multilingual (+ verifier-deep-v1 when installed)

[curator]
mode = "local"               # Requires curator-0.5b-v3-q8. Set to "off" if you skipped the optional curator (valid values: "off", "local", "command")
threads = 1
auto_curate_writes = false
unload_after_minutes = 15

[worker]
extractor = "curator"        # Set "none" if curator.mode = "off"
```

#### A second reading of the best memories

With `verify_on_read = true`, a larger model can read the memories that are about to be returned once more. On the fourth and fifth blind sets that takes the questions that
get an answer although memory has none from 51 and 24 of 128 to `33` and `12` with `verifier-deep-v1` (about `30` and `12` with the second-stage adapter), and declines a few more known ones. There are two such models, equally accurate. Only one runs. When
`verifier-deep-v1` is installed, the start-up log says whether it is used:

| | Turned on by | Added to a recall, on average | Results |
| --- | --- | ---: | --- |
| `verifier-deep-v1` | installing it (`model install`), or `recall.deep_verifier_model_dir` | 3 ms | [here](plans/v2.2-deep-verifier.md) |
| The second-stage adapter | `recall.second_stage_check = true` and `recall.second_stage_adapter` | 18 ms | [compared here](plans/v2.2-deep-verifier.md#next-to-the-second-stage-adapter) |

**From the adapter to `verifier-deep-v1`:**

1. Update the server first. Versions up to `v2.2.0-alpha.3` don't know the model.
2. Install `verifier-deep-v1` while the server runs. A server that was started with `--model-dir` can't install models: unpack the archive and name its folder in
   `recall.deep_verifier_model_dir`.
3. Set `second_stage_check = false` in the configuration file and restart. The file wins over `AGENT_MEMORY_SECOND_STAGE_CHECK` in the environment. The log then says
   `Recall has the best memories read again by …`.

**The way back:** `second_stage_check = true` and a restart. The installed model can stay; it is not loaded then.

**No second reading at all:** `second_stage_check = false` and `deep_verifier_model_dir = ""`.

Either one takes about 13 MiB of memory beside the loaded embedder. When a call has less than `recall.second_stage_budget_ms` (25) left, or the model is busy, the first verdict counts and
`meta.degraded` has `second_stage_late`.

### Profile C · Small Edge CPU (English Verifier, No Generative Curator)
- **Live `Recall`:** `~3.5 ms` p50. The verifier only works in the background.

```toml
[recall]
verifier_model_dir = "/path/to/verifier-v5"
verify_on_read = false

[curator]
mode = "off"
```

### Start the server, save your first memory, and recall it

Once `config.toml` is written (for any profile above), start the daemon (pass `--download manual` if you installed the embedder offline from a `.tar`):

```sh
agent-memoryd serve
```

In a second terminal, open any project folder (does not need to be a git repository), enroll your first agent, save a memory, and recall it:

```sh
# 1. Enroll an agent (writes .agents/agent-memory/my-agent/agent-memory.json; private key stays outside the repo)
agent-memory init my-agent

# 2. Save a first memory (auto-detects my-agent from .agents/agent-memory/)
agent-memory remember "Our staging database is PostgreSQL 16 in Frankfurt."

# 3. Recall it (wait ~1–2 s for background embedding on a fresh bank)
agent-memory recall "Where is our staging database?"

# 4. Inspect daemon and bank health
agent-memory status --format json
```

`recall` prints a fenced `<<<MEMORY ... MEMORY>>>` block followed by a verdict line (`ANSWERED BY m-...` with a verifier installed, or `NOT CHECKED: ...` without one). If `remember` runs while indexing is still catching up, it also shows an `indexing:` status line.

### On a machine that also runs heavy CPU work

When builds or other jobs keep every core busy, Recall slows down because it gets less CPU time. Give
the daemon more weight than the other work. With systemd, in the unit of the service:

```ini
[Service]
CPUWeight=1000
```

In a container, raise its CPU shares. In our test this took Recall from 26 to 16 ms (p95) while every core was busy.
Leave `[embedding] query_threads` at its default, one per core up to 4: fewer threads are slower, with or without the
extra weight. Numbers are in [v2.2 results](plans/v2.2-results.md#after-v22-recall-on-a-busy-cpu).

Don't lower the priority of the whole daemon with `nice`: on four cores with twelve busy programs that took Recall from
about 150 to 1,140 ms. The thread that learns from conversations lowers its own. Linux compares priorities only inside one
control group, so with `CPUWeight` that thread steps back for Recall, but not for programs outside the service.

### Many clients on one agent

An agent runs five Recalls at once. Others wait for their turn, in the order they came, up to 1 s or the call's own `deadline_ms`. When many ask at the
same time, the check of an answer starts only if less than about 215 ms have passed. Otherwise, or when the verifier
stays busy with other calls for a third of the time left (100 ms at most), Recall answers without it, and says
`answer_unchecked` in `meta.warnings` and `verifier_late` in `meta.degraded`. For fewer unchecked answers, which then come later:

```toml
[recall]
deadline_ms = 500  # 250 by default
```

This is for the command line and programs that send no `deadline_ms`. A call's own value wins, and MCP sends 10,000 and the Rust SDK 2,000.

On a million memories and 4 cores, 4 clients that never pause get nearly all answers checked, and 8 such clients about 71 of 95, 91 with `deadline_ms = 350`, or all with a long deadline. Checking all of them with the default probably takes about one core for each client that never pauses
([numbers](plans/v2.2-running-cost.md)). Up to `v2.2.0-alpha.5` the default was 80, and most of these answers went out unchecked.

---

## 4. Backup and Restore

Choose the backup method that fits your operation: live per-agent SQLite snapshots for routine backups, portable JSONL exports for moving or cloning an agent bank, or a cold archive of the whole server before a major upgrade.

### 4.1 Live per-agent SQLite backup (no downtime)

Take a consistent SQLite snapshot of one agent or every agent while the daemon is running:

```sh
# List agent IDs
agent-memoryd agent list

# Back up one agent, or every agent
agent-memoryd maintain backup --agent-id <agent_id>
agent-memoryd maintain backup --all
```

Each snapshot is written to `<data_root>/backups/<agent_id>-<timestamp_ms>.db` under the `0700` `<data_root>` directory. Keep restricted permissions (`0600`) when copying snapshot files to off-host storage on your backup schedule.

**Restore an agent from a SQLite backup:**
1. Stop `agent-memoryd`.
2. Find the agent's exact store folder under `<data_root>/agents/` (named `<name-slug>--<hash>/memory.db`, where `<hash>` is the first 12 hex characters of `blake3(agent_id)`). If multiple banks share a display name (for example after cloning with `agent import --as-agent`), look up the exact `location` in `registry.db`:
   ```sh
   sqlite3 ~/.local/share/agent-memory/registry.db "SELECT agent_id, location FROM stores;"
   ```
3. Replace `memory.db` with the backup `.db` file and remove any stale `memory.db-wal` and `memory.db-shm` files beside it:
   ```sh
   cp <data_root>/backups/<agent_id>-<timestamp>.db <data_root>/agents/<agent_dir>/memory.db
   rm -f <data_root>/agents/<agent_dir>/memory.db-wal <data_root>/agents/<agent_dir>/memory.db-shm
   ```
4. Start `agent-memoryd` and verify with `agent-memory recall`.

### 4.2 Portable bank export & import (verified by `blake3`)

Export an agent's bank as a self-checking `agent-memory-export/1` JSONL stream (`--out` writes a `0600` file directly; without `--out`, data and the `blake3` footer go to `stdout` and status prints to `stderr`). Because `agent import --path` is resolved by the **daemon** on the server side, pass an absolute server-local path; to import onto another server, copy the file to that server first or upload it with `agent-memoryd agent upload` and pass `--upload <id>`:

```sh
# Export active + historical memories (add --episodes --vectors --events to include raw episodes/vectors)
agent-memoryd agent export <agent_id> --out "$PWD/agent-backup.export"

# Restore into a new bank on the same server (non-destructive clone)
agent-memoryd agent import --path "$PWD/agent-backup.export" --as-agent <new_agent_id>
```

### 4.3 Full server cold backup (data root + keys & config)

Before a major upgrade or host migration, stop `agent-memoryd` and archive both `<data_root>` and your config/keys directory. **Exclude `<data_root>/models`** — models are immutable, `blake3`-verified, and ~1 GB, so excluding them keeps the backup small and fast:

```sh
# Stop the daemon first, then archive data root (without models/) and config/keys
tar -czf agent-memory-backup-$(date -u +%Y%m%dT%H%M%SZ).tar.gz \
  --exclude='.local/share/agent-memory/models' \
  -C "$HOME" .local/share/agent-memory .config/agent-memory
```

To restore onto a clean host, unpack the archive into `$HOME`, reinstall the models (Section 2.3), and start `agent-memoryd serve`.

---

## 5. Updating and Going Back (Rollback)

### 5.1 Update a server

1. **Back up first:** Run `agent-memoryd maintain backup --all` (or take a cold backup after stopping the daemon in step 3).
2. **Stage the new files side by side:** Download and verify (`sha256sum -c --ignore-missing SHA256SUMS`) the new binaries and any new model tarballs into a separate versioned folder next to the old ones, so going back is only a path switch.
3. **Stop the service:**
   - Current versions answer in-flight calls and wait up to 2 s for background work before exiting; an interrupted conversation is read again after restart.
   - **`v2.1.0-alpha.8` waits for the model instead, for a minute and more.** Send a second `SIGTERM` after 6 seconds so it exits at once. What was saved is safe, and the interrupted conversation is read again after at most two minutes. With systemd:
     ```sh
     systemctl stop --no-block <service>; sleep 6; systemctl kill --signal=TERM <service>
     ```
4. **Switch the binary path and start the new server** on the same `<data_root>`. From `v2.1.0-alpha.8` onward, nothing in the data has to be converted.
5. **Install any new models and restart:** If upgrading from `v2.1.x` or `v2.2.0-alpha.1/.2`, install `verifier-v5-multilingual` (and optionally `verifier-deep-v1`), remove any `recall.verifier_model_dir` / `AGENT_MEMORY_VERIFIER_DIR` pointing at an old verifier, restart `agent-memoryd`, and run `agent-memoryd model gc` to remove unused old models.
6. **Verify:** Check the startup log, run `agent-memoryd model list`, and test `agent-memory recall` on a known memory.

### 5.2 Going back (rollback)

`v2.1.0-alpha.8` to `v2.2.0-alpha.6` share the same on-disk SQLite schema (12), so going back is a switch of the program. **Today's `main`, not released, raises it to 13**, and older programs refuse a store that it has opened: every call fails with `the store's schema is newer than this build`. So back up before you try it (Section 4), and restore the backup to go back.

**Within the same schema there is one exception:** `v2.2.0-alpha.5` and older can't search by meaning in the memory of an agent whose *first* memory was saved on `v2.2.0-alpha.6` or newer. Agents that already had memories before the update are fine in both directions. If any agent got its first memory since the update, or was imported without `--vectors` since then, read [the part below](#agents-that-were-created-on-the-newer-version) before you go back.

1. Stop the new `agent-memoryd` cleanly (`SIGTERM` / `systemctl stop`).
2. Switch the binary path (or symlink) back to the previous version's folder.
3. If you changed `config.toml` for settings the older binary does not support (for example `verifier-deep-v1` when rolling back to `v2.2.0-alpha.3` or earlier, or `verifier-v5-*` when rolling back to `v2.1.0-alpha.8`), restore the previous `config.toml` and model paths.
4. If you also need to undo data changes made while on the new version, restore the pre-update backup from Section 4 (`maintain backup` `.db` or cold archive) before starting.
5. Start the previous `agent-memoryd` binary and verify with `agent-memory recall` and `agent-memory status --format json`.

#### Agents that were created on the newer version

`v2.2.0-alpha.6` brought a new built-in centre for the embeddings. A bank keeps the one that its first memory was saved with, and `v2.2.0-alpha.5` and older don't know the new one.

**What happens on `v2.2.0-alpha.5` or older:**

- Recall finds memories by their words only. Its JSON reply has `"degraded": ["vector_unavailable"]`. `status` doesn't show it.
- **The first memory that is saved there, or learned from a conversation, ends this warning, but not the problem.** From then on, Recall searches by meaning only what was saved since going back. So don't take a missing warning as a sign that all is well.

**What happens when you update again:**

- To `v2.2.0-alpha.6`: what the newer version had saved is searched by meaning again. What was saved in between on the older version is not: it is found by its words only, and there is no warning.
- To a version after `v2.2.0-alpha.6`: the server repairs such a bank by itself, in the background, from the first call of its agent on. It copies the vectors of one side to the other, without encoding anything again. 10,000 memories take about 10 seconds and 125,000 took 2.3 minutes, and recalls and saves stay as fast meanwhile. **Afterwards the bank has the one space that every version searches by meaning.** To go back to `v2.2.0-alpha.6` or older, the schema must still be 12 (see above). The disk needs about 2 KB of free space for each memory. `memory.db` stays that much larger, and new memories fill the space.

**Which banks are affected** (this only reads, and needs `sqlite3` 3.37 or newer):

```sh
for db in <data_root>/agents/*/memory.db; do
  echo "$db"
  sqlite3 "file:$db?mode=ro" "
    SELECT substr(s.center_hash, 1, 8), count(*)
    FROM embedding_spaces s JOIN memory_vectors v ON v.space_id = s.id
    WHERE s.name NOT LIKE '%#aside' GROUP BY 1"
done
```

`registry.db` says which folder belongs to which agent ([Section 4.1](#41-live-per-agent-sqlite-backup-no-downtime)). For each bank:

- Only `f7c1a2df`: begun on `v2.2.0-alpha.5` or older. Fine on every version.
- Only `19d08f15`: begun on `v2.2.0-alpha.6` or newer. Fine there, words only on older versions.
- Both: memories were saved on both sides. `v2.2.0-alpha.6` and older don't search all of them by meaning. A newer version is moving them: ask again later, and only `f7c1a2df` is left.
- No line: nothing has been encoded yet.

**How to repair one on `v2.2.0-alpha.6` or older**, or before you go back to `v2.2.0-alpha.5`: export it and import it as a new agent, without `--vectors`, on the version that you want to stay on. All its memories are then encoded again, which took about 20 seconds for 2,500 memories on four processor cores.

1. Stop the agent, so that nothing is saved after the export. Wait until `agent-memoryd status --agent <agent_id>` shows `0 running` and the number of `ready jobs` no longer falls. One can stay: a background reflection that waits for a worker. Conversations that are still waiting when you export are not learned in the copy.
2. Export and import:
   ```sh
   agent-memoryd agent export <agent_id> --episodes --out "$PWD/agent.export"
   agent-memoryd agent import --path "$PWD/agent.export" --as-agent <new_agent_id>
   ```
3. Wait for the same with `<new_agent_id>`, and run the query above again. The copy must have one line, with the code of your version (`f7c1a2df` up to `v2.2.0-alpha.5`, `19d08f15` from `v2.2.0-alpha.6` on), and the count behind it must no longer grow.
4. The copy has no keys yet. Give it one, and point the agent to it. Keep the old bank until you are sure of the copy, and delete the export file, which holds all memories as plain text.

### 5.3 After an update: conversations that could not be learned from

`agent-memoryd status --agent <id>` counts jobs that failed for good as `dead` and warns with `dead_jobs`. Up to
`v2.1.0-alpha.8` most long agent turns ended there ([why](plans/v2.2-capture-cost.md#why-an-office-server-paid-minutes)). They stay
untouched until you ask for another try, for one agent or with `--all`:

```sh
agent-memoryd maintain requeue --agent-id <id>
```

They are read one after the other in the background, on the same single thread. What they teach counts from the day it was said, so it does not close
anything that was saved since. Dead jobs are deleted after 30 days.

### 5.4 After an update: memories that nobody said

Up to `v2.1.0-alpha.8` the local curator wrote what it learned from conversations in its own words. It made up entries such as "Procedure: Upsert-procedure. Steps: …"
and closed true memories in favor of them ([why](plans/v2.2-made-up-notes.md)). Such a server takes them back per agent, or with `--all`:

```sh
agent-memoryd maintain backup --agent-id <id>              # a copy first
agent-memoryd maintain relearn --agent-id <id> --dry-run   # counts, changes nothing
agent-memoryd maintain relearn --agent-id <id>
```

It closes what the model wrote, opens again what that had closed, and reads the conversations from that time once more, in the background and after new ones: `0.4` to `1.3 s` of processor time for a
short talk and about `4 s` for a long agent turn with tool calls (up to ~`14 s` for a long report without tool calls). Until they are read, a fact that one of them ended may be current again. Nothing is deleted. If you don't like the result, `maintain relearn-undo` with the same arguments puts the
earlier state back, except where something has changed since. Don't delete conversations or closed memories before you run it: it needs both.

---

## 6. Connect Agents (3-Layer Integration Stack)

### Layer 1 · Enroll Agent + CLI + Portable Skill
In any project repository:
```sh
agent-memory init my-agent
```
- Writes non-secret `.agents/agent-memory/my-agent/agent-memory.json` (safe to commit) and stores private device keys outside the repo.
- For containers, sandboxed worktrees, or host-managed orchestrators, provision a service admin key and issue short-lived session-bound tokens instead:
  ```sh
  # One-time daemon setup with a 0600 service-admin key for the host
  agent-memoryd init --service-admin /etc/agent-memory/service-admin.key

  # Provision an arbitrary opaque bank ID (1..=128 chars from [A-Za-z0-9_-]) and issue a token
  agent-memoryd agent create "Worker Bank" --agent-id bank-0195f1a2b3c4
  agent-memoryd token issue bank-0195f1a2b3c4 --ttl-s 1800 --session sess-01 --label worker
  ```
- Inside untrusted worktrees, run both CLI and MCP in **strict host-token mode** (`--strict-host-token --token-file <path> --server <url> [--pin sha256:<hex>]`). Strict mode fails closed unless a host token, explicit server endpoint, and TLS pin (for `tls://`) are present; skips `.agents/` and `.git` workspace scans completely so a poisoned worktree cannot hijack `server.urls`; and hot-reloads `--token-file` on every call (retrying once on `unauthenticated`).
- Copy [skills/agent-memory/SKILL.md](../skills/agent-memory/SKILL.md) into your agent's skills directory (`.agents/skills/agent-memory/SKILL.md`, `.claude/skills/agent-memory/SKILL.md`, or `~/.gemini/skills/agent-memory/SKILL.md`) or add this one line to `AGENTS.md` / `CLAUDE.md`:
  > `Your long-term memory is agent-memory: run \`agent-memory primer\`, then remember and recall as it says.`

### Layer 2 · Passive Harness Capture Hooks (Subconscious Memory)
Install native capture hooks with one command:
```sh
# Claude Code (writes .claude/settings.local.json; supports --scope local|project|user)
agent-memoryd setup --harness claude-code

# OpenAI Codex (writes ~/.codex/config.toml notify hook)
agent-memoryd setup --harness codex
```
Hooks capture test/build outcomes (`PostToolUse`) and conversation transcripts (`Stop` / `SessionEnd` / `notify`) in `< 5 ms`. When `[worker] extractor = "curator"` is active, `curator-worker` learns from those captured episodes asynchronously on CPU. `curator-0.5b-v3-q8` picks the sentences worth remembering and they are saved as facts, word for word (keeping the speaker's `author` name when a host sends one, shown as `(said by <name>)` in Recall). Text of somebody else that a speaker quotes, forwards or pastes is not saved as a fact, and tool calls (`[tool_use ...]`) and tool results are skipped during distillation; all of them stay in the stored episode and can still be searched. The curator also closes older facts that a conversation ends without repeating them ("he left the bakery") and settles plain conflicting facts from the same speaker when the verifier is sure they disagree. Other curators write facts, procedures and relationships themselves.

### Layer 3 · Thin Stdio MCP Plugin (`agent-memory mcp`)
Generate the exact MCP config block for Claude Desktop, Cursor, Windsurf, or Antigravity:
```sh
# Local enrolled agent
agent-memory mcp --print-config --agent my-agent

# Hardened sandbox / container with rotated host token file
agent-memory mcp --print-config --strict-host-token \
  --token-file /run/secrets/memory.token --server unix:/run/agent-memoryd/daemon.sock
```
Outputs:
```json
{
  "mcpServers": {
    "agent-memory": {
      "command": "agent-memory",
      "args": ["mcp", "--agent", "my-agent"]
    }
  }
}
```
Exposes `memory_context`, `memory_recall`, `memory_remember`, `memory_about`, `memory_reflect`, `memory_forget`, `memory_check`, `memory_reconcile`, and the `agent-memory://primer` resource with authoritative server-side `<<<MEMORY ... MEMORY>>>` fencing. An agent can also [delete for good](#deleting-for-good) over MCP.

### Layer 3b · Standalone Remote HTTPS Streamable HTTP MCP (`POST /mcp`)
For remote or web agents (or hosting behind a `cloudflared` tunnel, Caddy, or Tailscale Serve) that cannot spawn the local CLI binary, enable `agent-memoryd`'s opt-in Streamable HTTP MCP listener (separate from AMP v1, off by default, zero new dependencies):
```toml
[mcp_http]
listen = "127.0.0.1:7721"           # Loopback HTTP behind cloudflared/Caddy/Tailscale, OR "0.0.0.0:7721" with tls = true
tls = false                         # Direct rustls HTTPS when true; tls = false is fail-closed limited to 127.0.0.1 / ::1
# tls_cert = "/path/to/fullchain.pem" # Optional for tls = true (e.g. tailscale cert / Let's Encrypt)
# tls_key = "/path/to/privkey.pem"
allowed_origins = ["https://claude.ai", "https://chatgpt.com"]
public_url = "https://memory.example.com"        # Optional RFC 9728 /.well-known/oauth-protected-resource
# oauth_issuer = "https://auth.example.com"      # Optional OAuth 2.1 issuer URL
```
Mint a revocable long-lived per-agent MCP API key (hot-reloaded live with zero daemon restart, hashed with `blake3` in `0600` `mcp-keys.json`):
```sh
agent-memoryd agent create "My Remote Agent" --agent-id my-agent
agent-memoryd mcp-key create my-agent --label claude-web   # or add --ttl-days 90
agent-memoryd mcp-key list
agent-memoryd mcp-key revoke <key_id>                      # takes effect immediately
```
Or issue a short-lived (up to 24h) AMP token via `agent-memoryd token issue <agent_id>`. Point any Streamable HTTP MCP client (`2024-11-05` through `2026-07-28`) at `https://memory.example.com/mcp` with `Authorization: Bearer <amk_key_or_amt_token>`. The server automatically delivers MCP-native `instructions` on `initialize` (zero extra skills required), refuses admin tokens (`403`), binds `mcp-session-id` per principal, and scopes strictly to the key's bank.

### Deleting for good

`forget` retracts a memory: it no longer comes up, and `agent-memory revise m-... --action restore` brings it back. The conversation it came from stays, and Recall can still quote it. When something has to be gone, delete it for good. **There is no way back** except a backup.

| | First, only look | Then delete |
| --- | --- | --- |
| Command line | `agent-memory forget m-... --purge --dry-run` | `agent-memory forget m-... --purge` |
| MCP (stdio and HTTP) | `memory_forget` with `refs` and `purge: true` | the same call with the `confirm` code from the first answer |

Over MCP the first call never deletes anything. It shows every sentence that would go and gives the code. The second call looks again before it deletes. If it finds something that was not shown, it deletes nothing either, marks the new lines and gives a new code. A conversation about the delete can cause that, when it is captured between the two calls.

Rarely the delete still finds a sentence that was not shown: when the server had no time to compare every stored message, which the answers before say if it happened then ("not every stored message could be compared"), or when something was captured just before the delete. The last answer quotes that sentence with "(not shown before)", so that it can be saved again.

**What it removes**
- the memory with its details, and its place in search and in the graph,
- every sentence in the stored conversations that says the same, also in other words. It becomes `[…]`, and the rest of the message stays,
- what background learning made of those sentences.

**What it can miss, or take by mistake**
- **Other words.** In our tests 96 of 138 sentences that said the same in other words were taken out, and 3 of 179 about something else in the same conversation went by mistake (multilingual verifier). On memories that the comparison was not fitted on it was 20 of 25 and 5 of 36. What was true once, or is about somebody close, goes more often: "it used to cost 39 euros" with "it costs 39 euros". So does a sentence in which only the names change places: "Olaf coaches Birgit" with "Birgit coaches Olaf". So read what the first call shows. If a sentence is another fact, save it again after the delete. The first call also shows sentences that come close and stay, and that were 40 of the 42 that were left. The delete itself only says where they are, so that its answer doesn't bring them back. A sentence that has no word in common with the memory is neither found nor shown. Without the embedder and a verifier only the same words are found. The answer says when not everything could be compared.
- **To finish such a delete**, read the sentences that the first call shows as staying. Most of them are other facts, about 2 for each delete in our tests: leave those alone. Save only the ones that still say what has to go, and delete those memories together with the first one:

  ```sh
  agent-memory remember "The code for the front door is 5512 now."   # ok m-2c08f8b074
  agent-memory forget m-c1b53e0cd9 m-2c08f8b074 --purge --dry-run     # look once more
  agent-memory forget m-c1b53e0cd9 m-2c08f8b074 --purge
  ```

  Most reworded sentences go with the first delete, and about 3 in 10 need this. In our tests every way to take more of them at once also took more true facts.
- **What stays on purpose:** memories that somebody saved, a newer value for the same thing, and what another person said about themselves. The first answer names their refs, so that you can add them to the same delete if they still say it. A message of another person that has no memory is only quoted: to delete it, save its sentence with `remember` and delete that new memory.
- **Messages of a more trusted source**, such as what the admin recorded. They stay, and the answer counts them. The admin can delete them.
- **Places it doesn't search:** notes, reminders, the agent's identity, the names of people and things, exports, backups, and whatever the harness itself keeps of the conversation.
- **What is said again** more than an hour later is learned again.

**Who may delete:** an agent only in its own bank, and only what is not from a more trusted source than itself. A rule of the admin, for example, is refused with the reason, and nothing changes. There is no switch that takes the permanent delete away from one agent: whoever can retract a memory can also delete it. An admin can delete in every bank. All rules are in [ingestion §14.2](agent-memory-ingestion.md#142-what-was-said-about-a-deleted-memory).

---

## 7. Observability, Pilot vs Release Telemetry & Direct AMP v1 Hosts

### Privacy-Safe Runtime Metrics (`StatusOutput.metrics`)
`agent-memory status --format json` (and AMP `Status`) exposes structured `metrics` with **zero raw memory text or secrets**:
- `verbs`: per-verb call counts, p50/p95 latency (ms), and error-code counts (`Recall`, `Context`, `Remember`, `Capture`, `Reconcile`, `AgentDelete`, `AgentExport`, `AgentImport`, etc.).
- `recall`: hit vs empty count, `answer_status` breakdown (`answerable`, `conflict`, `abstain`, `ambiguous`; recalls without one count in the total only), `Reflect` `helped` vs `misled` counts, and background conflict/supersession totals.
- `curator`: background queue depth, pending/dead jobs, distillation duration p50/p95, episodes distilled, lessons distilled, background review rounds and what they closed, process RSS (`rss_bytes`), and loaded model states.
- **Tenant isolation:** Agent-scoped callers see only their own bank's counters; admin callers with empty `meta.agent` receive server-wide aggregates.

To alert on latency, run this on a schedule over the dogfood log (`[dogfood] log = true`). It exits 1
when Recall is over a limit:
```sh
agent-memoryd dogfood report --since 1h --check-slo --max-p50-ms 25 --max-p95-ms 75 --max-vector-late-pct 1
```
The same report counts why Recall abstained (`abstain_reasons`).

### Pre-Release Pilot vs Official Release Telemetry (`[dogfood]`)
```toml
[dogfood]
log = true
text = false   # Recommended for production: metadata-only (text fields replaced by blake3 hashes).
               # NOTE: when `log = true` and `text` is omitted, `text` defaults to `true` (secret-redacted
               # Recall/Context/Remember/Capture/Reconcile text is logged to `dogfood.jsonl`).
               # Set `text = false` explicitly for metadata-only logging.
```

### Memory Explorer (`[inspect_http]`)
An opt-in page and JSON API for looking at what an agent remembers: live service numbers, the memory stream with time travel, the entity graph, where each memory came from, and a Recall lab. It has its own listener and is off by default ([pictures](plans/v2.2-ui-preview)).
```sh
(cd apps/memory-ui && npm ci && npm run build)      # once; writes the self-contained dist/
agent-memoryd serve --inspect-http-listen 127.0.0.1:8444 --inspect-http-no-tls \
  --inspect-http-static apps/memory-ui/dist
agent-memoryd ui login                              # prints the address to open, good for one minute
```
The same as configuration, here for a network address:
```toml
[inspect_http]
listen = "0.0.0.0:8444"                 # "off" is the default
tls = true                              # tls = false is refused anywhere but 127.0.0.1 / ::1
# tls_cert = "/path/to/fullchain.pem"   # without these the server's own pinned certificate is used
# tls_key = "/path/to/privkey.pem"
static_dir = "/opt/agent-memory/memory-ui"
public_url = "https://memory.example.com:8444"   # what `ui login` prints; needed behind a proxy or for 0.0.0.0
# allowed_origins = ["https://tools.example.com"]   # only for a page served from another address

[dogfood]
log = true                              # gives the overview its 1 h / 24 h / 7 d windows
```
- **Who sees what:** an admin sees every bank. An agent's `amk_` key or token sees its own bank and gets `403` for any other. Programs send `Authorization: Bearer <token>` to `/api/inspect/*`; the page holds an `HttpOnly` cookie instead ([access §6.9](agent-memory-access.md#69-http-clients-and-browser-sessions)).
- **Looking leaves no trace:** nothing opened or tried in the inspector changes what agents recall, the metrics or the logs. Pin, feedback and forget do change memory, and each is a row of the access log.
- **Admin sessions** read for up to 8 hours and write for 5 minutes after the login; log in again to write.

### Direct AMP v1 Host Integration & Bank Cloning
Hosts implementing the binary AMP v1 wire protocol directly (e.g., Unix socket `Hello` → P-256 `Auth` → `Call.json_request` / `Render::Json`, `AgentExport` streaming with `blake3` footer verification, and non-destructive bank cloning via `AgentImport(as_agent = "<new_bank_id>")`) can validate byte-exact framing against [docs/amp-v1-wire-vectors.md](amp-v1-wire-vectors.md) and [docs/fixtures/amp-v1-golden-vectors.json](fixtures/amp-v1-golden-vectors.json).
