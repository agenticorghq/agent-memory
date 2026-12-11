"""Reader-context packing for the I1 cycle: rounds (the spike's builder) and whole sessions (lever 6).

`pack(spike_modules, q, ranked, spec)` returns (items, info) where `items` are the history items
[(sort_key, date, entry)] for the spike's `history()` and `info["included"]` lists the corpus ids
(user turns) whose text is inside the context, so coverage is computed the same way for both.

Specs (`ROUNDS:CAP`, `S<n>[t][f]:CAP` or `D<h>[c]:CAP`):
  10:6000      top 10 rounds under 6,000 tokens (the spike's `hybrid_items`; the current default)
  S4:12000     the 4 best sessions, whole, in date order, under 12,000 tokens
  S4t:12000    ... a session's score is the sum of its two best turns' reciprocal ranks (default: its best)
  S4f:12000    ... then the cap's leftover filled with the best remaining rounds of other sessions
  D3:12000     dense (round 47): every retrieved user turn in rank order while it fits, the top 3 as
               whole rounds (the turn and the reply after it), the rest as the user turn alone; turns
               grouped under one block per session, sessions in date order. A turn that does not fit
               is skipped and the next one tried. What `recall` itself returns: one line per memory.
  D3c:12000    ... the top 10 as rounds when the question asks what the assistant said (CONVERSATION)

A session's score aggregates the engine's turn ranking (reciprocal rank 1 / (20 + rank), the fusion's
k). Sessions are taken best first; a session that does not fit the remaining cap is cut to the
rounds of its retrieved turns (every turn of the ranking that belongs to it, in order, the crossing
one cut as in the round builder) when at least 150 tokens remain, else skipped.

Imported by lme_i1_eval.py and lme_i1_batches.py (trusted code, the tools directory is put on the path).
"""

import re

K0 = 20.0
CHARS_PER_TOKEN = 4
MIN_CUT_TOKENS = 150
# A question about what the assistant itself said ("remind me what you recommended", "in our previous
# chat"): its answer is in a reply, so the dense packing shows more hits as whole rounds. On
# LongMemEval-S it matches 54 of the 56 single-session-assistant questions and none of the 444 others.
CONVERSATION = re.compile(
    r"\b(remind me|you (told|said|mentioned|recommended|suggested|provided|gave|listed|shared|described|explained|wrote|created|made|came up with)"
    r"|our (previous|last|earlier) (chat|conversation|discussion|talk|game)|we (discussed|talked|spoke|chatted)|earlier you|previous chat)\b",
    re.I)
CONVERSATION_HEAD = 10


def parse(spec):
    head, cap = spec.split(":")
    cap = int(cap)
    if head.startswith("D"):
        conv = head.endswith("c")
        return {"kind": "dense", "head": int(head[1:len(head) - conv]), "conv": conv, "cap": cap, "spec": spec}
    if head.startswith("S"):
        flags = head.lstrip("S0123456789")
        n = int(head[1:len(head) - len(flags)])
        return {"kind": "sessions", "n": n, "top2": "t" in flags, "fill": "f" in flags, "cap": cap, "spec": spec}
    return {"kind": "rounds", "rounds": int(head), "cap": cap, "spec": spec}


def locations(C, q):
    """cid -> (position, 1-based turn index), and session id (official) of every position."""
    cid2loc, sess_of = {}, {}
    for pos, (sid, sess) in enumerate(zip(q["haystack_session_ids"], q["haystack_sessions"])):
        sess_of[pos] = C.official_session_id(sid, sess)
        for ti, cid in C.official_turn_ids(sid, sess):
            cid2loc[cid] = (pos, ti)
    return cid2loc, sess_of


def pack(C, MB, T, q, ranked, p):
    if p["kind"] == "rounds":
        MB.TOPK_ROUNDS, MB.HISTORY_CAP_TOKENS = p["rounds"], p["cap"]
        return MB.hybrid_items(q, ranked)
    if p["kind"] == "dense":
        return pack_dense(C, T, q, ranked, p)
    return pack_sessions(C, MB, T, q, ranked, p)


def head_of(q, p):
    """How many of the best hits a dense packing shows as whole rounds for this question."""
    if p["conv"] and CONVERSATION.search(q["question"]):
        return max(p["head"], CONVERSATION_HEAD)
    return p["head"]


def pack_dense(C, T, q, ranked, p):
    cid2loc, _ = locations(C, q)
    budget = p["cap"] * CHARS_PER_TOKEN
    head = head_of(q, p)
    chosen, size, used = {}, {}, 0  # haystack position -> 0-based turn indices kept, block size
    info = {"rounds": 0, "cut": 0, "sessions": 0, "skipped_ranks": [], "included": [], "head": head}
    for rank, cid in enumerate(ranked):
        if cid not in cid2loc:
            continue
        pos, ti = cid2loc[cid]
        sess, date = q["haystack_sessions"][pos], q["haystack_dates"][pos]
        want = {ti - 1} | ({ti} if rank < head and ti < len(sess) else set())
        trial = chosen.get(pos, set()) | want
        s = len(T.session_block(99, date, [strip(sess[i]) for i in sorted(trial)]))
        if used + s - size.get(pos, 0) > budget:
            info["skipped_ranks"].append(rank)
            continue
        used += s - size.get(pos, 0)
        chosen[pos], size[pos] = trial, s
        info["included"].append(cid)
        info["rounds"] += 1
    items = []
    for pos, kept in chosen.items():
        sess, date = q["haystack_sessions"][pos], q["haystack_dates"][pos]
        items.append(((C.parse_date(date), pos, 0), date, [strip(sess[i]) for i in sorted(kept)]))
    info["sessions"] = len(chosen)
    return items, info


def strip(t):
    return {k: v for k, v in t.items() if k != "has_answer"}


def pack_sessions(C, MB, T, q, ranked, p):
    cid2loc, _ = locations(C, q)
    budget = p["cap"] * CHARS_PER_TOKEN
    scores, hits = {}, {}
    for rank, cid in enumerate(ranked):
        if cid not in cid2loc:
            continue
        pos, ti = cid2loc[cid]
        scores.setdefault(pos, []).append(1.0 / (K0 + rank + 1))
        hits.setdefault(pos, []).append((rank, ti))
    agg = {pos: (sum(sorted(v, reverse=True)[:2]) if p["top2"] else max(v)) for pos, v in scores.items()}
    order = sorted(agg, key=lambda x: (-agg[x], x))[:p["n"]]
    items, used = [], 0
    info = {"rounds": 0, "cut": 0, "sessions": 0, "skipped_ranks": [], "included": [], "order": order}

    def add(pos, entry):
        nonlocal used
        date = q["haystack_dates"][pos]
        items.append(((C.parse_date(date), pos, 0), date, entry))
        used += len(T.session_block(99, date, entry))

    def users(pos, turn_ids):
        sess, sid = q["haystack_sessions"][pos], q["haystack_session_ids"][pos]
        return [cid for ti, cid in C.official_turn_ids(sid, sess) if ti in turn_ids]

    for pos in order:
        sess = q["haystack_sessions"][pos]
        date = q["haystack_dates"][pos]
        entry = [strip(t) for t in sess]
        size = len(T.session_block(99, date, entry))
        if used + size <= budget:
            add(pos, entry)
            info["included"] += users(pos, set(range(1, len(sess) + 1)))
            info["sessions"] += 1
            continue
        remaining = budget - used
        if remaining < MIN_CUT_TOKENS * CHARS_PER_TOKEN:
            continue
        # The rounds of this session's retrieved turns, best first, while they fit; then in order.
        keep, kept_ids = [], set()
        for _, ti in sorted(hits.get(pos, [])):
            rnd = {ti - 1, ti}
            trial = sorted(kept_ids | {i for i in rnd if 0 <= i < len(sess)})
            e = [strip(sess[i]) for i in trial]
            if len(T.session_block(99, date, e)) <= remaining:
                kept_ids = set(trial)
                keep.append(ti)
        if kept_ids:
            add(pos, [strip(sess[i]) for i in sorted(kept_ids)])
            info["included"] += users(pos, {i + 1 for i in kept_ids if sess[i]["role"] == "user"})
            info["cut"] = 1
            info["sessions"] += 1
    if p["fill"]:
        chosen = set(order)
        for cid in ranked:
            if cid not in cid2loc:
                continue
            pos, ti = cid2loc[cid]
            if pos in chosen:
                continue
            sess, date = q["haystack_sessions"][pos], q["haystack_dates"][pos]
            entry = [strip(t) for t in sess[ti - 1:ti + 1]]
            size = len(T.session_block(99, date, entry))
            if used + size > budget:
                continue
            items.append(((C.parse_date(date), pos, ti), date, entry))
            used += size
            info["included"].append(cid)
            info["rounds"] += 1
    info["rounds"] += info["sessions"]
    return items, info
