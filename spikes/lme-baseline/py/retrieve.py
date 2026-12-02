"""Retrieval over LongMemEval-S with the prototyped search layer, scored with the official metrics.

One store per question (its own history only), in chronological order. Corpus and ids follow
LongMemEval's run_retrieval.py: user turns only; turn granularity (`<session>_<1-based turn>`,
'noans' renaming in answer sessions) with turn->session aggregation, and session granularity
(user turns of a session joined by ' ').

Generators (agent-memory recall §3.1/§3.2, S-6):
  lexical   FTS5 `porter unicode61 remove_diacritics 2`, contentless, rank bm25(1.0, 0.6). Query:
            lower-cased alphanumeric terms, quoted, OR-ed, <= 24. Design shape "complete": terms in
            > 2 % of the store's rows are left out of the MATCH when a rarer term remains, the top
            4 x 50 candidates are scored with BM25 over *all* query terms (taken from FTS5 itself,
            i.e. the exact version of the core's completion); frequent-only queries take the newest
            2,000 matches. Returns 50.
  vector    granite-embedding-97m-multilingual-r2 (ort f32, CLS, L2, 512 tokens). Codes = sign(v - mu),
            mu = S-6 mean vector; Hamming top k' = 32 x 50 = 1,600, exact f32 rerank. Returns 50.
  hybrid    weighted RRF, k = 60, w_L = w_V = 1.0 (recall §3.2; no graph generator here).
Query terms absent from the store (document count 0) are dropped before classification.

Two families of rows:
  as designed      each generator scored on the list it returns (lexical <= 50, vector 50, hybrid =
                   RRF of those two lists cut at recall's k = 50); a list shorter than k counts the
                   missing ranks as misses (session-level @30/@50 are bounded by the 50 turns).
  full rankings    the official protocol (every store item ranked): `lexical_full` (FTS5 BM25 over
                   all terms, matched rows by score, then unmatched rows newest first), `vector_full`
                   (exact cosine), `hybrid_full` (RRF over the two full rankings) and `bm25_official`.
  `hybrid_unw50`   RRF of the unwindowed lexical top 50 and the vector top 50: the design with the
                   frequent-term rule switched off (what a store-size floor for that rule would give).

Run: .venv/bin/python -I py/retrieve.py [--no-vector]
"""
import argparse
import collections
import json
import os
import sqlite3
import sys
import time

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import common as C  # noqa: E402

DIMS = 384
LIMIT = 50
CAND = 4 * LIMIT        # FTS subquery size (H16)
FREQ_FRAC = 0.02        # frequent-term threshold (storage §10.3)
WINDOW = 2000           # frequent-only window
CODE_CAND = 32          # search.code_candidates (S-6 recommendation): k' = 32 x limit
RRF_K = 60
W_L, W_V = 1.0, 1.0
EMB = C.DATA / "emb"

FTS_DDL = """
CREATE VIRTUAL TABLE memory_fts USING fts5(text, search_extra, content = '', contentless_delete = 1,
                                           tokenize = 'porter unicode61 remove_diacritics 2');
CREATE VIRTUAL TABLE memory_fts_vocab USING fts5vocab(memory_fts, row);
CREATE VIRTUAL TABLE temp.qtok USING fts5(x, tokenize = 'porter unicode61 remove_diacritics 2');
CREATE VIRTUAL TABLE temp.qtok_v USING fts5vocab(temp, qtok, instance);
"""


# ------------------------------------------------------------------ lexical

class LexStore:
    """One in-memory FTS5 store; rowid = 1 + chronological position."""

    def __init__(self, texts):
        self.c = sqlite3.connect(":memory:")
        self.c.executescript(FTS_DDL)
        self.c.execute("INSERT INTO memory_fts(memory_fts, rank) VALUES ('rank', 'bm25(1.0, 0.6)')")
        self.c.executemany("INSERT INTO memory_fts(rowid, text, search_extra) VALUES (?, ?, '')",
                           [(i + 1, t) for i, t in enumerate(texts)])
        self.n = len(texts)
        self.threshold = int(self.n * FREQ_FRAC)

    def stems(self, toks):
        self.c.execute("DELETE FROM temp.qtok")
        self.c.executemany("INSERT INTO temp.qtok(rowid, x) VALUES (?, ?)", [(i + 1, t) for i, t in enumerate(toks)])
        out = {}
        for doc, term in self.c.execute("SELECT doc, term FROM temp.qtok_v"):
            out[toks[doc - 1]] = term
        return out

    def df(self, term):
        r = self.c.execute("SELECT doc FROM memory_fts_vocab WHERE term = ?", (term,)).fetchone()
        return r[0] if r else 0

    def bm25_all(self, toks):
        """{rowid: score} for every row matching any term (higher is better)."""
        if not toks:
            return {}
        return {r: -s for r, s in self.c.execute("SELECT rowid, rank FROM memory_fts WHERE memory_fts MATCH ?", (C.match_expr(toks),))}

    def search(self, toks):
        """Design shape 'complete'. Returns (top-50 rowids, class, full BM25 scores)."""
        st = self.stems(toks)
        df = {t: self.df(st[t]) for t in toks if t in st}
        self.literal_empty = bool([t for t in df if df[t] <= self.threshold]) and not [t for t in df if 0 < df[t] <= self.threshold]
        # terms absent from the store (df = 0) cannot match: they are dropped instead of making the
        # query "mixed" (the literal reading, which then MATCHes only absent terms, returns nothing)
        toks = [t for t in toks if df.get(t, 0) > 0]
        full = self.bm25_all(toks)
        freq = [t for t in toks if df[t] > self.threshold]
        rare = [t for t in toks if t not in freq]
        if not toks:
            return [], "empty", full
        if rare:
            cls = "mixed" if freq else "rare_only"
            cands = [r for (r,) in self.c.execute("SELECT rowid FROM memory_fts WHERE memory_fts MATCH ? ORDER BY rank LIMIT ?",
                                                    (C.match_expr(rare), CAND))]
        else:
            cls = "frequent_only"
            cands = [r for (r,) in self.c.execute("SELECT rowid FROM memory_fts WHERE memory_fts MATCH ? ORDER BY rowid DESC LIMIT ?",
                                                    (C.match_expr(toks), WINDOW))]
        cands.sort(key=lambda r: (-full[r], -r))
        return cands[:LIMIT], cls, full


def lexical_tail(ranked, full, n):
    """Matched rows in the given order, then the unmatched rows newest first."""
    seen = set(ranked)
    return list(ranked) + [r for r in range(n, 0, -1) if r not in seen]


# ------------------------------------------------------------------ vector

def pack_codes(v, mu):
    return np.packbits((v - mu) > 0, axis=1).view(np.uint64)  # (n, 6)


def vector_search(vecs, q, mu, kprime):
    """Centred codes: Hamming top k' (ties by index), exact f32 rerank, top 50; returns
    (top-50 indices, full exact order)."""
    codes = pack_codes(vecs, mu)
    qc = pack_codes(q[None, :], mu)[0]
    ham = np.bitwise_count(codes ^ qc).sum(axis=1)
    kp = min(kprime, len(vecs))
    cand = np.argsort(ham, kind="stable")[:kp]
    sims = vecs @ q
    top = cand[np.argsort(-sims[cand], kind="stable")][:LIMIT]
    exact = np.argsort(-sims, kind="stable")
    return [int(i) for i in top], [int(i) for i in exact], ham


def code_recall(vecs, q, mu, kp, exact50):
    codes = pack_codes(vecs, mu) if mu is not None else np.packbits(vecs > 0, axis=1).view(np.uint64)
    qc = (pack_codes(q[None, :], mu) if mu is not None else np.packbits(q[None, :] > 0, axis=1).view(np.uint64))[0]
    ham = np.bitwise_count(codes ^ qc).sum(axis=1)
    cand = np.argsort(ham, kind="stable")[:kp]
    sims = vecs[cand] @ q
    top = cand[np.argsort(-sims, kind="stable")][:LIMIT]
    return len(set(top.tolist()) & set(exact50)) / min(LIMIT, len(vecs))


# ------------------------------------------------------------------ fusion

def rrf(lists):
    s = collections.defaultdict(float)
    for lst, w in lists:
        for i, d in enumerate(lst):
            s[d] += w / (RRF_K + i + 1)
    return sorted(s, key=lambda d: (-s[d], d))


# ------------------------------------------------------------------ main

def averaged(per_q, questions, level):
    """Official averaging: skip abstention and questions without a user evidence turn."""
    keep = [i for i, q in enumerate(questions) if not q["is_abs"] and q["has_user_target"]]
    names = per_q[keep[0]][level].keys()
    avg = {k: float(np.mean([per_q[i][level][k] for i in keep])) for k in names}
    by_type = {}
    for t in C.QTYPES:
        ids = [i for i in keep if questions[i]["question_type"] == t]
        if ids:
            by_type[t] = {"n": len(ids), **{k: float(np.mean([per_q[i][level][k] for i in ids])) for k in names}}
    return avg, by_type, len(keep)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--no-vector", action="store_true")
    args = ap.parse_args()
    from rank_bm25 import BM25Okapi

    questions = C.load_json(C.WORK / "questions.json")
    turns = C.read_jsonl(C.WORK / "turns.jsonl")
    sessions = C.read_jsonl(C.WORK / "sessions.jsonl")
    vec = {}
    if not args.no_vector:
        vec["turn"] = np.fromfile(EMB / "turns.f32", dtype=np.float32).reshape(-1, DIMS)
        vec["session"] = np.fromfile(EMB / "sessions.f32", dtype=np.float32).reshape(-1, DIMS) if (EMB / "sessions.f32").exists() else None
        vec["query"] = np.fromfile(EMB / "queries.f32", dtype=np.float32).reshape(-1, DIMS)
        assert len(vec["turn"]) == len(turns) and len(vec["query"]) == len(questions)
        if vec["session"] is not None and len(vec["session"]) != len(sessions):
            print("sessions.f32 incomplete: session-granularity vector runs skipped")
            vec["session"] = None
        mu = np.array(json.loads((C.OUT / "granite_mean_s6.json").read_text())["mean"], dtype=np.float32)

    granularities = {"turn": (turns, "turn_store"), "session": (sessions, "session_store")}
    results, rankings, diag = {}, collections.defaultdict(list), collections.defaultdict(list)
    t0 = time.time()
    for gran, (rows, key) in granularities.items():
        have_vec = not args.no_vector and vec.get(gran) is not None
        methods = ["lexical", "lexical_full", "bm25_official"] + (["vector", "hybrid", "hybrid_unw50", "vector_full", "hybrid_full"] if have_vec else [])
        per_q = {m: [] for m in methods}
        for qi, q in enumerate(questions):
            store = q[key]                                   # chronological: [row, cid, pos]
            n = len(store)
            if gran == "turn":                               # official corpus order: haystack position, then turn
                off = sorted(range(n), key=lambda i: (store[i][2], rows[store[i][0]]["turn"]))
            else:
                off = sorted(range(n), key=lambda i: store[i][2])
            chron_to_off = {c: o for o, c in enumerate(off)}
            corpus_ids = [store[c][1] for c in off]
            texts_off = [rows[store[c][0]]["text"] for c in off]
            # lexical (rowid = 1 + chronological index)
            lx = LexStore([rows[r[0]]["text"] for r in store])
            toks = C.query_tokens(q["question"])
            top, cls, full = lx.search(toks)
            lx.c.close()
            diag[f"{gran}_lexical_literal_reading_empty"].append(lx.literal_empty)
            diag[f"{gran}_lexical_class"].append(cls)
            diag[f"{gran}_lexical_len"].append(len(top))
            lex_top = [chron_to_off[r - 1] for r in top]
            unw = sorted(full, key=lambda r: (-full[r], -r))
            lex_full = [chron_to_off[r - 1] for r in lexical_tail(unw, full, n)]
            diag[f"{gran}_lexical_matched"].append(len(full))
            # official flat-bm25
            bm = BM25Okapi([d.split(" ") for d in texts_off])
            bm_rank = [int(i) for i in np.argsort(bm.get_scores(q["question"].split(" ")))[::-1]]
            ranks = {"lexical": lex_top, "lexical_full": lex_full, "bm25_official": bm_rank}
            if have_vec:
                V = vec[gran][[store[c][0] for c in off]]
                qv = vec["query"][qi]
                vtop, exact, _ = vector_search(V, qv, mu, CODE_CAND * LIMIT)
                assert vtop == exact[:LIMIT], "code path differs from exact search"
                for kp in (50, 100, 200):
                    diag[f"{gran}_centred_recall50_k{kp}"].append(code_recall(V, qv, mu, kp, exact[:LIMIT]))
                    diag[f"{gran}_sign_recall50_k{kp}"].append(code_recall(V, qv, None, kp, exact[:LIMIT]))
                ranks["vector"] = vtop
                ranks["hybrid"] = rrf([(lex_top, W_L), (vtop, W_V)])[:LIMIT]
                ranks["hybrid_unw50"] = rrf([(lex_full[:LIMIT], W_L), (vtop, W_V)])[:LIMIT]
                ranks["vector_full"] = exact
                ranks["hybrid_full"] = rrf([(lex_full, W_L), (exact, W_V)])
            for m in methods:
                per_q[m].append(C.metrics_for(ranks[m], corpus_ids, gran))
                rankings[(m, gran)].append({"question_id": q["question_id"], "ranked": [corpus_ids[i] for i in ranks[m][:100]]})
        for m in methods:
            levels = ["turn", "session"] if gran == "turn" else ["session"]
            res = {}
            for lv in levels:
                avg, by_type, nq = averaged(per_q[m], questions, lv)
                res[lv] = {"n": nq, "avg": avg, "by_type": by_type}
            results[f"{m}@{gran}"] = res
        print(f"{gran}: done in {time.time() - t0:.0f} s", flush=True)

    d = {}
    for k, v in diag.items():
        if k.endswith("_class"):
            d[k] = dict(collections.Counter(v))
        elif k.endswith("_empty"):
            d[k] = int(sum(v))
        elif k.endswith("_len") or k.endswith("_matched"):
            a = np.array(v)
            d[k] = {"mean": float(a.mean()), "p10": float(np.percentile(a, 10)), "p50": float(np.percentile(a, 50)),
                    "lt5": int((a < 5).sum()), "lt10": int((a < 10).sum()), "lt50": int((a < 50).sum())}
        else:
            d[k] = {"mean": float(np.mean(v)), "min": float(np.min(v))}
    out = {
        "config": {"limit": LIMIT, "fts_candidates": CAND, "frequent_fraction": FREQ_FRAC, "frequent_window": WINDOW,
                   "code_candidates_per_result": CODE_CAND, "kprime": CODE_CAND * LIMIT, "rrf_k": RRF_K, "w_L": W_L, "w_V": W_V,
                   "sqlite": sqlite3.sqlite_version, "tokenizer": "porter unicode61 remove_diacritics 2",
                   "embedding": "granite-embedding-97m-multilingual-r2 rev 835ad14087e140460703cf0fae09f97d469d65c2, onnx/model.onnx f32 (sha256 68e592b1...), ort 1.32.0, CLS, L2, 512 tokens",
                   "code_centre": "S-6 mean vector (out/granite_mean_s6.json)"},
        "results": results,
        "diagnostics": d,
    }
    C.atomic_write(C.OUT / ("retrieval_lexical.json" if args.no_vector else "retrieval.json"), json.dumps(out, indent=1) + "\n")
    for (m, gran), rows_ in rankings.items():
        C.write_jsonl(C.WORK / f"rankings_{m}_{gran}.jsonl", rows_)
    print(json.dumps({k: {lv: {x: round(v[lv]["avg"][x], 4) for x in ("recall_all@5", "ndcg_any@5", "recall_all@10", "ndcg_any@10")}
                          for lv in v} for k, v in results.items()}, indent=1))
    print(json.dumps(d, indent=1))


if __name__ == "__main__":
    main()
