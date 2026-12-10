#!/usr/bin/env python3
"""The built-in worker's `command` extractor through Claude Code (round 37, dogfooding).

`[worker] extractor = "command"` runs this with the envelope `{"schema", "schema_json", "system",
"input"}` on stdin (ingestion §7.1); it asks `claude -p` for the payload, constrained by the
schema, and prints the payload JSON. It uses the Claude Code login of the user the server runs as,
so it needs no API key. `--bare` skips hooks, so the extraction call is never captured itself, and
`--no-session-persistence` leaves no transcript behind.

Exit 75 (retry later) when claude is missing, times out or answers with no JSON; the worker retries
the job. Environment: AGENT_MEMORY_CLAUDE (the binary, default `claude`), AGENT_MEMORY_CLAUDE_MODEL
(default `haiku`), AGENT_MEMORY_CLAUDE_TIMEOUT_S (default 100, below worker.timeout_s = 120).
"""

import json
import os
import subprocess
import sys
import tempfile

RETRY = 75


def payload_of(stdout: str):
    """The payload in `claude -p --output-format json`'s answer."""
    out = json.loads(stdout)
    if isinstance(out, dict) and out.get("is_error"):
        raise ValueError(out.get("result") or "claude reported an error")
    if isinstance(out, dict) and isinstance(out.get("structured_output"), (dict, list)):
        return out["structured_output"]
    text = out.get("result", "") if isinstance(out, dict) else ""
    text = text.strip()
    if text.startswith("```"):
        text = text.split("\n", 1)[1] if "\n" in text else ""
        text = text.rsplit("```", 1)[0]
    return json.loads(text)


def main() -> int:
    try:
        env = json.load(sys.stdin)
        schema = env.get("schema_json") or json.dumps(env.get("schema") or {})
        system = env.get("system") or ""
        task = json.dumps(env.get("input"), ensure_ascii=False)
    except (ValueError, AttributeError) as e:
        print(f"claude-extract: bad envelope: {e}", file=sys.stderr)
        return 1
    argv = [
        os.environ.get("AGENT_MEMORY_CLAUDE", "claude"),
        "-p",
        "--bare",
        "--no-session-persistence",
        "--tools", "",
        "--output-format", "json",
        "--model", os.environ.get("AGENT_MEMORY_CLAUDE_MODEL", "haiku"),
        "--system-prompt", system,
        "--json-schema", schema,
    ]
    prompt = "Extract from this input. Answer with the JSON payload only.\n\n" + task
    timeout = int(os.environ.get("AGENT_MEMORY_CLAUDE_TIMEOUT_S", "100"))
    try:
        # A scratch directory: no CLAUDE.md, no project settings, nothing to read.
        with tempfile.TemporaryDirectory() as cwd:
            r = subprocess.run(argv, input=prompt, capture_output=True, text=True, timeout=timeout, cwd=cwd)
    except FileNotFoundError:
        print("claude-extract: claude is not installed (set AGENT_MEMORY_CLAUDE)", file=sys.stderr)
        return RETRY
    except subprocess.TimeoutExpired:
        return RETRY
    if r.returncode != 0:
        print(f"claude-extract: claude exited {r.returncode}: {r.stderr[-500:]}", file=sys.stderr)
        return RETRY
    try:
        payload = payload_of(r.stdout)
    except (ValueError, KeyError) as e:
        print(f"claude-extract: no JSON payload: {e}", file=sys.stderr)
        return RETRY
    json.dump(payload, sys.stdout, ensure_ascii=False)
    return 0


if __name__ == "__main__":
    sys.exit(main())
