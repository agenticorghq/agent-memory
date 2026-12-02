"""Checks the downloaded files and builds the deduplicated corpora.

Outputs (data/work/, git-ignored):
  turns.jsonl     one row per unique user turn across the S histories (session ids are
                  deduplicated across questions; content is checked identical per id):
                  {row, sid, turn (1-based index among all turns of the session), text}
  sessions.jsonl  one row per unique session: {row, sid, text = user turns joined by ' '}
                  (the official session-granularity document)
  queries.jsonl   one row per question: {row, question_id, text = question}
  questions.json  per question: metadata (no haystack text) plus the per-question stores in
                  chronological order: turn rows with their official corpus ids, session rows
                  with their official corpus ids
and out/data.json (revision, sha256, counts).

Run: .venv/bin/python -I py/prep.py
"""
import collections
import hashlib
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import common as C  # noqa: E402


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def main():
    hashes = {}
    for key, (name, want) in C.FILES.items():
        got = sha256(C.RAW / name)
        if got != want:
            sys.exit(f"{name}: sha256 {got} != pinned {want}")
        hashes[name] = got
    S = C.load_json(C.RAW / C.FILES["s"][0])
    O = C.load_json(C.RAW / C.FILES["oracle"][0])
    assert len(S) == 500 and len(O) == 500
    assert {x["question_id"] for x in S} == {x["question_id"] for x in O}

    turn_row, turns = {}, []          # (sid, turn) -> row
    sess_row, sessions = {}, []       # sid -> row
    sess_hash = {}
    questions = []
    unsorted = 0
    for q in S:
        dates = [C.parse_date(d) for d in q["haystack_dates"]]
        C.parse_date(q["question_date"])
        if dates != sorted(dates):
            unsorted += 1
        # chronological order of the sessions (stable on the file order for equal timestamps)
        order = sorted(range(len(dates)), key=lambda i: (dates[i], i))
        tstore, sstore = [], []
        for pos in order:
            sid, sess, date = q["haystack_session_ids"][pos], q["haystack_sessions"][pos], q["haystack_dates"][pos]
            h = hashlib.sha1(json.dumps([[t["role"], t["content"], bool(t.get("has_answer"))] for t in sess]).encode()).hexdigest()
            if sid in sess_hash:
                assert sess_hash[sid] == h, f"session {sid} differs between questions"
            else:
                sess_hash[sid] = h
                sess_row[sid] = len(sessions)
                sessions.append({"row": len(sessions), "sid": sid,
                                 "text": " ".join(t["content"] for t in sess if t["role"] == "user")})
                for ti, t in enumerate(sess):
                    if t["role"] == "user":
                        turn_row[(sid, ti + 1)] = len(turns)
                        turns.append({"row": len(turns), "sid": sid, "turn": ti + 1, "text": t["content"]})
            for ti, cid in C.official_turn_ids(sid, sess):
                tstore.append([turn_row[(sid, ti)], cid, pos])
            sstore.append([sess_row[sid], C.official_session_id(sid, sess), pos])
        questions.append({
            "question_id": q["question_id"], "question_type": q["question_type"],
            "question": q["question"], "question_date": q["question_date"], "answer": q["answer"],
            "answer_session_ids": q["answer_session_ids"], "n_sessions": len(order),
            "is_abs": C.is_abs(q["question_id"]), "has_user_target": C.has_user_target(q),
            # [row in turns.jsonl, official corpus id, haystack position], chronological order
            "turn_store": tstore,
            "session_store": sstore,
        })
    C.WORK.mkdir(parents=True, exist_ok=True)
    C.write_jsonl(C.WORK / "turns.jsonl", turns)
    C.write_jsonl(C.WORK / "sessions.jsonl", sessions)
    C.write_jsonl(C.WORK / "queries.jsonl", [{"row": i, "question_id": q["question_id"], "text": q["question"]}
                                              for i, q in enumerate(questions)])
    C.atomic_write(C.WORK / "questions.json", json.dumps(questions))
    evaluated = [q for q in questions if not q["is_abs"] and q["has_user_target"]]
    info = {
        "dataset": {"hf_repo": C.HF_REPO, "revision": C.HF_REVISION, "sha256": hashes,
                    "licence_tag": "mit (filler sessions from ShareGPT and UltraChat: terms not verified)"},
        "official_code": {"repo": C.LME_REPO, "commit": C.LME_COMMIT},
        "questions": len(questions),
        "question_types": dict(collections.Counter(q["question_type"] for q in questions)),
        "abstention": sum(q["is_abs"] for q in questions),
        "no_user_evidence_turn_non_abs": sum((not q["is_abs"]) and not q["has_user_target"] for q in questions),
        "retrieval_evaluated": len(evaluated),
        "retrieval_evaluated_by_type": dict(collections.Counter(q["question_type"] for q in evaluated)),
        "session_references": sum(q["n_sessions"] for q in questions),
        "unique_sessions": len(sessions),
        "unique_user_turns": len(turns),
        "user_turn_refs": sum(len(q["turn_store"]) for q in questions),
        "user_turns_per_question": {"min": min(len(q["turn_store"]) for q in questions),
                                    "median": sorted(len(q["turn_store"]) for q in questions)[250],
                                    "max": max(len(q["turn_store"]) for q in questions)},
        "questions_with_unsorted_haystack_dates": unsorted,
        "user_turn_chars": sum(len(t["text"]) for t in turns),
        "session_doc_chars": sum(len(s["text"]) for s in sessions),
    }
    C.OUT.mkdir(exist_ok=True)
    C.atomic_write(C.OUT / "data.json", json.dumps(info, indent=1) + "\n")
    print(json.dumps(info, indent=1))


if __name__ == "__main__":
    main()
