"""Fits the read-out `wish` of `crates/agent-memory-embed/src/readout.rs`: does a user say in this sentence how the
assistant should work or answer from now on?

    cargo build --release -p agent-memory-embed --example sentence_states
    python fit.py <curator-0.5b-v3-q8> <sentence_states> ../../crates/agent-memory-embed/src/wish_curator_0_5b_v3.bin

Needs numpy and scikit-learn, and about a minute. It reads `wishes.txt` and, as examples of no, what the sentences of
`tools/train-keeper` hold worth keeping. No evaluation set is read here.
"""

import pathlib
import re
import subprocess
import sys
import tempfile

import numpy as np
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import roc_auc_score
from sklearn.model_selection import StratifiedKFold

# How strongly the weights are held back, how much a wish counts next to another sentence, and from which score on it
# is one: chosen on the open half of the test conversations (docs/plans/v2.2-standing-wishes.md).
STRENGTH, WEIGHT, SURE = 0.01, 2, 0.3

here = pathlib.Path(__file__).parent
curator, reader, out = sys.argv[1:]
own = [(line[0] == "+", line[2:].strip()) for line in open(here / "wishes.txt", encoding="utf-8") if line[:2] in ("+ ", "- ")]
known = {text for _, text in own}
keeper = (line.rstrip("\n").split(" ", 1) for line in open(here / "../train-keeper/sentences.txt", encoding="utf-8"))
kept = [(False, text) for marks, text in (k for k in keeper if len(k) == 2) if re.match(r"[ua]\+", marks) and text not in known]
rows = own + kept
with tempfile.NamedTemporaryFile("w", suffix=".txt", encoding="utf-8") as lines:
    lines.write("".join(text + "\n" for _, text in rows))
    lines.flush()
    states = subprocess.run([reader, curator, lines.name], check=True, capture_output=True, text=True).stdout
x = np.array([[float(v) for v in line.split("\t")] for line in states.splitlines()])
y = np.array([wish for wish, _ in rows])
assert len(x) == len(y)


def fit(x, y):
    mean, spread = x.mean(0), x.std(0) + 1e-6
    fitted = LogisticRegression(C=STRENGTH, max_iter=5000, class_weight={False: 1, True: WEIGHT}).fit((x - mean) / spread, y)
    weights = fitted.coef_[0] / spread
    return np.append(weights, fitted.intercept_[0] - weights @ mean - SURE)


score = np.zeros(len(y))
for train, held in StratifiedKFold(8, shuffle=True, random_state=0).split(x, y):
    w = fit(x[train], y[train])
    score[held] = x[held] @ w[:-1] + w[-1]
print(f"{y.sum()} wishes, {(~y).sum()} others: AUC {roc_auc_score(y, score):.3f}, found {(score[y] > 0).mean():.3f}, "
      f"wrong {(score[~y] > 0).mean():.3f} (each eighth scored by the others)")
fit(x, y).astype("<f4").tofile(out)
