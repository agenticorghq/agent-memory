"""Fits the read-out of `crates/agent-memory-embed/src/relation.rs` for one verifier.

    python fit.py <verifier directory> ../../crates/agent-memory-embed/src/relation_<verifier>.bin [slots-auto.txt]

`slots-auto.txt` is for a multilingual verifier. Needs numpy, torch and transformers. The verifier itself does
not change. The strength of the regularization is chosen by cross-validation over whole subjects, a translated
one together with its original. No evaluation set of this repository is read here.
"""

import pathlib
import random
import re
import sys

import numpy as np
import torch
import torch.nn.functional as F
from transformers import AutoTokenizer

sys.path.insert(0, str(pathlib.Path(__file__).parent.parent / "train-verifier"))
from thinned import load  # noqa: E402

KINDS = ["unrelated", "same", "replaces", "conflicts"]
# Kinds that say the same about a pair in either order.
EITHER_WAY = {0, 1, 3}
FOLDS = 5
# Related statements are rare, so each such pair is said in this many ways, which share its weight.
WAYS = 3


# How people begin a sentence when they talk.
OPENINGS = {
    "en": ["Yes,", "No,", "By the way,", "Oh, and", "So", "Well,", "OK,", "Just so you know,"],
    "es": ["Sí,", "No,", "Por cierto,", "Ah, y", "Pues", "Bueno,", "Vale,", "Para que lo sepas,"],
    "pt": ["Sim,", "Não,", "Já agora,", "Ah, e", "Então", "Bem,", "OK,", "Para saberes,"],
}

# A number with one of these is a date. The same on another day can be true too.
MONTHS = re.compile(
    "january|february|march|april|may|june|july|august|september|october|november|december"
    "|enero|febrero|marzo|abril|mayo|junio|julio|agosto|septiembre|octubre|noviembre|diciembre"
    "|janeiro|fevereiro|março|abril|maio|junho|julho|setembro|outubro|novembro|dezembro",
    re.IGNORECASE,
)


def subjects(path):
    """`(language, original, questions)` of each subject, each question `[first, change, other, reworded]`. `original` is the
    place in `slots.txt` of the subject that this one translates, or its own."""
    out = []
    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if line.startswith("@"):
            language, *original = line[1:].split()
            out.append((language, int(original[0]) if original else len(out), []))
        elif line and not line.startswith("#"):
            fields = [None if f.strip() == "-" else f.strip() for f in line.split("|")]
            assert len(fields) == 4, line
            out[-1][2].append(fields)
    return out


def spoken(text, language, dice):
    """`text` as somebody might say or type it: half of the time as it is written."""
    if dice.random() < 0.5:
        return text
    if dice.random() < 0.5:
        text = f"{dice.choice(OPENINGS[language])} {text}"
    if dice.random() < 0.5:
        text = text.lower() if dice.random() < 0.5 else text[0].lower() + text[1:]
    return text.rstrip(".") if dice.random() < 0.5 else text


def other_amount(text, firsts, dice):
    """`text` with another amount in it, which can't be true at the same time: "costs 90 euros", "costs 140 euros". None without an amount.
    A number that another statement about the subject has too is a name ("Release 9")."""
    numbers = re.finditer(r"(?<![\w.,:])\d+(?:[.,]\d+)*(?![\w:])", text)
    amounts = [n for n in numbers if n[0].strip("0.,") and sum(n[0] in f for f in firsts) == 1]
    if not amounts or MONTHS.search(text):
        return None
    n = new = amounts[-1][0]
    while new == n:
        if re.fullmatch("(18|19|20)\\d\\d", n):  # a year
            new = str(int(n) + dice.randint(-4, 4))
        else:
            new = re.sub("[1-9]", lambda d: d[0] if dice.random() < 0.3 else str(dice.randint(1, 9)), n)
    return text[: amounts[-1].start()] + new + text[amounts[-1].end() :]


def pairs(subjects):
    """`(later, earlier, kind, original, weight)` for every two statements about one subject. One in four
    times the later one comes with a statement that answers a third question, before or after it.

    Where the order does not matter (`EITHER_WAY`) each pair is given once."""
    out = []
    dice = random.Random(0)
    for language, s, questions in subjects:
        firsts = [q[0] for q in questions]

        def add(a, b, kind, i, j):
            others = [q[0] for k, q in enumerate(questions) if k not in (i, j)]
            ways = WAYS if kind else 1
            for _ in range(ways):
                later, earlier = spoken(a, language, dice), spoken(b, language, dice)
                if others and dice.random() < 0.25:
                    both = [later, spoken(dice.choice(others), language, dice)]
                    dice.shuffle(both)
                    later = " ".join(t if t.endswith(".") else t + "." for t in both)
                out.append((later, earlier, kind, s, 1 / ways))

        for i, (first, change, other, reworded) in enumerate(questions):
            for old in filter(None, (first, reworded)):
                if change:
                    add(change, old, 2, i, i)
                if other:
                    add(other, old, 3, i, i)
            if reworded:
                add(reworded, first, 1, i, i)
            if amount := other_amount(first, firsts, dice):
                add(amount, first, 3, i, i)
            for j in range(i):
                for a in filter(None, questions[i]):
                    for b in filter(None, questions[j]):
                        add(a, b, 0, i, j)
    return out


def states(tokenizer, model, texts):
    """Per text pair: the first token of the last layer, and the means of what the last two layers read."""
    order = sorted(range(len(texts)), key=lambda i: len(texts[i][0]) + len(texts[i][1]))
    out = torch.zeros(len(texts), 3 * model.config.hidden_size)
    with torch.inference_mode():
        for k in range(0, len(order), 128):
            batch = order[k : k + 128]
            x = tokenizer(*map(list, zip(*(texts[i] for i in batch))), padding=True, return_tensors="pt")
            if model.config.type_vocab_size == 1:
                x.pop("token_type_ids", None)
            layers = model.base_model(**x, output_hidden_states=True).hidden_states
            mask = x["attention_mask"][..., None].float()
            mean = lambda h: (h * mask).sum(1) / mask.sum(1)
            out[batch] = torch.cat([layers[-1][:, 0], mean(layers[-2]), mean(layers[-3])], 1)
    return out


def loss_of(log_odds, y, weight):
    return (F.nll_loss(log_odds, y, reduction="none") * weight).sum() / weight.sum()


def fit(x, y, weight, c):
    """Multinomial logistic regression, `[values + 1, kinds]`, the bias last."""
    w = torch.zeros(x.shape[1] + 1, len(KINDS), requires_grad=True)
    optimizer = torch.optim.LBFGS([w], max_iter=100, line_search_fn="strong_wolfe")

    def loss():
        optimizer.zero_grad()
        out = loss_of((x @ w[:-1] + w[-1]).log_softmax(1), y, weight) + (w[:-1] ** 2).sum() / (2 * c * weight.sum())
        out.backward()
        return out

    optimizer.step(loss)
    return w.detach()


def odds(x, w):
    return (x @ w[:-1] + w[-1]).softmax(1)


def main():
    folder, target, *more = sys.argv[1:]
    tokenizer = AutoTokenizer.from_pretrained(folder)
    model = load(folder)
    files = [pathlib.Path(__file__).with_name("slots.txt"), *more]
    rows = pairs([subject for file in files for subject in subjects(file)])
    there = states(tokenizer, model, [r[:2] for r in rows])
    back = states(tokenizer, model, [(r[1], r[0]) for r in rows])
    turned = [i for i, r in enumerate(rows) if r[2] in EITHER_WAY]
    x = torch.cat([torch.cat([there, back], 1), torch.cat([back[turned], there[turned]], 1)])
    rows += [rows[i] for i in turned]
    y = torch.tensor([r[2] for r in rows])
    subject = torch.tensor([r[3] for r in rows])
    weight = torch.tensor([r[4] for r in rows])
    mean, spread = x.mean(0), x.std(0) + 1e-6
    z = (x - mean) / spread

    best = None
    for c in (1e-2, 3e-2, 1e-1):
        p = torch.zeros(len(y), len(KINDS))
        for k in range(FOLDS):
            held = subject % FOLDS == k
            p[held] = odds(z[held], fit(z[~held], y[~held], weight[~held], c))
        loss = loss_of(p.log(), y, weight).item()
        # What the engine asks: may the earlier one be closed, and are the two to be linked?
        found = {"closed": (p[:, 1] + p[:, 2] >= 0.9, (y == 1) | (y == 2)), "linked": (p[:, 0] < 0.5, y > 0)}
        report = [
            f"{name} finds {weight[said & true].sum() / weight[true].sum():.3f}, right {weight[said & true].sum() / weight[said].sum():.3f}"
            for name, (said, true) in found.items()
        ]
        print(f"C={c:g}: loss {loss:.4f};", "; ".join(report))
        if best is None or loss < best[0]:
            best = (loss, c)

    w = fit(z, y, weight, best[1])
    weights = w[:-1] / spread[:, None]
    out = torch.cat([weights, (w[-1] - mean @ weights)[None]]).T.contiguous()
    np.asarray(out, dtype="<f4").tofile(target)
    print(f"C={best[1]:g}, pairs per kind:", dict(zip(KINDS, y.bincount().tolist())))


if __name__ == "__main__":
    main()
