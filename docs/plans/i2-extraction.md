# Improvement cycle I2: extraction

Status: plan, 2026-12-03 (owner decision: build extraction next, before P0). Implemented by a Sonnet
sub-agent; reviewed and committed by the coordinator. Pulls the core of P2 (episode extraction)
forward; documents, reflection and projections stay in P2.

## Why

I1 confirmed with GPT-4o as reader and judge (confirm half, 252 questions,
[i1/qa_gpt4o.md](../../crates/agent-memory-testkit/external-results/longmemeval/i1/qa_gpt4o.md)):
83.3 % with whole-session packing, against 79.0 % before. Temporal reasoning rose 10.5 points, but
**multi-session barely moved (71.6 to 73.1)** although the evidence now reaches the reader far more
often: the reader fails to combine and count facts spread over many raw turns. Graph spreading also
returns nothing, because no entities are created from conversations. The 90 %+ systems all extract
structured facts at write time. Our design already specifies it (ingestion §4, §7, §10, §11;
interfaces §8.17); I2 builds it.

## Targets (confirm half, GPT-4o reader and judge)

- Overall at least **88 %** (from 83.3 %); multi-session at least **82 %** (from 73.1); temporal at
  least 85; preference at least 75; no other type down more than 2 points.
- Writes stay instant: extraction is background work; saving never waits for an LLM.
- Extraction cost on LongMemEval-S (about 19k unique sessions) under **$20** with `claude-haiku-5-5`,
  done once and cached by input hash; CI runs on recorded outputs only (no live LLM in tests).
- Every existing gate holds on both backends; fixture suites green.

## Design (as specified; deviations recorded as SPEC notes)

1. **Episodes**: a conversation session becomes an episode (ingestion §4); its turns stay as raw
   memories (evidence) as today.
2. **Extraction job** (`episode-extraction/1`, ingestion §7): after an episode settles, a background job
   sends the episode's turns plus known entities to an extractor and receives typed claims: facts,
   events (with dates), preferences, lessons; each with subject/predicate/object, entity kinds,
   `valid_from`/time anchors, and evidence turn references.
3. **Worker protocol** (interfaces §8.17): claim, renew, submit, fail; schema negotiated at claim.
   The in-process worker lives in `agent-memory-extract`; an external worker can use the same calls
   later through the server.
4. **Validator** (ingestion §10, V1 to V18): the write choke-point for model output; trust caps,
   verbatim evidence, no rules from extraction, entity and predicate rules.
5. **Apply**: extracted memories are written with origin `extraction`, linked to their evidence
   turns; the link stage creates entities and claim edges, so graph spreading and `about` work on
   conversations; supersession and dedupe as specified.
6. **Extractor adapters**: `AnthropicExtractor` (Messages API over blocking HTTPS with rustls, model
   `claude-haiku-5-5`, structured output against the schema; the key comes from the environment or
   the session proxy, never from code or files) and `RecordedExtractor` (replays cached outputs by
   input hash; record mode writes them). Tests and CI use recorded outputs only.
7. **Recall**: extracted claims are first-class candidates; a hit carries its evidence turns; the
   reader context for the benchmark leads with the relevant extracted facts (dated), then the
   evidence sessions, within the I1 budget (16k).

## Method

Same discipline as I1: fit half to develop and choose, confirm half to report; extraction is run
once per unique session and cached. Coverage and retrieval metrics first (free once extraction is
cached), then QA batches for the confirm half: `i2_best` against `i1_best`. The coordinator runs the
GPT-4o reader and judge (about $25).

## Steps

| # | Step |
| --- | --- |
| 1 | Episodes from sessions in the adapter and engine (minimal capture path) |
| 2 | `agent-memory-extract`: worker loop, `RecordedExtractor`, `AnthropicExtractor` (load the claude-api skill first; raw HTTP since Rust has no official SDK) |
| 3 | Engine: extraction job kind, schema, validator (V1 to V18 as far as P2 needs), apply, evidence links |
| 4 | Dry run on 20 sessions; inspect the output by hand; estimate the full cost; then extract all unique LongMemEval-S sessions within the $20 cap |
| 5 | Recall and packing with extracted facts; coverage and retrieval on the fit half; choose |
| 6 | Confirm-half numbers; QA batches `i2_best` (and `i2_facts_only` if useful) |
| 7 | Architect records the decisions; commit and merge |

## Risks

Extraction errors becoming confident false memories (mitigated by evidence links, trust caps and the
validator); cost creep (cap and cache); overfitting prompts to LongMemEval (use the specified prompt,
generic); the reader template change (facts section) moving away from the official protocol (keep
the official template, add the facts as retrieved history items, record it in the results).
