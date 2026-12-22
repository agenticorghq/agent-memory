"""Fits the two read-outs of `crates/agent-memory-embed/src/readout.rs`.

    AGENT_MEMORY_CURATOR_DIR=<curator-0.5b-v3-q8> AGENT_MEMORY_STATES_OUT=/tmp/states.tsv \\
      cargo test --release -p agent-memory-embed --test curator_gguf write_the_states -- --ignored
    python fit.py /tmp/states.tsv ../../crates/agent-memory-embed/src/readout_curator_0_5b_v3.bin

Needs numpy and scikit-learn. The strength of the regularization is chosen by cross-validation on
the labelled sentences alone; no evaluation set of this repository is read here.
"""

import json
import sys

import numpy as np
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import log_loss, roc_auc_score
from sklearn.model_selection import StratifiedKFold, cross_val_predict

rows = [line.rstrip("\n").split("\t") for line in open(sys.argv[1], encoding="utf-8")]
x = np.array([json.loads(v) for _, v in rows])
mean, spread = x.mean(0), x.std(0) + 1e-6
z = (x - mean) / spread
folds = StratifiedKFold(10, shuffle=True, random_state=0)

out = []
for name, place, mark in (("keep", 1, "+"), ("leans", 2, "<")):
    y = np.array([m[place] == mark for m, _ in rows]).astype(int)
    best = None
    for c in (1e-4, 3e-4, 1e-3, 3e-3, 1e-2, 3e-2, 1e-1):
        model = LogisticRegression(C=c, max_iter=5000)
        p = cross_val_predict(model, z, y, cv=folds, method="predict_proba")[:, 1]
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
    out += [*weights, model.intercept_[0] - weights @ mean]
    print(f"{name}: C={best[1]:g}, {y.sum()} of {len(y)} sentences")
np.array(out, dtype="<f4").tofile(sys.argv[2])
