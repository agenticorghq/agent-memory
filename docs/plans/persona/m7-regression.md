# M7 regression results

The selected runtime is `9b62362`. Its comparison runtime is `9dfa012` with
only the evaluation patch from `a3d964f`. The [M6 release result](final-report.md)
remains 168/176. Development used those misses to diagnose the decision logic.
The three sets below measure regression coverage. The separate `audit` split
remained sealed when these numbers were recorded.

The first full workspace run on `34370a1` exposed five extraction failures.
A normalized month and year had raised the evidence threshold for a change
of residence reported with relative time. The corrected engine excludes
calendar annotations from that threshold. It retains the separate event
date check. All 21 original extraction and reference tests passed, including
the restart and bounded revision cases. Repeating the retrieval comparisons
on `d857b5e` preserved every score in the table.

The corrected runtime `d857b5e` passed the small stores. A larger archive
without embeddings exposed a different failure. Both 1,000 and 10,000
background rows put two unrelated notes ahead of a current residence
claim. That made a request for the current address look ambiguous, giving
43/44 at each size. The fix uses a registered single-valued claim to
resolve equal lexical support, regardless of its position. Two competing
notes that match more specific terms still warrant clarification. Tests
cover both retrieval orders and the stronger counterexample. Both sizes
passed 44/44 in the development check. The frozen build then reproduced
all the small-store results below.

## Same inputs, different decisions

All four fixture hashes per set matched across runtimes and matched the
original M6 reports. The embedding space and model weights matched too.
The [reproduction guide](m7-reproduction.md) specifies the commands. These
are iteration-zero counts with SQLite, the server adapter, real Granite
vectors, seed 42, no reranker and a settled store.

| Set | M6 checks | M7 checks | Complete evidence at 10, both | NDCG at 10 | MRR at 10 | F1 at 10 | Mean Recall tokens, M6 → M7 |
|---|---:|---:|---:|---:|---:|---:|---:|
| Fit | 176/176 | 176/176 | 68/68 | .9603 | .9412 | .4495 | 197.64 → 197.64 |
| Confirmation | 176/176 | 176/176 | 68/68 | .9494 | .9265 | .4495 | 214.24 → 214.24 |
| Former release | 168/176 | 176/176 | 68/68 | .9304 | .9088 | .4495 | 231.32 → 219.51 |

The three ranking measures were unchanged within each pair. The engine
already retrieved the material for four ambiguous requests. It now compares
the qualifiers that actually match the leading facts, even when the question
ends in an unrelated verb. A stronger structured answer can still resolve a
choice. Four other requests asked for missing properties. A property on
one object and a reference to a different object in another row no longer
combine into support for an answer.

On the former release set, false injections fell from four to zero among
48 absence checks. Four check Context. The other 44 use Recall. Explicit
correct abstentions rose from 40 to 44, with no incorrect abstentions in
either run. Mean tokens for answerable Recall stayed at 291.44. The lower
overall average comes from excluding unsupported material. No mandatory
rule was missing, no forbidden evidence appeared, and no positive case
returned an empty pack on any of the three M7 sets.

## Controls

- SQLite and memory each passed 352/352 fit checks over two fresh iterations.
  Neither had a ranking change between iterations. The repeated cases are
  excluded from the table.
- SQLite passed 176/176 after reopening with real vectors. Both backends
  passed 44/44 in the server's immediate and settled modes with vectors off.
  Reopened SQLite also passed 44/44 with vectors off.
- In direct engine mode, each backend completed 42/44 with all 42 passing.
  Two checks depend on server hook parsing. Both remain unsupported there.
  An invalid size list exited with code 2.
- These authored scenarios share structure. A perfect result on them cannot
  establish accuracy on unseen conversations. See the [evaluation contract](m7-hardening.md)
  for the independent comparison and deployment checks.
