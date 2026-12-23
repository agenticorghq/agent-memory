"""The pairs of statements that `outdated.py` trains on, from `around.txt` here and `../train-slots/slots.txt`.

Needs what `../train-slots/fit.py` needs.
"""

import collections
import importlib.util
import pathlib
import random
import re

HERE = pathlib.Path(__file__).parent
SLOTS = HERE.parent / "train-slots"
spec = importlib.util.spec_from_file_location("slots", SLOTS / "fit.py")
slots = importlib.util.module_from_spec(spec)
spec.loader.exec_module(slots)

# `slots.txt` has far more pairs than `around.txt`, so only this share of its changes and of the rest is used.
CHANGES, REST = 0.3, 0.15
# How often a statement comes together with another one, as in a talk.
TOGETHER = 0.25

RELATIVES = {
    "en": ["{}'s sister", "{}'s brother", "{}'s neighbour", "{}'s boss"],
    "es": ["la hermana de {}", "el hermano de {}", "la vecina de {}"],
    "pt": ["a irmã de {}", "o irmão de {}", "a vizinha de {}"],
}


def facts(file):
    """`(language, fact, what ends it, what only touches it, other facts)` of each fact in `file`."""
    out, language = [], None
    for line in open(HERE / file, encoding="utf-8"):
        mark, _, text = line.strip().partition(" ")
        if mark == "@":
            language = text
        elif mark == "=":
            out.append((language, text, [], [], []))
        elif mark in (">", ".", "&"):
            out[-1][2 + ">.&".index(mark)].append(text)
    return out


def words(text):
    return re.findall(r"\w+", text)


def name_in(fact, told):
    """The name that a fact begins with, after an article in Portuguese: most of what is told repeats it."""
    first, second = words(fact)[:2]
    word = second if first in ("O", "A") else first
    repeated = sum(word in words(t) for t in told)
    is_name = word[0].isupper() and len(word) > 2 and word not in ("The", "Our", "Mis")
    return word if is_name and repeated * 4 >= len(told) * 3 else None


def pairs():
    """`(does the older one no longer hold, subject, what was said, the older one)`."""
    dice = random.Random(0)
    out = []
    around = facts("around.txt")
    rare = collections.Counter(w for _, fact, *_ in around for w in set(words(fact.lower())))
    subjects = slots.subjects(SLOTS / "slots.txt")
    names = [name_in(fact, ends + remarks) for _, fact, ends, remarks, _ in around]
    names += [name_in(questions[0][0], [t for q in questions for t in q if t]) for _, questions in subjects]
    languages = [f[0] for f in around] + [s[0] for s in subjects]
    known = {l: sorted({n for n, m in zip(names, languages) if n and m == l}) for l in RELATIVES}

    def ended(s, said, fact):
        """`said` ends `fact`. The same news about somebody else would not."""
        out.append((1, s, said, fact))
        name, language = names[s], languages[s]
        if name in words(said) and name in words(fact):
            other = dice.choice([n for n in known[language] if n != name])
            for other in (other, dice.choice(RELATIVES[language]).format(name)):
                article = r"(\b[OA] )?" if other.endswith(name) else ""
                older = re.sub(rf"{article}\b{name}\b", other, fact)
                out.append((0, s, said, older[0].upper() + older[1:]))

    def together(said, s):
        """Now and then with a statement about something else, before or after it."""
        others = [f for t, f in enumerate(around) if t != s and f[0] == languages[s]]
        if dice.random() < TOGETHER:
            both = [said, dice.choice(dice.choice(others)[3])]
            dice.shuffle(both)
            said = " ".join(both)
        return said

    def closest(said, s):
        """The fact about something else that shares the rarest words with `said`."""
        said = set(words(said.lower()))
        others = [f[1] for t, f in enumerate(around) if t != s and f[0] == languages[s]]
        return max(others, key=lambda f: sum(1 / rare[w] for w in said & set(words(f.lower()))))

    for s, (_, fact, ends, remarks, stay) in enumerate(around):
        for said in ends:
            ended(s, together(said, s), fact)
            out += [(0, s, together(said, s), other) for other in stay]
        out += [(0, s, together(said, s), fact) for said in remarks]
        for said in ends + remarks:
            older = dice.choice([closest(said, s), *stay])
            if dice.random() < 0.5:
                out.append((0, s, together(said, s), older))
    for s, (language, questions) in enumerate(subjects, len(around)):

        def say(text, *about):
            """One in four times together with something else about the subject, before or after it."""
            text = slots.spoken(text, language, dice)
            rest = [q[0] for q in questions if q not in about]
            if rest and dice.random() < TOGETHER:
                both = [text, slots.spoken(dice.choice(rest), language, dice)]
                dice.shuffle(both)
                text = " ".join(t if t.endswith(".") else t + "." for t in both)
            return text

        for q in questions:
            first, change, other, reworded = q
            others = [o for o in questions if o is not q]
            rest = []
            if change:
                for older in filter(None, (first, reworded)):
                    if dice.random() < CHANGES:
                        ended(s, say(change, q), older)
                # News about one thing leaves everything else about it as it was.
                rest += [(say(change, q, o), dice.choice([t for t in (o[0], o[3]) if t])) for o in others]
            # Two that disagree, or say the same, may both be right.
            rest += [(say(later, q), first) for later in (other, reworded) if later]
            if others:
                o = dice.choice(others)
                rest.append((say(first, q, o), o[0]))
            out += [(0, s, said, older) for said, older in rest if dice.random() < REST]
    return out


def unseen():
    """`(does the older one no longer hold, what was said, the older one)`, about facts that nothing trains on."""
    out = []
    for _, fact, ends, remarks, stay in facts("unseen.txt"):
        out += [(1, said, fact) for said in ends] + [(0, said, fact) for said in remarks]
        out += [(0, said, other) for said in ends for other in stay]
    return out
