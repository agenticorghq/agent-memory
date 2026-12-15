# Locating the lost episode excerpts

In the [repaired M15 replay](../m15-verification.md), all 16 required
excerpts were available to the decision layer. It discarded every
one. The packer never saw them. The diagnostic matched the original
129/176 checks, including every answer status, ranked reference,
excerpt, rule and token total. These counts describe the 16 checks
with an expected episode excerpt.

| M15 operator | Required | Episode accepted | Eligible | Intact | Selected | Delivered |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Observation | 10 | 10 | 10 | 10 | 0 | 0 |
| Property | 6 | 6 | 6 | 6 | 0 | 0 |

## Reproduce

Use two disposable exports of `fa0c51e` and the same release profile,
model and [identity repair](../m15-identity.patch) for both. In the
second export only, apply `git apply /absolute/path/to/observe.patch`.
Use a fresh Cargo target directory per source tree or force a rebuild.
Run the following command twice with different output prefixes.

```sh
agent-memory-bench persona --split audit --server --backend sqlite \
  --vectors on --seed 42 --personas 4 --strict --out "$prefix.json" \
  >"$prefix.log" 2>&1
```

An exit code of 1 indicates missed checks here. Require complete
reports and run `python3 report.py ordinary.json observed.json observed.log`.
The script matches all 176 results and 124 Recall calls in order.
An intact excerpt contains the entire visible message after collapsing
whitespace. Eligibility is measured before the decision, selection
immediately after it, and delivery in the final response.

Keep this patch out of the shipped code. The observer assumes one
serial synthetic replay, retains references briefly in a global slot
and emits fixture labels. It is unsuitable for concurrency, real
user data or performance measurement.
