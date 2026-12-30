# Which memory holds, when two answer?

Tests the words that a recall says about two memories on one question, with agents that answer from them and others that judge ([why, wordings, numbers](../../docs/plans/v2.2-the-newest-holds.md)).
It calls no model: readers and graders are sub-agents of a coding assistant.

```sh
WH=/tmp/wh; mkdir -p $WH; CMD="env WH=$WH python3 -I $PWD/tools/which-holds/which_holds.py"   # full paths, since the agents have a shell of their own

# 1. What a recall says today, for each bank. AGENT_MEMORY_MODEL_DIR, _VERIFIER_DIR and _DEEP_VERIFIER_DIR have to be set
SPLIT=dev OUT=$WH/now-dev.jsonl cargo test --release -p agent-memory-testkit --test which_holds -- --ignored

# 2. Four agents of each model for each wording, with reader.md. Other words: add them to WORDS. SEED also tells the agents apart
#    "Read tools/which-holds/reader.md and do exactly what it says. CMD = ..., SPLIT = dev, W = chosen, SEED = 1, MODEL = haiku"

# 3. Two graders with grader.md, all wordings that are compared in one mixture
$CMD judge t1 dev 75 dev-old-haiku-1 dev-chosen-haiku-1   # and so on
$CMD score t1 dev sonnet haiku
```

- **Read the result of each agent, too.** Some agents of a small model name both values with their days whatever the line says, and two such agents of four move a row more than the words do.
- `held` was used once, on 30 December 2026. For the next change of these words it is one more practice set, so write new examples to judge with.
