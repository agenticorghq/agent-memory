"""agent-memory from Python: remember, recall and capture over the command line.

Copy this file into your program. It needs Python 3.9+, `agent-memory` on PATH, a running
server, and must run inside the folder where you ran `agent-memory init <handle>`.
"""

import json
import subprocess
import sys


class MemoryFailed(Exception):
    """The call did not succeed. `code` is e.g. "unavailable" or "invalid_input"."""

    def __init__(self, code, message, hint=None):
        super().__init__(f"{code}: {message}" + (f" ({hint})" if hint else ""))
        self.code = code


def _call(verb, fields, agent, *, session=None, key=None):
    command = ["agent-memory", verb, "--agent", agent, "--format", "json", "--input-json", "-"]
    if session:
        command += ["--session", session]
    if key:
        command += ["--idempotency-key", key]
    # The input goes over standard input, so no text is ever read as a flag.
    run = subprocess.run(
        command, input=json.dumps(fields), capture_output=True, encoding="utf-8", timeout=30
    )
    try:
        reply = json.loads(run.stdout)
        if reply["ok"] is True:
            return reply["data"]
        error = reply["error"]
        code, message, hint = error["code"], error["message"], error.get("hint")
    except (ValueError, KeyError, TypeError):
        raise MemoryFailed("no_reply", run.stderr.strip() or f"exit {run.returncode}") from None
    raise MemoryFailed(code, message, hint)


def remember(text, agent, *, key=None):
    """Saves one memory (at least 8 bytes of text) and returns its reference."""
    return _call("remember", {"text": text}, agent, key=key)["written"][0]["ref"]


def recall(question, agent):
    """Returns {"memories": [{"ref", "text", ...}], "answer_status": ..., ...}."""
    return _call("recall", {"query": question}, agent)


def capture(messages, agent, *, session=None, key=None):
    """Hands over a conversation, [{"role": "user", "text": "..."}, ...]; returns its id."""
    events = [{"episode": {"messages": messages}}]
    data = _call("capture", {"events": events}, agent, session=session, key=key)
    return data["accepted"][0]["episode"]


if __name__ == "__main__":
    handle = sys.argv[1] if len(sys.argv) > 1 else "copilot"
    print("saved", remember("Run formatting before the unit tests.", handle))
    for memory in recall("What runs before the tests?", handle)["memories"]:
        print("recalled", memory["ref"], memory["text"])
    talk = [
        {"role": "user", "text": "Which check comes first?"},
        {"role": "assistant", "text": "Formatting."},
    ]
    print("captured", capture(talk, handle))
