"""Writes the pairs that "outdated" is fitted on: `python pairs.py /tmp/states/pairs.tsv`.

One pair per line: does the older one no longer hold (1 or 0), its subject, what was said, the older one. They come
from `around.txt` here and from `../train-slots/slots.txt`. Needs what `../train-slots/fit.py` needs.
"""

import importlib.util
import pathlib
import random
import re
import sys

HERE = pathlib.Path(__file__).parent
SLOTS = HERE.parent / "train-slots"
spec = importlib.util.spec_from_file_location("slots", SLOTS / "fit.py")
slots = importlib.util.module_from_spec(spec)
spec.loader.exec_module(slots)

RELATIVES = {
    "en": ["{}'s sister", "{}'s brother", "{}'s neighbour", "{}'s boss"],
    "es": ["la hermana de {}", "el hermano de {}", "la vecina de {}"],
    "pt": ["a irmã de {}", "o irmão de {}", "a vizinha de {}"],
}


def facts():
    """`(language, fact, what ends it, what only touches it)` of each fact in `around.txt`."""
    out, language = [], None
    for line in open(HERE / "around.txt", encoding="utf-8"):
        mark, _, text = line.strip().partition(" ")
        if mark == "@":
            language = text
        elif mark == "=":
            out.append((language, text, [], []))
        elif mark in (">", "."):
            out[-1][2 if mark == ">" else 3].append(text)
    return out


def name_in(fact, told):
    """The name that a fact begins with, after an article in Portuguese: most of what is told repeats it."""
    first, second = re.findall(r"\w+", fact)[:2]
    word = second if first in ("O", "A") else first
    repeated = sum(word in re.findall(r"\w+", t) for t in told)
    is_name = word[0].isupper() and len(word) > 2 and word not in ("The", "Our", "Mis")
    return word if is_name and repeated * 4 >= len(told) * 3 else None


def pairs():
    dice = random.Random(0)
    out = []
    around = facts()
    names = [name_in(fact, ends + remarks) for _, fact, ends, remarks in around]
    for s, ((language, fact, ends, remarks), name) in enumerate(zip(around, names)):
        out += [(1, s, said, fact) for said in ends] + [(0, s, said, fact) for said in remarks]
        # The same news about somebody else leaves the fact true.
        others = [n for n, f in zip(names, around) if n and n != name and f[0] == language]
        for said in ends if name else []:
            if name in re.findall(r"\w+", said):
                if dice.random() < 0.5:
                    older = re.sub(rf"\b{name}\b", dice.choice(others), fact)
                else:
                    older = re.sub(rf"(\b[OA] )?\b{name}\b", dice.choice(RELATIVES[language]).format(name), fact)
                out.append((0, s, said, older[0].upper() + older[1:]))
    for s, (language, questions) in enumerate(slots.subjects(SLOTS / "slots.txt"), len(around)):
        for i, (first, change, other, reworded) in enumerate(questions):
            say = lambda text: slots.spoken(text, language, dice)
            others = [q for j, q in enumerate(questions) if j != i]
            if change:
                out += [(1, s, say(change), say(older)) for older in (first, reworded) if older]
                out += [(0, s, say(change), say(dice.choice([t for t in (q[0], q[3]) if t]))) for q in dice.sample(others, 2)]
            # Two that disagree, or say the same, may both be right.
            out += [(0, s, say(later), say(first)) for later in (other, reworded) if later]
            out.append((0, s, say(first), say(dice.choice(others)[0])))
    return out


if __name__ == "__main__":
    with open(sys.argv[1], "w", encoding="utf-8") as f:
        f.writelines(f"{label}\t{subject}\t{said}\t{older}\n" for label, subject, said, older in pairs())
