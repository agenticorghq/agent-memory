# M14 · Four previously unseen histories

**Hold release.** The new evidence checks avoided all five unsupported
returns seen in M13. They also withheld evidence on nine additional
answerable requests. All nine losses were abstentions, bringing the
candidate to 153/176 against a minimum of 173.

See the [machine-readable comparison](m14-first-pair.json) and
[subsequent compatibility work](m14-compatibility.md).

## Matched evaluation

The [fixture](m14-independent/scenes.rs) was sealed in `9724166`
before implementing the reader. Both source versions were frozen
before scoring. Each ran once through the same audit slot in a
disposable checkout. Both used the SQLite server, settled mode, the
default budgets, seed 42, Granite 384 and strict scoring. Each
completed 176 checks with no errors, blocks or unsupported operations.
Both commands exited 1. The four history digests, case identifiers
and expectations matched. See [reproduction](m14-verification.md).

| Check | M13 `c6ff401` | M14 `88bab2b` |
| --- | ---: | ---: |
| Overall | 157/176 (89.2%) | 153/176 (86.9%) |
| By history, each out of 44 | 39, 41, 39, 38 | 37, 40, 39, 37 |
| Answerable | 111/120 | 102/120 |
| Absent | 43/48 | 48/48 |
| Ambiguous | 3/4 | 3/4 |
| Conflict | 0/4 | 0/4 |
| Missing mandatory rules | 0/20 | 0/20 |
| Negative factual Recall calls showing evidence | 5/44 | 0/44 |
| Primary evidence complete at ten | 56/68 | 46/68 |
| Episode evidence complete at ten | 16/16 | 16/16 |
| Abstention precision | 76.5% | 66.7% |
| Tokens on the same 54 successful positive Recall calls | 11,875 | 5,525 |

The observed change is −2.27 percentage points. Resampling the four
paired histories gives a descriptive 95% interval of −3.98 to −0.57
points. Four histories provide little information about a wider
population. Zero misses on 44 negative probes still gives an upper
Wilson bound of 8.03% if those probes are treated as independent.
The checks within a history are correlated.

All five recoveries concerned facts absent from the source. Of
the nine new losses, three were direct lookups, two required a second
record, two asked for a preference at different times and two asked
for the order of events. The full set of 23 failures comprised those
nine, nine other temporal lookups, four conflicts and one ambiguity.
For three of the four competing accounts M14 abstained. For the other
it returned ambiguity. Neither response preserves the disagreement
the agent needs.

On the 54 common successes, 22 responses were shorter and 32
unchanged. None were longer. Comparing those same requests removes a
misleading way to save tokens by answering fewer questions. Even so,
the 53.5% reduction measures the size of the delivered context. It
does not measure how well a downstream agent can use it.

## What the misses require

* A request can introduce a person in one sentence and ask “Which
  channel does he prefer?” in the next. Resolve the pronoun before
  checking the effective version. Test a second plausible person
  and a condition that changes the answer.
* A context can report a signed inspection and describe the result
  of that inspection in the same sentence. A question may refer to
  the signing as a noun. To prove an order or interval, each event
  needs a participant, object and occurrence time. Do not silently use
  the date of the surrounding report.
* Two accounts can name both actions and disagree about which came
  first. Represent the two order claims explicitly. A shared subject
  and two different sources establish neither order.
* A term such as “the reviewer” can refer back to a role identified
  in an earlier clause. A missing second record must still defeat the
  join. Test two possible reviewers as well as an erased source.

These are failure hypotheses for a later reader. No changes were
selected using this comparison. The four histories are now disclosed
and should be regression inputs in the next evaluation.

## SHA-256 identities

| Artifact | Digest |
| --- | --- |
| [Sealed fixture](m14-independent.sha256) | `ed15d2ceff4bf3eac61a503f1de463ab9963671328b714a30336aed7a7353d11` |
| M13 audit executable | `4dc5afe5008179d22af860b92809c5a029de1e9d19bfde64ce0fd4b63c37dde0` |
| M14 audit executable | `453e14ae316ef28d2aa5ad99350782b91de2a649e32ccdb73a9a7b7865040ed9` |
| M13 report | `3209a0d808752187d2592af8f8f66fcda0aef5f2d0a4c092f0b3f3ae05277b68` |
| M14 report | `33ab3e8f42913e321bd242911b7b54b14434443d04997a8c68ec197dd4431749` |
