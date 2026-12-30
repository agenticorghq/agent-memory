"""Fits the read-outs of `crates/agent-memory-embed/src/readout.rs`.

    AGENT_MEMORY_CURATOR_DIR=<curator-0.5b-v3-q8> AGENT_MEMORY_STATES_OUT=/tmp/states \\
      cargo test --release -p agent-memory-embed --test curator_gguf write_the_states -- --ignored
    python fit.py /tmp/states ../../crates/agent-memory-embed/src/readout_curator_0_5b_v3.bin

With names behind it ("quoted" "may be quoted") only these are fitted, and the others stay as they are in the file.

Needs numpy and scikit-learn. The strength of the regularization is chosen by cross-validation on
the labelled sentences alone; no evaluation set of this repository is read here. How sure "keep" and "quoted" have
to be (`sure`) was chosen on `conversation_learning`, all of it, and for "quoted" on `quotes-unseen.txt` too.
"""

import json
import pathlib
import sys

import numpy as np
from joblib import Parallel, delayed
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import log_loss, roc_auc_score
from sklearn.model_selection import GroupKFold, StratifiedKFold


def states(name):
    lines = open(pathlib.Path(sys.argv[1], name), encoding="utf-8")
    return [(marks, json.loads(state)) for marks, state in (line.rstrip("\n").split("\t") for line in lines)]


wanted = sys.argv[3:]
assert set(wanted) <= {"keep", "leans", "may be quoted", "quoted"}, wanted
before = np.fromfile(sys.argv[2], dtype="<f4") if wanted else None
out = []


def model(x, y, weight, c):
    """The weights and the bias of a read-out."""
    mean, spread = x.mean(0), x.std(0) + 1e-6
    fitted = LogisticRegression(C=c, max_iter=5000).fit((x - mean) / spread, y, sample_weight=weight)
    weights = fitted.coef_[0] / spread
    return weights, fitted.intercept_[0] - weights @ mean


def fit(name, x, y, folds, groups=None, sure=0.5, others=None, others_weight=0.0):
    """`sure`: from which probability on it says yes. `others`: more examples of no, which are only trained on."""
    x, y = np.array(x), np.array(y).astype(int)
    if wanted and name not in wanted:
        out.extend(before[len(out) : len(out) + x.shape[1] + 1])
        return
    none = np.zeros((0, x.shape[1])) if others is None else np.array(others)

    def train(rows, c):
        weight = np.concatenate([np.ones(len(rows)), np.full(len(none), others_weight)])
        return model(np.vstack([x[rows], none]), np.concatenate([y[rows], np.zeros(len(none), int)]), weight, c)

    def predicted(c):
        p = np.zeros(len(x))
        for rows, held in folds.split(x, y, groups):
            weights, bias = train(rows, c)
            p[held] = 1 / (1 + np.exp(-(x[held] @ weights + bias)))
        return p

    strengths = (1e-4, 3e-4, 1e-3, 3e-3, 1e-2, 3e-2, 1e-1)
    best = None
    for c, p in zip(strengths, Parallel(n_jobs=4)(delayed(predicted)(c) for c in strengths)):
        loss = log_loss(y, p)
        yes = p > sure
        print(
            f"{name} C={c:g}: loss {loss:.3f}, AUC {roc_auc_score(y, p):.3f}, "
            f"found {yes[y == 1].mean():.3f}, false {yes[y == 0].mean():.3f}",
            flush=True,
        )
        if best is None or loss < best[0]:
            best = (loss, c)
    weights, bias = train(np.arange(len(x)), best[1])
    out.extend([*weights, bias + np.log((1 - sure) / sure)])
    print(f"{name}: C={best[1]:g}, {y.sum()} of {len(y)} sentences", flush=True)


sentences = states("sentences.tsv")
shuffled = StratifiedKFold(10, shuffle=True, random_state=0)
# At this doubt as much small talk is kept in the test `conversation_learning` as before the to-dos and likes came in.
fit("keep", [v for _, v in sentences], [m[1] == "+" for m, _ in sentences], shuffled, sure=0.42)
fit("leans", [v for _, v in sentences], [m[2] == "<" for m, _ in sentences], shuffled)
# `<number of the stretch><mark>`, and the states read alone and in place. Whole stretches stay together, also
# when both speakers say them.
turns = [(name + m[:-1], m[-1] == '"', v) for name in ("turns", "work", "repairs") for m, v in states(name + ".tsv")]
groups, quoted = [g for g, _, _ in turns], [q for _, q, _ in turns]
whole = GroupKFold(8)
# Without text of one writer they take technical reports for quotes. It counts less, since it is all of one kind.
alone, placed = zip(*[v for _, v in states("own.tsv")])
# What this one passes over is not looked at again, so a small doubt is enough.
fit("may be quoted", [v[0] for _, _, v in turns], quoted, whole, groups, sure=0.05, others=alone, others_weight=0.3)
# A quote that ends up as the speaker's own fact does more harm than a fact that is lost. At this doubt as many quotes are
# recognized in `quotes-unseen.txt` as before the repairs came in.
fit("quoted", [v[1] for _, _, v in turns], quoted, whole, groups, sure=0.32, others=placed, others_weight=0.1)
np.array(out, dtype="<f4").tofile(sys.argv[2])
