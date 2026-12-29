"""Fits when a sentence says the same as a deleted memory (`same_odds` in crates/agent-memory-core/src/write/said.rs).

    export V=<data>/models/verifier-v5-multilingual/<hash> G=<data>/models/granite-embedding-small-english-r2/<hash>
    for f in sentences unseen; do
      cargo run --release -p agent-memory-embed --example said_features -- $V tools/train-said/$f.txt $G > /tmp/$f.tsv
    done
    python3 tools/train-said/fit.py /tmp/sentences.tsv /tmp/unseen.tsv

Needs numpy and scikit-learn. Prints the weights, what cross-validation over the memories finds, and how the weights do
on the sentences that were never fitted.
"""
import re
import sys
import warnings

import numpy as np
from sklearn.linear_model import LogisticRegression
from sklearn.model_selection import GroupKFold

# The name of the parameter `C` changes between versions of scikit-learn.
warnings.filterwarnings("ignore", category=FutureWarning)

NAMES = ["alike", "related", "same", "differ", "support"]


def load(path):
    rows = []
    for line in open(path):
        label, *numbers, memory, sentence = line.rstrip("\n").split("\t")
        alike, *n = map(float, numbers)
        # Memories are compared sentence by sentence, so those of several sentences are left out here.
        if re.search(r"[.!?] \S", memory):
            continue
        # Other memories' sentences may happen to say the same.
        if label == "x" and alike > 0.84:
            continue
        rows.append((label, alike, np.array(n).reshape(2, 4), memory))
    return rows


def odds(p):
    return np.log((min(p, 1) + 1e-3) / (1 - min(p, 1) + 1e-3))


def features(row):
    _, alike, both, _ = row  # one line per order: same, replaces, conflicts, support
    related, differ = both[:, :3].sum(1), both[:, 1:3].sum(1)
    return [alike, odds(related.max()), odds(both[:, 0].max()), odds(differ.min()), odds(both[:, 3].max())]


def report(name, said, labels):
    count = lambda l: f"{(said & (labels == l)).sum()} of {(labels == l).sum()}"
    print(f"{name}: found {count('-')}, other facts of the conversation hit {count('+')}, unrelated ones {count('x')}")


def arrays(rows):
    return np.array([features(r) for r in rows]), np.array([r[0] for r in rows])


train, unseen = load(sys.argv[1]), load(sys.argv[2])
x, labels = arrays(train)
y, weight = labels == "-", np.where(labels == "x", 0.2, 1)
fit = lambda i: LogisticRegression(max_iter=5000, C=10).fit(x[i], y[i], sample_weight=weight[i])
said = np.zeros(len(y), bool)
for a, b in GroupKFold(10).split(x, y, [r[3] for r in train]):
    said[b] = fit(a).predict(x[b])
report("cross-validated", said, labels)
model = fit(np.arange(len(y)))
print({n: float(w) for n, w in zip(NAMES, model.coef_[0].round(3))}, "constant", model.intercept_[0].round(3))
print("lowest vector likeness of one that says the same:", x[y][:, 0].min().round(3))
u, unseen_labels = arrays(unseen)
report("unseen", model.predict(u), unseen_labels)
