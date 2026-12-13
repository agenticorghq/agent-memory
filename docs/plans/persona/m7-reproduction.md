# Reproducing the M7 comparisons

Use the [verification runbook](verification.md) for the workspace, model paths,
operating point, archives and opt-in tests. This supplement covers the
[hardening contract](m7-hardening.md). Keep the old scores and the first
outputs from both runtimes. Reruns after disclosure are regression tests.

## Matching the engines

Use a clean checkout of the candidate `9b62362`. The original engine is `9dfa012`.
The patch in `a3d964f` adds the audit interface and fixtures without changing
production code. Apply only that patch to the baseline. Use a different output
directory from any previous run.

```sh
set -eu
out=$(mktemp -d)
base=$(git rev-parse 9dfa012)
candidate=$(git rev-parse 9b62362)
git diff --exit-code "$candidate" -- apps crates Cargo.toml Cargo.lock
git worktree add --detach "$out/base" "$base"
git show --format= a3d964f | git -C "$out/base" apply -
for version in base candidate
do
  dir=.
  rev=$candidate
  if [ "$version" = base ]
  then
    dir=$out/base
    rev=$base
  fi
  (
    cd "$dir"
    sha256sum --check docs/plans/persona/m7-audit.sha256
    AGENT_MEMORY_GIT_SHA="$rev" cargo build --locked --release -p agent-memory-bench
    cp target/release/agent-memory-bench "$out/$version-bench"
  )
done
```

With the same Granite embedding weights for both runtimes, run the following
once per split. Develop against `fit`, `confirm` and the old `heldout` only.
Reserve `audit` for the frozen comparison. Strict mode exits nonzero for a
failed check. Preserve the report and the exit code in either case.

```sh
for split in fit confirm heldout audit
do
  for version in base candidate
  do
    file="$out/$split-$version"
    test ! -e "$file.json"
    code=0
    "$out/$version-bench" persona --backend sqlite --server --vectors on \
      --seed 42 --split "$split" --personas 4 --strict --out "$file.json" || code=$?
    printf '%s\n' "$code" > "$file.exit"
  done
done
```

Compare the ordered `fixture_blake3` values at iteration zero, the model space,
weights, modes and seed. Use `first_iteration` for all fractions. Count failed,
unsupported, blocked and errored cases separately. A perfect evidence Recall@10
can coexist with wrong answer statuses.

## Real conversation extraction

The [local Rust example](../../../apps/agent-memory-bench/examples/local_extraction.rs)
uses the existing Conversation profile, OpenAI-compatible client, worker,
validator, memory engine and citation metrics. It never uses an account key.
Use a trusted loopback server without redirects or any upstream provider,
a fresh private cache and public data. Recorded responses can contain text
from the input. Keep these files outside the repository.

The source is the [pinned PersonaChat validation file](https://huggingface.co/datasets/bavard/personachat_truecased/resolve/be2fcc045e5f4a9a645527ffbf5ea627218f7c5e/personachat_truecased_full_valid.json),
SHA-256 `2277648a4b773d81cf3406eb872deff9489a930c7140b5a1a1bed79a48317562`.
These are human roleplay dialogues. They do not establish how a single
real person changes over months. Use the first ten rows of that file in order.
Discard the persona and response candidates. Preserve all 138 messages from
the final histories. Even zero-based offsets are user messages.

The 42 selected user turns were labeled before inference. The following
optional data preparation snippet reads a local copy named `pc-full.json`.
It only creates the example input. The benchmark and runtime are Rust.

```sh
python3 - <<'PY'
import json
from pathlib import Path
positions = [
    [3,7,9,15], [3,5,7,9,11,13], [3,5,7,11], [3,5,7,9], [1,3,7,9,13],
    [3,7,9,13], [3,9,11,13,15], [3,5,7,9], [5,13], [1,3,5,7]
]
rows = json.loads(Path("pc-full.json").read_text())
batch = []
for k, evidence in enumerate(positions):
    history = rows[k]["utterances"][-1]["history"]
    messages = [{"role": ("user", "assistant")[i % 2], "text": t}
                for i, t in enumerate(history)]
    batch.append({"id": f"pc-{k:03}", "messages": messages, "evidence": evidence})
with open("input.json", "x") as f:
    print(json.dumps(batch), file=f)
PY
```

The input SHA-256 is `1b4f97b9e7b1cf4edfd2b7ac416c338852ebe5181800fa2556f0f55ce6878458`.
Use llama.cpp [b13171](https://github.com/ggml-org/llama.cpp/releases/tag/b13171)
and [Qwen2.5 1.5B Instruct Q4_K_M](https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/91cad51170dc346986eccefdc2dd33a9da36ead9/qwen2.5-1.5b-instruct-q4_k_m.gguf).
The model SHA-256 is `6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e`.

```sh
llama-server --model "$GGUF" --offline --host 127.0.0.1 --port 9932 \
  --n-gpu-layers 0 --threads 2 --ctx-size 3072 --no-context-shift \
  --repeat-penalty 1.12 --predict 1400 --seed 42 --parallel 1 \
  --no-webui --alias local-extraction --log-disable
```

In a separate shell, point `INPUT` at the prepared input. The provider requests
temperature zero and up to 8,192 completion tokens. That per-request maximum
can override the server's 1,400-token default. The 3,072-token context is
shared by the prompt and response. Truncation counts as a failure.

```sh
umask 077
out=$(mktemp -d)
NO_PROXY=127.0.0.1 cargo run --release --locked -p agent-memory-bench \
  --example local_extraction -- "$INPUT" 9932 "$out/responses" > "$out/jobs.jsonl"
```

For baseline inference, copy only the example into the same path under
the baseline checkout as well. Each dialogue runs in an independent scratch
store. An accepted job can have rejected memories. A citation of a labeled
turn says nothing about whether the generated claim is entailed. Inspect
each proposed memory against its cited speakers and text. Count omissions
on the entire input, including jobs that did not produce a usable payload.

## Reading the first comparison

The [scoreboard](m7-scoreboard.json) includes a SHA-256 digest of each
original report. Elapsed times and process memory vary on each run.
Compare ordered fixture hashes, model weights, case IDs, ranks and
decisions when reproducing a result. The report digests identify the
original files and will change on a rerun.

For each iteration-zero profile, count passed and completed cases
separately. For the paired range, subtract M6 passes from M7 passes
within each profile. Enumerate all 256 ordered draws of four differences
with replacement. Divide each sum by 176 and use nearest ranks at 2.5%
and 97.5%. The profile ranges use the same calculation with the original
counts. See the [audit findings](m7-audit-results.md) for limitations.

The original injection counter tests whether a ranked memory or snippet
appears. For the additional rendered count, select only iteration-zero
cases with `method == "Recall"` and `kind == "absent"`. Count each case
once if any entry in its `surfaces` array has the literal sequence
`\nFACTS\n- ` in its text. The check is specific to the current renderer.
It measures the presence of a facts list in these saved responses.
It does not test the truth of an arbitrary generated answer.
