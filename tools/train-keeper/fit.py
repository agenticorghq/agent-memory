"""Fits the read-outs of `crates/agent-memory-embed/src/readout.rs`.

    python pairs.py /tmp/states/pairs.tsv
    AGENT_MEMORY_CURATOR_DIR=<curator-0.5b-v3-q8> AGENT_MEMORY_STATES_OUT=/tmp/states \\
      cargo test --release -p agent-memory-embed --test curator_gguf write_the_states -- --ignored
    python fit.py /tmp/states ../../crates/agent-memory-embed/src/readout_curator_0_5b_v3.bin

Needs numpy and scikit-learn. The strength of the regularization is chosen by cross-validation on
the labelled sentences alone; no evaluation set of this repository is read here.
"""

import json
import pathlib
import sys

import numpy as np
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import log_loss, roc_auc_score
from sklearn.model_selection import GroupKFold, StratifiedKFold, cross_val_predict

def states(name):
    lines = open(pathlib.Path(sys.argv[1], name), encoding="utf-8")
    return [(marks, json.loads(state)) for marks, state in (line.rstrip("\n").split("\t") for line in lines)]


out = []


def fit(name, x, y, folds, groups=None):
    x, y = np.array(x), np.array(y).astype(int)
    mean, spread = x.mean(0), x.std(0) + 1e-6
    z = (x - mean) / spread
    best = None
    for c in (1e-4, 3e-4, 1e-3, 3e-3, 1e-2, 3e-2, 1e-1):
        model = LogisticRegression(C=c, max_iter=5000)
        p = cross_val_predict(model, z, y, groups=groups, cv=folds, method="predict_proba")[:, 1]
        loss = log_loss(y, p)
        said_yes = p > 0.5
        print(
            f"{name} C={c:g}: loss {loss:.3f}, AUC {roc_auc_score(y, p):.3f}, "
            f"found {said_yes[y == 1].mean():.3f}, false {said_yes[y == 0].mean():.3f}"
        )
        if best is None or loss < best[0]:
            best = (loss, c)
    model = LogisticRegression(C=best[1], max_iter=5000).fit(z, y)
    weights = model.coef_[0] / spread
    out.extend([*weights, model.intercept_[0] - weights @ mean])
    print(f"{name}: C={best[1]:g}, {y.sum()} of {len(y)} sentences")


sentences = states("sentences.tsv")
shuffled = StratifiedKFold(10, shuffle=True, random_state=0)
fit("keep", [v for _, v in sentences], [m[1] == "+" for m, _ in sentences], shuffled)
fit("leans", [v for _, v in sentences], [m[2] == "<" for m, _ in sentences], shuffled)
# `<number of the stretch><mark>`. Whole stretches stay together.
turns = states("turns.tsv")
fit("quoted", [v for _, v in turns], [m[-1] == '"' for m, _ in turns], GroupKFold(10), [m[:-1] for m, _ in turns])
pairs = [(m.split(":"), v) for m, v in states("pair_states.tsv")]
fit("outdated", [v for _, v in pairs], [m[1] == "1" for m, _ in pairs], GroupKFold(10), [m[0] for m, _ in pairs])
np.array(out, dtype="<f4").tofile(sys.argv[2])
