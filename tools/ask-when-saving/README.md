# Do agents end what the news replaces?

Real agents are told 50 things and save them with the real MCP tools. [Results](../../docs/plans/v2.2-ask-when-saving.md). Repeat it after a change in the answer of `remember`, in the tool descriptions or in the primer, with new messages if
you chose the words with these.

1. Build `agent-memoryd` with `--features embed` and `agent-memory`, and set `SAVES_WORK` (an empty folder), `SAVES_CLI` (the `agent-memory` program) and `SAVES_MODELS` (the folder with `granite-r2`, `verifier-v5-multilingual`,
   `verifier-deep-v1` and `curator-0.5b-v3-q8`).
2. `python3 -I saves.py setup <run> <agent-memoryd> messages-2.txt <port>` for each version and each model: a fresh server, with 80 notes and those that the messages are about.
3. Five agents for each run, with 10 messages each: "Read reader.md and do exactly what it says. SAVES is `python3 -I …/saves.py`, RUN is `<run>`, the message numbers are 0 to 9."
4. `saves.py score <run>`, then `saves.py stop <run>`. In the lines, A are messages that replace a memory, B only look like it, and C are new. "Ended besides" counts notes that no message is about. For B "ended" is a mistake, and "named the right one" means that the one they look like was named.

`messages-1.txt` was used to find mistakes, `messages-2.txt` for the first results. `messages-3.txt` has news that is told in passing and was used to choose the rule that the closest memory is always named. `messages-4.txt` is the blind test of that rule: 100 messages, so use the numbers 0 to 99. It is used up now. All people and things in them are invented.
