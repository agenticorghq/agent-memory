# Use agent-memory from Python or TypeScript

Three functions over the command line, each example in one file that you copy into your program.
There is no package to install and nothing outside the standard library.

| Function | What it does |
|---|---|
| `remember(text, agent)` | saves one memory now and returns its reference |
| `recall(question, agent)` | returns the memories that fit, and whether they answer the question |
| `capture(messages, agent)` | hands over a conversation for memory to learn from, and returns its id |

- Python 3.9+: [`agent_memory.py`](../examples/python/agent_memory.py)
- TypeScript on Node 22.18+: [`agent-memory.mts`](../examples/typescript/agent-memory.mts). To check
  your program with `tsc`, turn on `allowImportingTsExtensions` (with `noEmit`) or
  `rewriteRelativeImportExtensions`, or it refuses the `.mts` import.

## From nothing to the first recall

You need Linux, `curl`, `git`, and Python or Node. The x86-64 programs need glibc 2.34 or later,
so Ubuntu 22.04 and Debian 12 should work; they were tried on Ubuntu 24.04. The ARM64 programs
have not been tried. Download and check the two programs:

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

Start a server, give your project an agent, save the example in the project and run it:

```sh
agent-memoryd init
agent-memoryd serve > server.log 2>&1 &
sleep 2
git init -q myproject && cd myproject
agent-memory init copilot
EXAMPLES=https://raw.githubusercontent.com/agenticorghq/agent-memory/main/examples
curl -fsSLO "$EXAMPLES/python/agent_memory.py"
python3 agent_memory.py copilot
```

For TypeScript, the last two lines are:

```sh
curl -fsSLO "$EXAMPLES/typescript/agent-memory.mts"
node agent-memory.mts copilot
```

It saves a memory, recalls it and hands over a short conversation. It prints these lines, with
your own references and id:

```text
saved m-2be27d8676
recalled m-2be27d8676 Run formatting before the unit tests.
captured e-579e6a9539
```

If it does not, read `~/agent-memory/server.log`: the reason a server did not start is only there,
for example that its port, 7720, is taken.

**Time to the first recall:** 3.7 seconds from the first command to the end of the example, with
the public `v2.2.0-alpha.6` and an empty home directory on Ubuntu 24.04 (x86-64, 4 cores, 15 GB).
1.2 seconds were the 13 MB download and 2 seconds the `sleep`. The network decides the download
time. The server's 211 MB search model arrived by itself 4 to 5 seconds after the start.

## The next day

Closing the terminal stops the server. To go on, start it again. Do not run `init` again.

```sh
cd ~/agent-memory
export PATH="$PWD:$PATH"
agent-memoryd serve > server.log 2>&1 &
cd myproject
```

## In your program

Put your program in `myproject`, beside the example file. A TypeScript program is a `.mts` file too.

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

- **Without a verifier, expect unrelated memories.** The server above has none, so a question
  returns up to 20 memories, most of them unrelated to it.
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
