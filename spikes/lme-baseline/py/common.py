"""Shared helpers for the LongMemEval baseline (spikes/lme-baseline).

Everything that reads the downloaded data is run with `python -I`; that drops the script directory
from sys.path, so each script adds this (trusted) directory explicitly before importing this module.

The official metric functions below are a line-by-line port of LongMemEval's
src/retrieval/eval_utils.py (commit 9e0b455f4ef0e2ab8f2e582289761153549043fc). The only change is
`np.asfarray` -> `np.asarray(..., dtype=float)`, because NumPy 2 removed `asfarray`.
"""
import datetime as dt
import json
import math
import os
import pathlib
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
DATA = ROOT / "data"
RAW = DATA / "raw" / "lme"
WORK = DATA / "work"
OUT = ROOT / "out"

HF_REPO = "xiaowu0162/longmemeval-cleaned"
HF_REVISION = "98d7416c24c778c2fee6e6f3006e7a073259d48f"
FILES = {
    "s": ("longmemeval_s_cleaned.json", "d6f21ea9d60a0d56f34a05b609c79c88a451d2ae03597821ea3d5a9678c3a442"),
    "oracle": ("longmemeval_oracle.json", "821a2034d219ab45846873dd14c14f12cfe7776e73527a483f9dac095d38620c"),
}
LME_REPO = "https://github.com/xiaowu0162/LongMemEval"
LME_COMMIT = "9e0b455f4ef0e2ab8f2e582289761153549043fc"

KS = [1, 3, 5, 10, 30, 50]
QTYPES = ["single-session-user", "single-session-assistant", "single-session-preference",
          "multi-session", "temporal-reasoning", "knowledge-update"]
CHARS_PER_TOKEN = 4  # the owner's planning rule of thumb


def est_tokens(text):
    return math.ceil(len(text) / CHARS_PER_TOKEN)


def load_json(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def read_jsonl(path):
    out = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.strip():
                out.append(json.loads(line))
    return out


def atomic_write(path, text):
    """Write text to path through a temp file in the same directory, fsync, then rename, so a
    reader never sees a half-written file under the final name."""
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=path.name + ".", suffix=".tmp", dir=path.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(text)
            f.flush()
            os.fsync(f.fileno())
        os.chmod(tmp, 0o644)
        os.replace(tmp, path)
    except BaseException:
        if os.path.exists(tmp):
            os.unlink(tmp)
        raise


def write_jsonl(path, rows):
    atomic_write(path, "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows))


def parse_date(s):
    """'2023/05/20 (Sat) 02:21' -> naive datetime (no time zone in the data; read as UTC).
    Checks that the weekday in brackets matches the date."""
    d = dt.datetime.strptime(s[:10] + " " + s[-5:], "%Y/%m/%d %H:%M")
    wd = s[12:15]
    if d.strftime("%a") != wd:
        raise ValueError(f"weekday mismatch in {s!r}")
    return d


def is_abs(qid):
    return "_abs" in qid


def query_tokens(q):
    """Query terms as the core builds them (S-6 `tokens`): lower-cased alphanumeric runs,
    deduplicated in order, at most 24."""
    out, cur = [], []
    for ch in q + " ":
        if ch.isalnum():
            cur.append(ch)
        elif cur:
            t = "".join(cur).lower()
            cur = []
            if t not in out:
                out.append(t)
                if len(out) == 24:
                    break
    return out


def match_expr(toks):
    return " OR ".join('"' + t.replace('"', '""') + '"' for t in toks)


# ------------------------------------------------------------------ official corpus ids

def official_turn_ids(sess_id, session):
    """User-turn corpus ids of one session, as run_retrieval.process_item_flat_index (turn):
    `<sess_id>_<1-based index among all turns>`, and in an answer session the ids of user turns
    without has_answer get 'answer' replaced by 'noans'. Returns [(turn_index_1based, id)]."""
    out = []
    for i, turn in enumerate(session):
        if turn["role"] != "user":
            continue
        cid = f"{sess_id}_{i + 1}"
        if "answer" in sess_id and not turn.get("has_answer"):
            cid = cid.replace("answer", "noans")
        out.append((i + 1, cid))
    return out


def official_session_id(sess_id, session):
    """Session corpus id as process_item_flat_index (session)."""
    users = [t for t in session if t["role"] == "user"]
    if "answer" in sess_id and all(not t.get("has_answer") for t in users):
        return sess_id.replace("answer", "noans")
    return sess_id


def has_user_target(entry):
    return any(t.get("has_answer") for s in entry["haystack_sessions"] for t in s if t["role"] == "user")


# ------------------------------------------------------------------ official metrics (eval_utils.py)

def dcg(relevances, k):
    import numpy as np
    relevances = np.asarray(relevances, dtype=float)[:k]
    if relevances.size:
        return relevances[0] + np.sum(relevances[1:] / np.log2(np.arange(2, relevances.size + 1)))
    return 0.


def ndcg(rankings, correct_docs, corpus_ids, k=10):
    relevances = [1 if doc_id in correct_docs else 0 for doc_id in corpus_ids]
    sorted_relevances = [relevances[idx] for idx in rankings[:k]]
    ideal_relevance = sorted(relevances, reverse=True)
    ideal_dcg = dcg(ideal_relevance, k)
    actual_dcg = dcg(sorted_relevances, k)
    if ideal_dcg == 0:
        return 0.
    return actual_dcg / ideal_dcg


def evaluate_retrieval(rankings, correct_docs, corpus_ids, k=10):
    recalled_docs = set(corpus_ids[idx] for idx in rankings[:k])
    recall_any = float(any(doc in recalled_docs for doc in correct_docs))
    recall_all = float(all(doc in recalled_docs for doc in correct_docs))
    ndcg_score = ndcg(rankings, correct_docs, corpus_ids, k)
    return recall_any, recall_all, ndcg_score


def evaluate_retrieval_turn2session(rankings, correct_docs, corpus_ids, k=10):
    def strip_turn_id(docid):
        return '_'.join(docid.split('_')[:-1])
    correct_docs = list(set([strip_turn_id(x) for x in correct_docs]))
    corpus_ids = [strip_turn_id(x) for x in corpus_ids]
    effective_k = k
    unique_docids = set(corpus_ids[idx] for idx in rankings[:effective_k])
    while effective_k <= len(corpus_ids) and len(unique_docids) < k:
        effective_k += 1
        unique_docids = set(corpus_ids[idx] for idx in rankings[:effective_k])
    return evaluate_retrieval(rankings, correct_docs, corpus_ids, k=effective_k)


def metrics_for(rankings, corpus_ids, granularity):
    """Per-question metrics dict {'turn': {...}, 'session': {...}} exactly as run_retrieval.py
    fills it (turn granularity: turn metrics plus turn->session metrics; session granularity:
    session metrics only)."""
    correct = list(set(d for d in corpus_ids if "answer" in d))
    m = {"session": {}, "turn": {}}
    for k in KS:
        ra, rl, nd = evaluate_retrieval(rankings, correct, corpus_ids, k=k)
        m[granularity].update({f"recall_any@{k}": ra, f"recall_all@{k}": rl, f"ndcg_any@{k}": nd})
        if granularity == "turn":
            ra, rl, nd = evaluate_retrieval_turn2session(rankings, correct, corpus_ids, k=k)
            m["session"].update({f"recall_any@{k}": ra, f"recall_all@{k}": rl, f"ndcg_any@{k}": nd})
    return m


# ------------------------------------------------------------------ statistics

def wilson(k, n, z=1.959963984540054):
    """95 % Wilson score interval for k successes in n trials."""
    if n == 0:
        return (float("nan"), float("nan"))
    p = k / n
    den = 1 + z * z / n
    c = (p + z * z / (2 * n)) / den
    h = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / den
    return (max(0.0, c - h), min(1.0, c + h))


def cohen_kappa(a, b):
    """Cohen's kappa for two equal-length lists of binary labels."""
    n = len(a)
    if n == 0:
        return float("nan")
    po = sum(x == y for x, y in zip(a, b)) / n
    pa, pb = sum(a) / n, sum(b) / n
    pe = pa * pb + (1 - pa) * (1 - pb)
    return 1.0 if pe == 1 else (po - pe) / (1 - pe)
