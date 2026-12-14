# M10 and M11 · 880 known checks

The candidate passed **872/880 (99.09%)**, up from **846/880
(96.14%)**. There were 27 gains and one loss across 20 histories.
Both versions executed all 880 checks. Each history has 44 checks,
so percentages across checks overstate the number of independent
observations. The new histories used for first evaluation are separate.

## First four suites

The integrated candidate at `9ad0007` passed **704/704** in a first
regression run, up from 692/704 on the [M8/M9 engine](m8-m9-results.md).
All four suites below informed development. They can detect a regression
but cannot estimate performance on a new person's history.

| Known suite | Earlier | Candidate | Gains | Losses |
|---|---:|---:|---:|---:|
| Fit | 176 | 176 | 0 | 0 |
| Confirm | 176 | 176 | 0 | 0 |
| Former held-out histories | 176 | 176 | 0 | 0 |
| Disclosed M7 audit | 164 | 176 | 12 | 0 |

Each row covers four histories with 44 checks each. The 12 gains
comprise eight missing facts, two unresolved choices and two inconsistent
accounts. In these four suites, the scorer found no unwanted retrieved
content on negative Recall requests and no missing mandatory rules.
A separate check of the rendered memory and relationship sections found
no additional negative packs. Context controls count in the pass rate
and have their own checks. The four suites each include 48 negative
checks across methods.

The candidate returned all primary evidence groups within the first
ten results on 272/272 applicable requests. On 288 answerable Recall
requests that passed on both versions, estimated usage moved from
61,509 to 61,523 tokens. The confirm suite accounts for the change.
It includes four pairs of related events where a host needs to know
that the order and interval remain unverified.

Across these runs 24 rendered UTC calculations used the expected pair
of references and agreed with the two displayed dates. Four responses
explicitly marked the comparison unverified and contained no arithmetic.
See the [host guide](m10-m11-host.md) for what the agent can say in each
case. The persona scorer checks the status and evidence. Direct API
tests and the controlled matrix inspect the structured projection.

## Previously disclosed M8/M9 histories

The [previously independent set](m8-m9-independent.md) is now the
fifth regression suite. It passed 168/176, up from 154/176. The strict
command returned 1. Its eight misses account for every remaining
failure in the combined regression count.

| Expected behavior | Earlier | Candidate |
|---|---:|---:|
| Answerable | 113/120 | 114/120 |
| Absent | 39/48 | 48/48 |
| Ambiguous | 1/4 | 3/4 |
| Conflict | 1/4 | 3/4 |
| Complete primary evidence at ten | 60/68 | 61/68 |

Four interval requests and two order requests abstained. One of those
orders was a regression. The earlier engine returned both sources
for a stock check and reopening, without certifying an interval. The
new parser recognized the ordering request but could not establish the
first endpoint from an account of counting and scanning a collection.
It withheld both. This lost useful evidence while avoiding an unsupported
calculation. A separate pair of contradictory service reports came
back as answerable, and a request about two prototypes abstained
instead of prompting the caller to distinguish them.

Across all five suites, negative Recall packs containing evidence fell
from 17 to zero. On 352 answerable Recall requests that passed both
versions, the token estimates were 77,454 and 77,480 respectively.
This comparison excludes the cases whose success changed.

## Reproduction

Use the locked release benchmark and real Granite 384, seed 42, SQLite,
server dispatch, settled mode, no reranker and a fresh store per history.
Use one iteration with no preload. Match the ordered history hashes,
checkpoint IDs and expected results before computing a change.

```sh
cargo build --locked --release -p agent-memory-bench
for split in fit confirm heldout audit
do
  target/release/agent-memory-bench persona --backend sqlite --server \
    --vectors on --seed 42 --split "$split" --personas 4 \
    --out "$split.json"
done
```

The candidate benchmark executable for these checks had SHA-256
`f59a521df64ad9bb7987e9efaa10ab4d4d52651938e2865e95d56bf34c475ea0`.
Use `first_iteration` for comparisons when repeating a run. Repeats
check stability and add no new histories.

To reproduce the fifth suite, verify the [M8/M9 manifest](m89-independent.sha256)
and use the [scene substitution procedure](m8-m9-independent.md#reproduction-and-integrity)
in a disposable candidate checkout. Compare against the original
M8/M9 result. The [verification plan](m10-m11-verification.md) also
requires a separate first evaluation on 176 new checks. The 1,920
controlled variations per backend, large histories and latency trials
have separate denominators.
