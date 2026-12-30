"""The pairs of statements that `outdated.py` trains on, from `around.txt`, `again.txt`, `events.txt` and `todos.txt` here and `../train-slots/slots.txt`.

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
# How many pairs of two changes come from each question of `again.txt`. The other kinds are set against these.
AGAIN = 8
# How many pairs of two events are made of each line of `events.txt`. Those that come out twice count once.
EVENTS = 30
# How sure to be that the older one is over if both are plain: "The fee is 10 euros", "The fee is 15 euros". Mostly it is, but one of the two may
# also be wrong. The engine closes it when the verifier is sure too that they disagree, so this lies between what the two need together and alone.
MAYBE = 0.7
# How many such pairs come from each question.
PLAIN = 8
# How many remarks from small talk are set against each task and each other remark.
APART = 4
# How often a pair is also given with the names of the two who said it in front, as the engine does when they differ.
NAMED = 0.1

# What holds only for a while, in front of a sentence or at its end. What holds otherwise is not over then.
WHILE = {
    "en": ["until Friday", "until the end of the month", "this week", "for the next ten days", "just for today", "while the builders are in", "over the holidays"],
    "es": ["hasta el viernes", "hasta fin de mes", "esta semana", "durante los próximos diez días", "solo por hoy", "mientras duren las obras", "durante las fiestas"],
    "pt": ["até sexta", "até ao fim do mês", "esta semana", "nos próximos dez dias", "só por hoje", "enquanto durarem as obras", "durante as férias"],
}
ARTICLES = {"the", "our", "we", "my", "there", "el", "la", "los", "las", "nuestro", "nuestra", "mi", "hay", "o", "a", "os", "as", "há"}

RELATIVES = {
    "en": ["{}'s sister", "{}'s brother", "{}'s neighbour", "{}'s boss"],
    "es": ["la hermana de {}", "el hermano de {}", "la vecina de {}"],
    "pt": ["a irmã de {}", "o irmão de {}", "a vizinha de {}"],
}

# Two people may or may not share what "our" stands for, so nothing is learned from who said it.
OURS = r"\b(our|ours|we|us|nuestr[oa]s?|noss[oa]s?)\b"
# Somebody who speaks about themselves.
SELF = {
    "en": r"\b(I|my|me)\b",
    "es": r"\b(yo|mi|mis|me|soy|tengo|vivo|tomo|estoy)\b",
    "pt": r"\b(eu|meu|minha|meus|me|sou|tenho|vivo|bebo|estou)\b",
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


def chains(file):
    """`(language, thing, questions)` of each subject in `file`, each question `(several, values, ways to say it, remarks)`. The first
    way is how it was said at first, the others tell a change."""
    out = []
    for line in open(HERE / file, encoding="utf-8"):
        line = line.strip()
        if line.startswith("@"):
            language, *thing = line[1:].split(maxsplit=1)
            out.append((language, thing[0] if thing else None, []))
        elif line and not line.startswith("#"):
            values, *ways = [f.strip() for f in line.lstrip("+ ").split("|")]
            remarks = [w[1:].strip() for w in ways if w.startswith(".")]
            out[-1][2].append((line.startswith("+"), values.split(", "), [w for w in ways if not w.startswith(".")], remarks))
    return out


def again(subjects, dice):
    """`(does the older one no longer hold, number of the subject, what was said, the older one)` for facts that change more than once.
    Whoever tells a change ends the value before, also if that was a change itself."""
    out = []
    for s, (language, thing, questions) in enumerate(subjects):
        # Only one with the same article takes its place without breaking the sentence.
        article = lambda t: t.split()[0] if t.islower() or " " in t else ""
        others = [t for l, t, _ in subjects if thing and l == language and t and t != thing and article(t) == article(thing)]

        def tell(way, value, before=None):
            if "^" in way:
                way = way.replace("^", before or dice.choice([v for v in values if v != value]))
            text = way.replace("_", value)
            return text[0].upper() + text[1:]

        def for_a_while(text):
            when = dice.choice(WHILE[language])
            if dice.random() < 0.5:
                return f"{text.rstrip('.')} {when}."
            first, rest = text.split(maxsplit=1)
            first = first.lower() if first.lower() in ARTICLES else first
            return f"{when[0].upper()}{when[1:]}, {first} {rest}"

        def about_another(text):
            return re.sub(rf"\b{re.escape(thing)}\b", dice.choice(others), text, flags=re.IGNORECASE)

        for q in questions:
            several, values, ways, remarks = q
            for k in range(AGAIN + 2):
                before, now = dice.sample(values, 2)
                older = tell(dice.choice(ways[1:]) if k < AGAIN else ways[0], before)
                # Somebody may not have heard of the value in between.
                said = tell(dice.choice(ways[1:]), now, before if dice.random() < 0.8 else None)
                out.append((int(not several), s, said, older))
                # Said of another one. It may well have the same value: who takes over the archive may keep the clinic.
                for value in (before, now):
                    text = tell(dice.choice(ways), value)
                    other = about_another(text) if others and not several else text
                    if other != text:
                        out.append((0, s, said, other[0].upper() + other[1:]))
                if k % 2:  # Said once more, in the same words or in others.
                    out.append((0, s, tell(dice.choice(ways), before), older))
                if not several and k % 3 == 0:
                    out.append((0, s, for_a_while(tell(ways[0], now)), tell(dice.choice(ways), before)))
                rest = [o for o in questions if o is not q]
                if rest and k % 2:
                    _, values, ways_too, _ = dice.choice(rest)
                    out.append((0, s, tell(dice.choice(ways_too), dice.choice(values)), older))
                    values = q[1]
            out += [(0, s, remark, tell(dice.choice(ways[1:]), dice.choice(values))) for remark in remarks for _ in range(3)]
    return out


def habits(file):
    """The lines of `file` about what holds until it changes, as `chains` gives them."""
    out, language = [], None
    for line in open(HERE / file, encoding="utf-8"):
        mark, _, text = line.strip().partition(" ")
        if mark == "@":
            language = text.split()[0]
        elif mark == ":":
            values, *ways = [f.strip() for f in text.split("|")]
            out.append((language, None, [(False, values.split(", "), ways, [])]))
    return out


def plain(subjects, dice):
    """As `again`, for a newer statement that doesn't tell a change, only another value."""
    out = []
    for s, (_, _, questions) in enumerate(subjects):
        for several, values, ways, _ in questions:
            for k in range(PLAIN):
                before, now = dice.sample(values, 2)
                older = ways[0] if k % 2 == 0 else dice.choice([w for w in ways if "^" not in w])
                said, older = (t[0].upper() + t[1:] for t in (ways[0].replace("_", now), older.replace("_", before)))
                out.append((0 if several else MAYBE, s, said, older))
    return list(dict.fromkeys(out))


def happened(file, dice):
    """`(language, pairs)` for each line of `file`, about what happens again and again. The pairs are as those of `again`, without the number."""
    out, language = [], None
    # The event before a habit is about the same thing: a run this morning is not the usual one.
    event = None
    for line in open(HERE / file, encoding="utf-8"):
        mark, _, text = line.strip().partition(" ")
        if mark == "@":
            language = text.split()[0]
        if not mark or mark[0] in "@#":
            continue
        fields = [f.strip() for f in (text if mark == ":" else line).split("|")]
        values = fields[0].split("; " if ";" in fields[0] else ", ")
        ways = [f for f in fields[1:] if f[0] not in "=>"]
        holds, corrections = ([f[1:].strip() for f in fields[1:] if f[0] == mark] for mark in "=>")

        def tell(way, value, before=None, values=values):
            text = way.replace("^", before or dice.choice([v for v in values if v != value])).replace("_", value)
            return text[0].upper() + text[1:]

        if mark == ":":
            rows = [(e, said, older) for e, _, said, older in again([(language, None, [(False, values, ways, [])])], dice)]
            for _ in range(EVENTS // 2):
                rows.append((0, event(), tell(dice.choice(ways), dice.choice(values))))
                rows.append((0, tell(dice.choice(ways), dice.choice(values)), event()))
        else:
            event = lambda tell=tell, ways=ways, values=values: tell(dice.choice(ways), dice.choice(values))
            rows = []
            for k in range(EVENTS):
                before, now = dice.sample(values, 2)
                way = dice.choice(ways)
                rows.append((0, tell(way if k % 2 else dice.choice(ways), now), tell(way, before)))
            for _ in range(EVENTS // 4):
                rows += [(0, event(), hold) for hold in holds]
                before, now = dice.sample(values, 2)
                other = dice.choice([v for v in values if v not in (before, now)])
                for way in corrections:
                    said = tell(way, now, before)
                    rows.append((1, said, tell(dice.choice(ways), before)))
                    # It is about one of them, not about the one of another day.
                    rows.append((0, said, tell(dice.choice(ways), other)))
        out.append((language, list(dict.fromkeys(rows))))
    return out


def lists(file):
    """What stands below each "@" line of `file`: remarks, or the parts of each task."""
    read, lines = collections.defaultdict(list), None
    for line in (HERE / file).read_text().splitlines():
        line = line.strip()
        if line.startswith("@"):
            lines = read[line[1:].strip()]
        elif line and line[0] != "#":
            lines.append([[t.strip() for t in part.split(";")] for part in line.split("|")] if "|" in line else line)
    return read


def tasks(file, dice):
    """Of each language in `file` the rows `(ended, what was said, the older one)` about things to do and small talk: a task is over
    when it is done or given up, not when something near it is told, and small talk ends nothing."""
    read = lists(file)
    for language in ("en", "es", "pt"):
        rows, own, small, long = [], read[language], read[f"talk {language}"], read[f"long {language}"]
        for k, (ways, ends, near) in enumerate(own):
            rest = own[:k] + own[k + 1 :]
            rows += [(1, said, way) for said in ends for way in ways]
            rows += [(0, said, way) for said in near for way in ways]
            rows += [(0, *dice.sample(ways, 2))]
            for way in ways:
                rows += [(0, dice.choice(dice.choice(rest)[part]), way) for part in range(3)]
                rows += [(0, said, way) for said in dice.sample(small, min(APART, len(small)))]
        for older in small:
            rows += [(0, said, older) for said in dice.sample([t for t in small if t != older], min(APART, len(small) - 1))]
            rows += [(0, dice.choice(dice.choice(own)[part]), older) for part in range(3)]
        for said in long:
            rows += [(0, said, dice.choice(ways)) for ways, *_ in own]
            rows += [(0, said, older) for older in small + long if older != said and dice.random() < 0.5]
        # So that a long text is not a sign of anything: the end of a task, with a remark around it.
        for ways, ends, _ in own:
            for way in ways:
                both = [dice.choice(ends), dice.choice(long)]
                dice.shuffle(both)
                rows.append((1, " ".join(both), way))
        yield language, rows, long


def named(rows, languages, names, known, dice):
    """Some of `rows` with who said it in front. What two people say about themselves has nothing to do with each other."""
    out = []
    for ended, s, said, older in rows:
        if dice.random() >= NAMED:
            continue
        own = [bool(re.search(SELF[languages[s]], t, re.IGNORECASE)) for t in (said, older)]
        one, two = dice.sample([n for n in known[languages[s]] if n not in words(said + " " + older)], 2)
        ours = re.search(OURS, said + " " + older, re.IGNORECASE)
        if not ours and (all(own) or (names[s] and not any(own))):
            out.append((int(ended == 1 and not own[0]), s, f"{one}: {said}", f"{two}: {older}"))
    return out


def words(text):
    return re.findall(r"\w+", text)


def name_in(fact, told):
    """The name that a fact begins with, after an article in Portuguese: most of what is told repeats it."""
    first, second = words(fact)[:2]
    word = second if first in ("O", "A") else first
    repeated = sum(word in words(t) for t in told)
    is_name = word[0].isupper() and len(word) > 2 and word not in ("The", "Our", "Mis", "Mrs", "Mum", "Dad")
    return word if is_name and repeated * 4 >= len(told) * 3 else None


def pairs():
    """`(does the older one no longer hold, subject, what was said, the older one)`. The first is 1, 0 or `MAYBE`."""
    dice = random.Random(0)
    out = []
    around = facts("around.txt")
    rare = collections.Counter(w for _, fact, *_ in around for w in set(words(fact.lower())))
    subjects = slots.subjects(SLOTS / "slots.txt")
    names = [name_in(fact, ends + remarks) for _, fact, ends, remarks, _ in around]
    names += [name_in(questions[0][0], [t for q in questions for t in q if t]) for _, _, questions in subjects]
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
    for s, (language, _, questions) in enumerate(subjects, len(around)):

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
    changing = chains("again.txt")
    first = len(languages)
    languages += [c[0] for c in changing]
    names += [thing for _, thing, _ in changing]
    dice = random.Random(1)
    for ended_, s, said, older in again(changing, dice):
        said, older = (slots.spoken(t, languages[first + s], dice) for t in (said, older))
        out.append((ended_, first + s, together(said, first + s), older))
    dice = random.Random(2)
    for language, rows in happened("events.txt", dice):
        s = len(languages)
        languages.append(language)
        names.append(None)
        out += [(e, s, together(slots.spoken(said, language, dice), s), slots.spoken(older, language, dice)) for e, said, older in rows]
    out += named(out, languages, names, known, dice)
    dice = random.Random(3)
    out += [(e, first + s, slots.spoken(said, languages[first + s], dice), older) for e, s, said, older in plain(changing, dice)]
    for e, s, said, older in plain(habits("events.txt"), dice):
        out.append((e, len(languages) + s, said, older))
    dice = random.Random(4)
    for language, rows, long in tasks("todos.txt", dice):
        s = len(languages)
        plain_facts = [fact for spoken, fact, *_ in around if spoken == language]
        rows += [(0, said, older) for said in long for older in dice.sample(plain_facts, 2 * APART)]
        languages.append(language)
        for e, said, older in rows:
            out.append((e, s, slots.spoken(said, language, dice), slots.spoken(older, language, dice)))
            if e:
                out.append((e, s, together(slots.spoken(said, language, dice), s), older))
    return out


def unseen_again():
    """As `unseen`, about facts that change more than once."""
    return list(dict.fromkeys((ended, said, older) for ended, _, said, older in again(chains("again-unseen.txt"), random.Random(0))))


def unseen_plain():
    """As `unseen`, about two plain statements with different values: `MAYBE` if only one of them can hold."""
    return [(e, said, older) for e, _, said, older in plain(chains("again-unseen.txt"), random.Random(0))]


def unseen_events():
    """As `unseen`, about what happens again and again."""
    return [row for _, rows in happened("events-unseen.txt", random.Random(0)) for row in rows]


def unseen_tasks():
    """As `unseen`, about things to do, and about remarks that end nothing."""
    read = lists("todos-unseen.txt")
    own = [task for language in ("en", "es", "pt") for task in read[language]]
    out = [(ended, said, way) for ways, ends, near in own for way in ways for ended, told in ((1, ends), (0, near)) for said in told]
    older = [way for ways, *_ in own for way in ways] + read["talk en"]
    return out + [(0, said, text) for said in read["long en"] for text in older]


def unseen():
    """`(does the older one no longer hold, what was said, the older one)`, about facts that nothing trains on."""
    out = []
    for _, fact, ends, remarks, stay in facts("unseen.txt"):
        out += [(1, said, fact) for said in ends] + [(0, said, fact) for said in remarks]
        out += [(0, said, other) for said in ends for other in stay]
    return out
