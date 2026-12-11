"""Smoke test of the dense packing (round 47) through the I1 dry-run checks, on a synthetic question
(no dataset needed): `python3 -I test_lme_dense.py <spike dir>` (spikes/lme-baseline).

Packs one made-up question with `lme_i1_pack` spec `D1c`, builds the official reader prompt and runs
`lme_i1_batches.check_session_prompt` on it: no failure. Checks that the top hit is a whole round and
the others user turns alone, that blocks are one per session in date order, that a turn that does
not fit is skipped while a later, shorter one still goes in, and that a question about what the
assistant said shows its top 10 as rounds.
"""
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
spike = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else HERE / "../../../spikes/lme-baseline").resolve()
sys.path.insert(0, str(spike / "py"))
sys.dont_write_bytecode = True

import common as C  # noqa: E402
import make_batches as MB  # noqa: E402
import templates as T  # noqa: E402
import validate_pipeline as VP  # noqa: E402
import lme_i1_batches as B1  # noqa: E402
import lme_i1_pack as P  # noqa: E402


def session(i, n, long=False):
    out = []
    for j in range(n):
        text = f"Session {i} turn {j}: " + ("a very long message " * 150 if long and j == 0 else "short note.")
        out += [{"role": "user", "content": text}, {"role": "assistant", "content": f"Reply {i}.{j} " + "with details " * 20}]
    return out


q = {
    "question_id": "synthetic_ms_1", "question_type": "multi-session",
    "question": "How many notes did I write?", "answer": "3",
    "question_date": "2023/05/30 (Tue) 23:40",
    "haystack_session_ids": ["s_c", "s_a", "s_b"],
    "haystack_dates": ["2023/05/20 (Sat) 10:00", "2023/04/01 (Sat) 10:00", "2023/05/01 (Mon) 10:00"],
    "haystack_sessions": [session(3, 2), session(1, 2, long=True), session(2, 2)],
}
ids = {sid: [cid for _, cid in C.official_turn_ids(sid, s)] for sid, s in zip(q["haystack_session_ids"], q["haystack_sessions"])}
# Best first: s_b turn 0, s_c turn 1, the long s_a turn 0 (does not fit), s_a turn 1, s_c turn 0.
ranked = [ids["s_b"][0], ids["s_c"][1], ids["s_a"][0], ids["s_a"][1], ids["s_c"][0]]
p = P.parse("D1c:600")
assert p == {"kind": "dense", "head": 1, "conv": True, "cap": 600, "spec": "D1c:600"}, p
items, info = P.pack(C, MB, T, q, ranked, p)
assert info["included"] == [ids["s_b"][0], ids["s_c"][1], ids["s_a"][1], ids["s_c"][0]], info
assert info["skipped_ranks"] == [2], info
assert info["sessions"] == 3 and info["head"] == 1, info
blocks = sorted(items, key=lambda x: x[0])
assert [b[1] for b in blocks] == ["2023/04/01 (Sat) 10:00", "2023/05/01 (Mon) 10:00", "2023/05/20 (Sat) 10:00"], blocks
assert [t["role"] for t in blocks[1][2]] == ["user", "assistant"], "the top hit is a whole round"
assert [t["role"] for t in blocks[0][2]] == ["user"] and [t["role"] for t in blocks[2][2]] == ["user", "user"], blocks
prompt = T.reader_prompt(MB.history(items), q["question_date"], q["question"])
assert len(MB.history(items)) <= 600 * C.CHARS_PER_TOKEN
row = {"question_id": q["question_id"], "question_type": q["question_type"], "prompt": prompt}
R = VP.Report()
B1.check_session_prompt(R, VP, T, C, row, C.est_tokens(prompt), q, ranked, p)
assert not R.fail, R.fail

# A question about what the assistant said shows its top 10 as rounds (here every hit).
qc = dict(q, question="Can you remind me what you recommended for the notes?")
items, info = P.pack(C, MB, T, qc, ranked, P.parse("D1c:20000"))
assert info["head"] == P.CONVERSATION_HEAD and all(len(e) == 2 * len([c for c in info["included"] if c.startswith(sid)])
                                                    for (_, _, e), sid in zip(items, ["s_b", "s_c", "s_a"])), items
assert P.head_of(q, P.parse("D3:6000")) == 3 and P.head_of(qc, P.parse("D3:6000")) == 3, "only the c flag detects"
print("DENSE PACKING OK")
