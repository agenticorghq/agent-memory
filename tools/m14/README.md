# M14 local alignment experiment

## Compare two complete persona reports

Run the following command on saved JSON outputs from `agent-memory-bench persona`.

```sh
cargo run --locked --release -p agent-memory-bench --example persona_pair -- before.json after.json
```

The [comparison reader](../../apps/agent-memory-bench/examples/persona_pair.rs) checks the first iteration, including matching run settings, fixture hashes and answer keys. It rejects duplicate or missing histories and checkpoints and checks that case counts agree with the summary. It reads the existing verdicts. It never sends requests to a store. Array totals use the same order as the arguments. Each gain or loss identifies the archive size, persona index and checkpoint. The output omits memory text.

`exposed_negative_recall` counts completed Recall requests marked absent with structured injection or a rendered evidence section. Rule text on its own is allowed. Check `completed` alongside it because a failed request is no evidence of a safe abstention. `shared_positive_tokens` counts estimated tokens for answerable Recall cases that passed in both reports. It excludes savings from withholding a valid answer.

On the [first M13 comparison](../../docs/plans/persona/m13-independent.md), this command reproduced 138 versus 139 passes, one gain, no losses, 25 negative exposures per version, and 13,739 tokens on the same 63 supported successes in each version.

## Compare alignment methods

The production reader uses the deterministic alignment rule with nominal derivations. The offline trainer compares that rule with an inflection-only rule, a floating-point logistic regression, and signed 8-bit inference. All four methods share the production Rust feature extractor. The int8 model makes the same decisions as the derivation rule on all 128 possible binary feature vectors.

### Reproduce

Run from the repository root with a Rust toolchain on `PATH`.

```sh
m14_run_dir=$(mktemp -d)
rustc --edition 2021 -O tools/m14/trainer.rs -o "$m14_run_dir/trainer"
"$m14_run_dir/trainer" --emit > "$m14_run_dir/weights.rs"
cmp "$m14_run_dir/weights.rs" crates/agent-memory-core/src/read/recall/decision/learned/weights.rs
"$m14_run_dir/trainer"
```

The generator uses fictional names and ordinary objects. The training and holdout sets have 2,944 pairs each, with separate people, predicate families, objects, modifiers, locations, and question and observation templates. Each question and its evidence frame occur in both supported pairs and closely matched negatives. The negatives include same-word actor and partner swaps, wrong bindings, omitted modifiers, wrong objects and predicates, negation, and planned actions. A subset of the role swaps has no explicit directional binding cue. The evaluator also checks that changing terminal question punctuation does not alter decisions.

The fixed rules require all requested content to match, at least two aligned content words, an additional observation word, preservation of order and directional bindings, compatible polarity, and no detected proposal marker. The first rule permits exact and regular inflection matches. The second also permits derivational forms such as *assemble* and *assembly*. The learned features use the same alignment, with flags for missing words, unsupported near roots, allowed derivations, order inversions, directional binding changes, polarity mismatch, and tentative wording. The trainer fits an intercept plus seven coefficients by class-balanced, L2-regularized logistic regression. It sets the cutoff half a logit above the strongest unsupported training pair, then rounds at 16 units per logit. The stored weights, including the intercept, occupy 8 bytes.

## Results

| 2,944-pair holdout | TP | FP | TN | FN | Precision | Recall |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed, inflections | 192 | 0 | 2,560 | 192 | 100% | 50.0% |
| Fixed, with derivations | 336 | 0 | 2,560 | 48 | 100% | 87.5% |
| Floating point | 336 | 0 | 2,560 | 48 | 100% | 87.5% |
| Signed 8-bit | 336 | 0 | 2,560 | 48 | 100% | 87.5% |

Derivation recovered 144 of the 192 nominal-paraphrase positives. The remaining 48 use *analyze* and *analysis*, whose endings fall outside the shared matching features. Floating point and int8 agreed on every training, holdout, and challenge pair. The training replay yielded 384 true positives and zero false positives for the derivation rule and both learned forms. The inflection-only rule gave 192 true positives and zero false positives.

One optimized run on an AMD EPYC 9V74 measured 3.450 µs per pair for the inflection rule, 4.079 µs for the derivation rule, 3.464 µs for float, and 9.116 µs for int8 over 294,400 calls per method. These are elapsed times for short in-memory pairs, including feature extraction, with ordinary host contention.

In a separate 48-pair challenge, all four approaches accepted all 16 embedded denials and withheld all 16 different-root and 16 passive paraphrases. The extractor assumes one plausible, already screened assertion. The caller must enforce source eligibility, identity, roles, qualifiers, assertion status, and an answer of the requested type. The generated examples cover a narrow English grammar. The holdout measures transfer within that grammar.
