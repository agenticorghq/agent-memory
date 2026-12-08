"""Smoke test of the round-25 annotations through the I3 dry-run checks, on a synthetic question
(no dataset needed): `python3 -I test_lme_i4.py <spike dir>` (spikes/lme-baseline).

Packs one made-up question with `lme_i3_pack`, annotates it with `lme_i4_pack` (relative dates and
newest marks), builds the official reader prompt and runs `lme_i3_batches.check_prompt` with the
flags: no failure. Then three mutants (a wrong relative date, a wrong mark, an unannotated date line)
must each fail.
"""
import calendar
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
import lme_i1_pack as P  # noqa: E402
import lme_i3_batches as B3  # noqa: E402
import lme_i3_pack as P2  # noqa: E402
import lme_i4_pack as P4  # noqa: E402

DAY = 86_400_000


def session(i, words):
    return [{"role": "user", "content": f"Session {i}: {words}"}, {"role": "assistant", "content": f"Noted session {i}."}]


q = {
    "question_id": "synthetic_ku_1", "question_type": "knowledge-update",
    "question": "Where does the user live now?", "answer": "Austin",
    "question_date": "2023/05/30 (Tue) 23:40",
    "haystack_session_ids": ["s_a", "s_b", "s_c"],
    "haystack_dates": ["2023/04/01 (Sat) 10:00", "2023/05/01 (Mon) 10:00", "2023/05/20 (Sat) 10:00"],
    "haystack_sessions": [session(1, "I live in Denver and love it."), session(2, "Lunch ideas please."), session(3, "I just moved to Austin!")],
}
ranked = [cid for sid, s in zip(q["haystack_session_ids"], q["haystack_sessions"]) for _, cid in C.official_turn_ids(sid, s)]
base = calendar.timegm(C.parse_date("2023/04/01 (Sat) 10:00").timetuple()) * 1000 // DAY * DAY
facts = [
    {"rank": 1, "text": "The user lives in Denver.", "valid_from": base, "triple": ["User", "LIVES_IN", "Denver"], "turns": [ranked[0]]},
    {"rank": 2, "text": "The user moved to Austin.", "valid_from": base + 49 * DAY, "triple": ["User", "LIVES_IN", "Austin"], "turns": [ranked[-1]]},
]
p = P.parse("S2f:16000")
flags = {"rel", "marks"}
items, info = P2.pack(C, MB, T, q, ranked, facts, p["spec"], 1000, "items")
items = P4.annotate(items, q["question_date"], facts, True, True)
prompt = T.reader_prompt(MB.history(items), q["question_date"], q["question"])
row = {"question_id": q["question_id"], "question_type": q["question_type"], "prompt": prompt}

R = VP.Report()
B3.check_prompt(R, VP, T, C, row, C.est_tokens(prompt), q, ranked, facts, p, 1000, "items", flags)
assert not R.fail, R.fail
assert "days before the current date)" in prompt and "(newest of 2 notes on this)" in prompt and P4.OLDER in prompt, prompt

mutants = {
    "wrong relative date": prompt.replace(" days before the current date)", "0 days before the current date)", 1),
    "wrong mark": prompt.replace(P4.OLDER, " (newest of 2 notes on this)", 1),
    "unannotated date": prompt.replace(" (10 days before the current date)", "", 1),
}
for name, mp in mutants.items():
    assert mp != prompt, name
    N = VP.Report()
    B3.check_prompt(N, VP, T, C, {**row, "prompt": mp}, C.est_tokens(mp), q, ranked, facts, p, 1000, "items", flags)
    assert N.fail, f"mutant not caught: {name}"
print("test_lme_i4 passed: annotated prompt checks clean, 3 mutants caught")
