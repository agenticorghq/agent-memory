# Round 51: a recall with the verifier on lost the evidence; a large recall no longer picks (LongMemEval-S, free metrics)

No paid run and no dataset text here. Runs of 2026-12-22 on the cloud VM (4 vCPU, 4 bench workers), main a942c1e,
the data, settings and packing of [round 47](../round47/README.md): `k = 200`, `max_tokens = 32,000`, aside keys
off, 419 retrieval-scored questions, the same precomputed embeddings recipe. The question was whether round 47's
numbers survived the v2.1 and v2.2 rewrites of recall.

## Result

All evidence turns of a question inside the packed reader context (dense packing, `D3c`):

| main a942c1e | cross-encoder | 6k | 12k | all evidence in the top 10 | memories returned |
| --- | --- | ---: | ---: | ---: | ---: |
| round 47 (December 11) | fast | 96.4 % | 99.5 % | 85.9 % | 200 |
| verifier off | fast | 96.4 % | 99.5 % | 85.9 % | 200 |
| **verifier on, before the fix** | fast | **33.9 %** | **33.9 %** | 33.9 % | 1.3 on average, at most 3 |
| round 47 (December 11) | best | 96.4 % | 99.5 % | 87.4 % | 200 |
| **verifier on, after the fix** | best | **96.4 %** | **99.5 %** | 87.4 % | 200 |

The ranking was never worse. The loss is in the step after it, which v2.1 added: it picks the memories that answer the
question and drops the rest. The verifier reads the first 6 candidates and recall returns at most 3, also when the call
asks for 200. By type, before the fix: multi-session 10.7 %, temporal 18.1 %, preference 23.3 %, knowledge-update
52.8 %, single-session-user 90.6 %. This benchmark always ran without a verifier, so it could not show it.
For 97 of the 500 questions recall returned nothing: 84 of the 470 that have an answer and 13 of the 30 that don't.

## The fix (AM-ADR-133)

A call with `k` above 50, the size above which recall already reads the vector list deeper (AM-ADR-131), is material for
a reader: every candidate comes back in rank order and the verifier does not run. `about` still narrows it to memories
about the named entities, a name that two people share still asks which one is meant, and hidden memories stay hidden. A
call of 50 or fewer is unchanged.

Against the December prompts of the best cross-encoder (`d12k_p1`): 383 of 500 are identical. The others differ only in
filler near the end of the ranking. For every one of the 500 questions the marked evidence, assistant replies included,
is present or absent exactly as before, so the 118-question reader sample (114 correct) was not run again.

The 14 older persona sets, 1,936 checks in each of three modes, give the same result for every check before and after the
fix: `verifier-v4` sync 1,792 passed, `verifier-v4.1-multilingual` sync 1,715, `verifier-v4` async 1,623. They all ask for
20 memories or fewer.

The runs above use exact embedding weights. With the INT8 weights that a server uses by default, embedding all 99,053 turns
takes about an hour here, so that was checked on 40 of the 118 sample questions (36 of them scored): all evidence is in
context for the same share as with exact weights, 36 of 36 at 12k and 32 of 36 at 6k.

## Limits

- A recall of 50 or fewer still returns at most 3 memories for a question when the verifier is on. For a question that
  counts, adds up or orders events that is too few; the caller has to ask for more than 50.
- A large recall is not checked, so `answer_status` = `answerable` only says that candidates were found.
- The verifier joined after each store had settled, so the background comparison of new memories did not run here. It
  never closes an event, and every turn is one.

## Reproduce

The round-47 recipe, with `AGENT_MEMORY_WEIGHT_QUANT=bf16` (the precomputed embeddings are exact, and the default INT8
ones fail the parity check) and `--verifier <dir>` for the runs with the verifier on: `--rerank <TinyBERT-L2> --tune
p1fx5:rr=20` (fast) or `--rerank <TinyBERT-L2> --rerank-best <MiniLM-L6> --tune p1x5:rr=30` (best). Coverage:
`lme_i1_eval.py ... --budget D3c:6000 --budget D3c:12000 <name>=<ranking>`.
