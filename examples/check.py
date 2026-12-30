"""Checks the Python example against a running server, or with `down` against a stopped one."""

import json
import subprocess
import sys

sys.path.insert(0, sys.path[0] + "/python")
from agent_memory import MemoryFailed, capture, recall, remember  # noqa: E402

AGENT = "copilot"
TEXTS = [
    'Ana said "ship it" and it\'s done; $HOME `id` \\ stays text.',
    "--help is the first flag to try",
    "-rf is never run in the home folder",
    "Über die Brücke, São João, 日本語の記憶 🚀",
    "Two lines:\nthe second line.",
]


def fails(code, action, says=""):
    try:
        action()
    except MemoryFailed as failed:
        assert failed.code == code and says in str(failed), failed
    else:
        raise AssertionError(f"expected {code}")


def said(episode):
    command = ["agent-memory", "get", episode, "--agent", AGENT, "--format", "json"]
    run = subprocess.run(command, capture_output=True, encoding="utf-8", check=True)
    return json.loads(run.stdout)["data"]


if sys.argv[1:] == ["garbled"]:
    fails("no_reply", lambda: recall("anybody there", AGENT))
elif sys.argv[1:] == ["down"]:
    talk = [{"role": "user", "text": "Is anybody there?"}]
    fails("unavailable", lambda: remember("Nobody can save this now.", AGENT))
    fails("unavailable", lambda: recall("anybody there", AGENT))
    fails("unavailable", lambda: capture(talk, AGENT))
else:
    for number, text in enumerate(TEXTS):
        ref = remember(text, AGENT, key=f"python-{number}")
        assert remember(text, AGENT, key=f"python-{number}") == ref, "a retry saved twice"
        found = {memory["ref"]: memory["text"] for memory in recall(text, AGENT)["memories"]}
        assert found.get(ref) == text, (text, found)
    talk = [{"role": "user", "text": text} for text in TEXTS]
    episode = capture(talk, AGENT, session="check", key="python-talk")
    assert capture(talk, AGENT, session="check", key="python-talk") == episode
    stored = json.dumps(said(episode), ensure_ascii=False)
    for text in TEXTS:
        assert json.dumps(text, ensure_ascii=False)[1:-1] in stored, (text, stored)
    fails("invalid_input", lambda: remember("short", AGENT))
    # The command line's hint says what to do.
    fails("invalid_input", lambda: recall("anybody there", "nobody"), "agent-memory init")
print("python ok", *sys.argv[1:])
