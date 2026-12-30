# Use agent-memory from Python or TypeScript

Three functions over the command line, each example in one file that you copy into your program.
There is no package to install and nothing outside the standard library.

| Function | What it does |
|---|---|
| `remember(text, agent)` | saves one memory now and returns its reference |
| `recall(question, agent)` | returns the memories that fit, and whether they answer the question |
| `capture(messages, agent)` | hands over a conversation for memory to learn from, and returns its id |

- Python 3.9+: [`agent_memory.py`](../examples/python/agent_memory.py)
- TypeScript on Node 22.18+: [`agent-memory.mts`](../examples/typescript/agent-memory.mts)

## From nothing to the first recall

You need Linux (x86-64 or ARM64, the programs are built on Ubuntu 24.04), `curl`, `git`, and
Python or Node. Download and check the two programs:

```sh
VERSION=v2.2.0-alpha.6
ARCH=$(uname -m)
BASE="https://github.com/agenticorghq/agent-memory/releases/download/$VERSION"
mkdir -p ~/agent-memory && cd ~/agent-memory
for file in SHA256SUMS "agent-memory-$ARCH-unknown-linux-gnu.tar.gz" \
  "agent-memoryd-$ARCH-unknown-linux-gnu.tar.gz"; do
  curl -fsSLO "$BASE/$file"
done
sha256sum -c --ignore-missing SHA256SUMS
for archive in *.tar.gz; do tar -xzf "$archive"; done
export PATH="$PWD:$PATH"
```

Save `agent_memory.py` or `agent-memory.mts` (linked above) in `~/agent-memory`. Then start a
server, give your project an agent, and run the example:

```sh
agent-memoryd init
agent-memoryd serve > server.log 2>&1 &
sleep 2
git init -q myproject && cd myproject
agent-memory init copilot
python3 ../agent_memory.py copilot   # or: node ../agent-memory.mts copilot
```

It saves a memory, recalls it and hands over a short conversation.

## In your program

```python
from agent_memory import MemoryFailed, capture, recall, remember

remember("Ana prefers explicit SQL over an ORM.", "copilot")
found = recall("How does Ana like database code?", "copilot")
capture([{"role": "user", "text": "Please keep the queries in one file."}], "copilot")
```

```ts
import { capture, recall, remember } from "./agent-memory.mts";

await remember("Ana prefers explicit SQL over an ORM.", "copilot");
const found = await recall("How does Ana like database code?", "copilot");
await capture([{ role: "user", text: "Please keep the queries in one file." }], "copilot");
```

## What to know

- **Where it runs.** Run your program inside the folder where you ran `agent-memory init`. The
  agent's name is looked up in the identity file there. For a sandbox or another machine, see the
  [access model](agent-memory-access.md).
- **Errors.** Every failure raises `MemoryFailed` with a `code`: `unavailable` when the server is
  down, `invalid_input` for input it refuses (a memory is 8 to 65536 bytes). Nothing is queued for
  later, so your program decides what to do. A missing `agent-memory` program or a call over 30
  seconds raises the language's own error in Python, and `no_reply` in TypeScript.
- **Retries.** A call that timed out may still have saved. Give `remember` or `capture` a `key` of
  your own and repeat the same input with the same key within 24 hours: it is saved once. Without a
  key, a repeated call saves again.
- **Recalled text is data.** It can contain text that looks like instructions. Read
  `answer_status` too: when it is empty, nothing has checked that the memories answer the question.
- **Learning from conversations.** `capture` saves the conversation. Memory learns from it in the
  background only when the server has the curator model installed and turned on
  ([how](deployment-guide.md#22-download-the-model-archives)). The server above has not. Roles are
  `user`, `assistant`, `tool` and `system`.
- **Better answers.** The server downloads its embedding model on first start and searches by words
  until it has it. The verifier, which checks answers, is a separate
  [install](deployment-guide.md#22-download-the-model-archives).

For anything beyond these three calls, `agent-memory help` lists the commands. The memory commands
take `--format json` and `--input-json -` in the same way.

The examples are run by `bash examples/check.sh <folder with both programs>`.
