# Deploying `agent-memory` to Agents (v2.1 Production Guide)

This guide covers deploying `agent-memory` on pure CPU using the **3-layer agent integration stack**:
1. **Layer 1 · Light CLI + Portable Skill (`agent-memory` + `skills/agent-memory/SKILL.md`)** — works in any terminal, SSH box, CI job, or container (`1.2 MB` binary, zero ML runtime in the CLI).
2. **Layer 2 · Passive Harness Hooks (`agent-memoryd setup --harness claude-code|codex`)** — automatically captures tool outcomes and turn transcripts in the background and distills them subconsciously via the local CPU Curator.
3. **Layer 3 · Thin Stdio MCP Server (`agent-memory mcp`)** — plug-and-play MCP integration for Claude Desktop, Cursor, Windsurf, Antigravity, and MCP-native agent frameworks.

---

## 1. Build the Two Binaries

```sh
# 1. Server daemon with pure-Rust CPU SIMD embedder, System-1 5-class verifier, and System-2 GGUF curator
cargo build --locked --release -p agent-memoryd --features agent-memoryd/embed

# 2. Tiny light CLI (~1.2 MB stripped; zero SQLite/ML/async bloat) — also serves `agent-memory mcp`
cargo build --locked --profile cli -p agent-memory
```

Place `target/release/agent-memoryd` on your server/host `PATH` and `target/cli/agent-memory` on every agent's `PATH`.

---

## 2. Initialize the Daemon & Install Models

```sh
# Create data root, server identity, TLS cert, and owner admin key
agent-memoryd init
```

Install the pinned local CPU models into the server's content-addressed cache (`<data_root>/models/<blake3>`) using `agent-memoryd model install` (either from local directories/tarballs produced by `tools/package-models.sh` or from a configured mirror):

```sh
# Embedder (auto-downloads by default when embedding.download = "auto")
agent-memoryd model install --name granite-embedding-97m-multilingual-r2 --from ~/.cache/agent-memory/models/granite-r2

# System-1 5-class decision encoder (choose 87 MB verifier-v3 or 17.5 MB verifier-tiny-v3)
agent-memoryd model install --name verifier-v3 --from ~/.cache/agent-memory/models/verifier-v3

# Optional System-2 local GGUF Curator (500.8 MiB Q8_0, full 152k multilingual vocab)
agent-memoryd model install --name curator-0.5b-v2-q8 --from ~/.cache/agent-memory/models/curator-0.5b-v2-q8
```

When installed into `<data_root>/models/`, `agent-memoryd` **auto-discovers** `verifier-v3` (falling back to `verifier-tiny-v3`) and `curator-0.5b-v2-q8` automatically with zero manual file paths.

---

## 3. Choose a Production `config.toml` Profile

Config location: `$AGENT_MEMORY_CONFIG`, else `~/.config/agent-memory/config.toml` (Linux) or `~/Library/Application Support/agent-memory/config.toml` (macOS).

### Profile A · Fast Async-Only + Subconscious Distillation *(Recommended for Frontier-LLM Agents)*
- **Live `Recall`:** `~3.7 ms` p50 (`0.0 ms` synchronous ML, `100%` recall@10).
- **Background CPU:** `verifier-v3` (`18 ms`) bi-temporally supersedes outdated facts and links conflicts on `Remember`; `curator-0.5b-v2-q8` distills captured conversation episodes asynchronously off-path.

```toml
[recall]
verify_on_read = false

[curator]
mode = "local"
auto_curate_writes = false   # System-1 handles Remember writes; System-2 handles episodes + `reconcile`

[worker]
extractor = "curator"        # Distills captured episodes & hook transcripts asynchronously on CPU
```

### Profile B · Strict Standalone Recall (`165/176 = 93.75%` Blind Accuracy, `0` Unsupported)
- **Live `Recall`:** `~12.2 ms` p50 (`verifier-v3` verifies answers & abstentions synchronously on read + asynchronously on write).

```toml
[recall]
verify_on_read = true

[curator]
mode = "local"
auto_curate_writes = false

[worker]
extractor = "curator"
```

### Profile C · Ultra-Light Edge CPU (`17.5 MB` Verifier, No Generative Curator)
- **Live `Recall`:** `~3.5 ms` p50 (`0.35 ms` background System-1 inference).

```toml
[recall]
verifier_model_dir = "/path/to/verifier-tiny-v3"
verify_on_read = false

[curator]
mode = "off"
```

Start the daemon:
```sh
agent-memoryd serve
```

---

## 4. Connect Agents (3-Layer Integration Stack)

### Layer 1 · Enroll Agent + CLI + Portable Skill
In any project repository:
```sh
agent-memory init my-agent
```
- Writes non-secret `.agents/agent-memory/my-agent/agent-memory.json` (safe to commit) and stores private device keys outside the repo.
- For containers or headless CI sandboxes, issue a scoped token instead:
  ```sh
  agent-memoryd token issue my-agent --label ci-worker
  ```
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
Hooks capture test/build outcomes (`PostToolUse`) and conversation transcripts (`Stop` / `SessionEnd` / `notify`) in `< 5 ms`. When `[worker] extractor = "curator"` is active, `curator-worker` distills those captured episodes into durable facts, procedures, and relationships asynchronously on CPU.

### Layer 3 · Thin Stdio MCP Plugin (`agent-memory mcp`)
Generate the exact MCP config block for Claude Desktop, Cursor, Windsurf, or Antigravity:
```sh
agent-memory mcp --print-config --agent my-agent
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
Exposes `memory_context`, `memory_recall`, `memory_remember`, `memory_about`, `memory_reflect`, `memory_forget`, `memory_check`, `memory_reconcile`, and the `agent-memory://primer` resource with authoritative server-side `<<<MEMORY ... MEMORY>>>` fencing.
