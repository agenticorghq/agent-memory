# Real agents in the test over years of use

`agent-memory-bench years` ([method and numbers](../../docs/plans/years-of-use.md)) counts what a Recall returns. Here agents with the real MCP tools of a real server answer the
same questions, and for each lost answer a script looks up where it was lost. No paid services: the agents and graders are sub-agents of a coding assistant.

`$W` is an empty folder, `$B` the bench program and `$D` an `agent-memoryd` built with `--features agent-memoryd/embed`. The `AGENT_MEMORY_*_DIR` of the
models have to be set, for the life also the one of the curator.

```sh
export RA_WORK=$W RA_KEEP=1
LIVE="python3 -I tools/public-tests/answers/live.py"; YA="python3 -I tools/years-agents/years_agents.py"

# 1. A life: 10 to 15 minutes for each year. It keeps a store for each age
$B years --out $W/life --ages 365,1095

# 2. The questions, some more about what only the assistant said, and a run for each age
$B years-questions 365 1 > $W/q365.json
$YA said $W/q365.json $W/life/store-day-365 30
$YA setup y365 $W/q365.json $D $W/life/store-day-365 7900

# 3. The server, on the last evening of that life
gcc -shared -fPIC -O2 -o $W/clock.so tools/years-agents/clock.c -ldl
LD_PRELOAD=$W/clock.so CLOCK_SHIFT=$((1799020800 + 365 * 86400 - 3600 - $(date +%s))) $LIVE up y365

# 4. An agent for each line, with agent.md. Then the calls and tokens
$YA tasks y365 20
$LIVE calls y365

# 5. Two graders A and B with grader.md for each batch, then one with the name `third` for what they judged differently
$YA judge t 1 y365
$YA dispute t A B t-3
$YA settle t A B t-3
$YA score t A B final

# 6. Where each lost answer was lost, also in g/t/lost-y365.json. Read them: the script only knows sentences
$YA causes t final
$LIVE down y365
```

- **Harder questions:** `$B years-questions 365 1 several > $W/s365.json` gives 80 that need several facts: who all lives in Graz now, since when something is so, everything it
  has been in order, all that is known about somebody. For these `causes` names no cause and leaves `together-….json` empty. Read them in `g/t/lost-….json`.
- **The old and the right value together:** `causes` writes these questions to `g/t/together-….json`. `setup` takes that file, so the same ones can be asked again.
- **What the day in front of each memory does:** ask them with `RA_STRIP='(?<=^- [me]-.{10}) (#\d+ )?[A-Z][a-z]{2} \d{1,2}(, \d{4})?'`.
- **Other words in the text of a recall:** put a script that changes the output of `$LIVE` in its place, so no build is needed. Ask with the old words in the same hour, and have both runs judged
  in one mixture (`$YA judge t 1 one two`).
- **All questions are about one store,** so an agent can use what it read for an earlier one. To compare two versions or wordings, give each agent one question (`$YA tasks y365 1`), at least for a part of them.
- Agents and graders sometimes report DONE with work missing: count the files in `out/RUN`. `score` lists what has no label.
