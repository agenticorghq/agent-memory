# M12 · Evidence controls and durability

These are checks of the frozen engine `facc733` against the
[work order](m12-verification.md). They reuse histories, recorded
responses and prompts. They cannot establish accuracy on new histories.

## What the pass count hides

The fit, confirm, former held-out and original audit sets each scored
176/176 on both builds with SQLite, the server and Granite. The ordered
fixture digests and case identities matched. Only the first iteration
counts. On those 16 histories the candidate retained all required
evidence in the first ten hits on 272/272 applicable requests.
No negative probe exposed evidence in either the structured or rendered
response. **Interval coverage fell** despite the unchanged pass count.

| Rendered temporal pairs on these histories | M10/M11 | M12 |
|---|---:|---:|
| Explicit UTC day difference | 24 | 1 |
| Pair with order and interval unverified | 4 | 27 |
| Wrong witness labels, inconsistent warning or arithmetic mismatch | 0 | 0 |

An observation date can tell the host when a report arrived without
establishing when the event occurred. M12 requires stronger support
before computing a duration. The check above compares witness labels,
the warning and the difference between the two displayed dates. It
does not establish the true event dates. A host must preserve the
uncertainty when a pair carries `event_span_unverified`. In particular,
it should avoid deriving an interval from the order of those rows.

## What happens if a supporting fact changes?

The [paired controls](m8-m9-paired.md) exercise 480 question texts in
36 groups. Each backend reproduced the previous build case for case.
Both evaluators returned exit 1 after completing their 1,920 checks.

| Required behavior | In memory | SQLite |
|---|---:|---:|
| Withhold unsupported evidence | 960/960 | 960/960 |
| Supply supported evidence | 925/960 | 925/960 |
| Supply a requested explicit interval | 192/192 | 192/192 |
| All checks, including projection when requested | 1,885/1,920 | 1,885/1,920 |

All 35 failures per store were refusals on supported property
paraphrases. The checks with a missing value, a different subject or a
value split across sources all passed. A change to property matching
needs to preserve those controls. In the separate 96-event date test,
the input set matched the gold file exactly. The candidate resolved
72/72 dates and left 24/24 unresolved.

## Execution and transfer

* Server-backed fit with vectors passed 176/176 on each store, with
  zero ranking changes on the second iteration. Reopened SQLite passed
  176/176. The single-history server checks with vectors disabled passed
  44/44 per backend in immediate and settled modes and 44/44 on SQLite
  after reopen. Direct engine checks on each backend scored 42/44.
  Both require the server for the two hook cases. The invalid-size
  invocation returned exit 2.
* The in-memory, SQLite and SQLite-through-server trace runs each passed
  7,238 checks and skipped 61 with vectors enabled. The extended SQLite
  runs passed 82/82 on S7, 54/54 on S10 and 122/122 on S11. S10 also
  passed 54/54 in memory and 54/54 on SQLite with vectors unavailable.
* On the fixed 35-question LongMemEval-S sample both builds retrieved
  all required evidence at ten for 28/30 positives. Recall was 0.9722,
  nDCG 0.8302, MRR 0.7883 and F1 0.2562. Mean estimated use was 967.2
  tokens. **Four of five negatives returned evidence.** The small
  negative sample limits what this says about real conversations.
* On 10,000 real embeddings, binary recall@50 with 1,600 candidates
  averaged 0.9963 for held-out sentences and 0.9953 for NQ questions.
  Across 3,452 queries on 100k NQ passages the default lexical path
  reached 0.5297 nDCG@10 and 0.7432 recall@10. Unwindowed BM25 reached
  0.5335 and 0.7505. The 0.38-point nDCG difference meets the one-point
  tolerance.

## Extraction requires separate review

The legacy replay exited zero with **20/20 failed jobs**. The requested
recordings were missing. The run submitted no jobs and stored no
memories. Keep that check open. Separately, the [M7 PersonaChat
recordings](m7-extraction.md) gave byte-identical validator output to
M10/M11 on batches of seven and six sessions. Each batch stored five
memories. The earlier citation review found support for three of five
in each batch. This rerun used saved responses and the existing labels.

## Recovery

With `AM_CRASH_CYCLES=50` the process-kill test exercised nine agents
and 146,881 acknowledged writes. Across 211,155 presence checks after
restart it observed zero lost and zero duplicate writes. The run took
410.05 seconds. The worker lacked the device support for the block
harness and a mounted LazyFS for physical power-loss testing. Network
namespace creation was denied. Those checks remain open. Loopback
traffic and forced process termination cover different failure modes.
