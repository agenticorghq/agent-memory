"""Trains the addition of `crates/agent-memory-embed/src/relation.rs` for one verifier.

    python fit.py <verifier directory> ../../crates/agent-memory-embed/src/relation_<verifier>.bin

With `--hold 5` it leaves every fifth subject out and says how well it does on those. That run is for choosing, not for
the engine. Needs numpy, torch and transformers. The verifier itself does not change. No evaluation set of this repository
is read here.
"""

import argparse
import math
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
# Kinds of related pairs that say the same in either order.
EITHER_WAY = {1, 3}
# The thin side of the matrices of the addition, as in `relation.rs`.
RANK = 16
EPOCHS = 2
BATCH = 64
RATE = 1e-3
# Related statements are rare, so each such pair is said in this many ways, which share its weight.
WAYS = 3
# How often what is said in answer to one question is given to two different things.
OTHERS = 2


# Ordinary names. The subjects have rare ones, and a multilingual verifier takes "Omar" and "Tomasz" for much the same unless it is told.
# None of them is in the labelled memories and conversations that measure this comparison.
PEOPLE = """
Aaron Abigail Adam Adriana Agnieszka Alan Albert Alejandro Alexandra Ali Amir Andrea Andrew Angela Aniket Antonio Anya
Arthur Ayesha Barbara Boris Carlos Caroline Catarina Cecilia Charles Charlotte Christian Christine Claudia Connor
Cristina Daniel Daniela Deborah Deepa Denis Diana Dominic Edith Eduardo Edward Eleanor Elizabeth Emily Emma Enrique
Eric Eva Fabian Fatima Fernando Filip Florence Francesca Francisco Frank Gabriel George Georgia Giovanni Gloria Grace
Hans Harry Hassan Heather Helen Hossein Hugh Ian Isabel Ivan Jack Jacob James Jane Javed Jessica Joan Jorge Josef
Joseph Joshua Juan Julian Karen Karl Katarina Kevin Khalid Laura Layla Leo Liam Linda Louis Louise Lucas Luke Magda
Manuel Marco Mariam Mario Matthew Max Michael Miguel Mikael Mohamed Nadine Natalia Nathan Nicholas Nicole Noah Oscar
Patricia Paul Pedro Philip Raj Ralph Raymond Rebecca Ricardo Richard Robert Roman Ruth Ryan Sandra Sara Sarah
Sebastian Sergei Silvia Simon Stefan Stella Stephen Susan Svetlana Tamara Thomas Timothy Ursula Valentina Veronica
Vincent Walter Wei William Xavier Yusuf Zainab
""".split()


# Words of somebody who speaks of themselves. In Spanish and Portuguese the verb alone can say it, and it comes first.
ONESELF = {
    "en": re.compile(r"\b(I|[Mm]y|me|mine)\b"),
    "es": re.compile(
        r"\b([Yy]o|[Mm]is?|[Mm]e)\b|^(Vivo|Tengo|Trabajo|Prefiero|Llevo|Uso|Quiero|Estudio|Cumplo|Entro|Salgo|Como|Vendí|Voy|Soy|Estoy) "
    ),
    "pt": re.compile(
        r"\b([Ee]u|[Mm]eus?|[Mm]inhas?|[Mm]e)\b|-me\b|^(Moro|Tenho|Prefiro|Quero|Vendi|Deixei|Trabalho|Vou|Ganho|Almoço|Fui|Sou|Estou) "
    ),
}
# How somebody says what they want done, or that it no longer has to be. It holds for whoever says it.
WISHES = {
    "en": re.compile(
        r"^(Please|Never|Do not|Don't|Answer|Ask|Book|Check|Keep|Order|Put|Send|Show|Sign|Tell|Use|Write|You can|You may|No calls|Leave) "
    ),
    "es": re.compile(r"^(No borres|Avísame|Contesta|Pon|Pregúntame|Reserva|Respóndeme|Ya puedes) "),
    "pt": re.compile(r"^(Não marques|Escreve|Escreve-me|Guarda|Já podes|Paga|Pergunta-me) "),
}


# What an agent puts in front of several notes. The same words in two of them say nothing.
LABELS = {
    "en": ["Note:", "Rule:", "{n}'s wish:", "{n}'s rule:", "From {n}:", "To remember:", "Agreed with {n}:"],
    "es": ["Nota:", "Regla:", "De {n}:", "Para recordar:", "Acordado con {n}:"],
    "pt": ["Nota:", "Regra:", "De {n}:", "Para lembrar:", "Combinado com {n}:"],
}


# Who tells of an event.
SOURCES = {
    "en": ["According to the log,", "According to {n},", "The report says that", "{n}'s notes say that", "{n} wrote that", "The records show that"],
    "es": ["Según el registro,", "Según {n},", "El informe dice que", "Las notas de {n} dicen que", "{n} escribió que"],
    "pt": ["Segundo o registo,", "Segundo {n},", "O relatório diz que", "As notas de {n} dizem que", "{n} escreveu que"],
}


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

# What makes a change of the same sentence with another value.
NOW = re.compile(r"\s*\b(now|ahora|agora)\b", re.IGNORECASE)


def subjects(path):
    """`(language, thing, questions)` of each subject, each question `[first, change, other, reworded]`."""
    out = []
    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if line.startswith("@"):
            language, *thing = line[1:].split(maxsplit=1)
            out.append((language, thing[0] if thing else None, []))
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


def differing(a, b):
    """The words between what `a` and `b` begin and end with alike."""
    a, b = a.split(), b.split()
    while a and b and a[0].lower() == b[0].lower():
        a, b = a[1:], b[1:]
    while a and b and a[-1].lower() == b[-1].lower():
        a, b = a[:-1], b[:-1]
    return a, b


def without_now(change, first):
    """`change` without its "now", if it then is `first` with another value: "The key is with Ida now." Nothing says any more
    which of the two is newer. None if more differs than two words in a row."""
    plain = NOW.sub("", change or "", count=1).strip()
    if plain == (change or "").strip():
        return None
    return plain[0].upper() + plain[1:] if 0 < max(map(len, differing(plain, first))) <= 2 else None


def own_name(text, other):
    """The one word with a capital in `text` that `other` lacks, unless it is a month. None if there is none or more than one. Mostly
    it is no person but a place, a product or a weekday ("on Friday"), so `with_names` can give an odd sentence. The answer stays right."""
    names = {w for w in re.findall(r"(?<=[^.:] )[^\W\d_a-z]\w+", text) if w[1:].islower() and w not in other}
    return names.pop() if len(names) == 1 and not MONTHS.search(text) else None


def with_names(a, b, name_a, name_b, dice):
    """`a` and `b` with two ordinary names for what `own_name` found: "reports to Laura", "reports to Hugh"."""
    return [re.sub(rf"\b{old}\b", new, t) for t, old, new in zip((a, b), (name_a, name_b), dice.sample(PEOPLE, 2))]


def changed_again(first, change, changes, dice):
    """`(later, earlier)`, both of them changes: `change` after the same with another amount or name, or after it back to `first`."""
    out = []
    if value := other_amount(change, changes, dice):
        out.append((value, change))
    if name := own_name(change, first):
        out.append(with_names(change, change, name, name, dice))
    if plain := without_now(change, first):
        new, old = (" ".join(words).rstrip(".") for words in differing(plain, first))
        if new and old and change.count(new) == 1:
            out.append((change.replace(new, old), change))
    return out


def pairs(subjects):
    """`(later, earlier, kind, subject, weight)` for every two statements about one subject. One in four
    times the later one comes with a statement that answers a third question, before or after it.

    Each pair is given once, also where the order does not matter."""
    out = []
    dice = random.Random(0)
    for s, (language, _, questions) in enumerate(subjects):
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
            for value in filter(None, (other_amount(first, firsts, dice), without_now(change, first))):
                add(value, first, 3, i, i)
            if change:
                # What has changed once can change again.
                for later, earlier in changed_again(first, change, [q[1] for q in questions if q[1]], dice):
                    add(later, earlier, 2, i, i)
            for j in range(i):
                for a in filter(None, questions[i]):
                    for b in filter(None, questions[j]):
                        add(a, b, 0, i, j)
    return out


def after_a_change(subjects):
    """The first value said once more after its change contradicts the change. In the other order the change replaces it, so these
    are not turned around as other contradictions are."""
    dice = random.Random(3)
    said = [(language, s, *q[:2]) for s, (language, _, questions) in enumerate(subjects) for q in questions if q[1]]
    return [(spoken(first, l, dice), spoken(change, l, dice), 3, s, 1 / WAYS) for l, s, first, change in said for _ in range(WAYS)]


def of_oneself(text, language):
    """Whether `text` holds only for whoever says it: "I take the bus", "Vivo en Vigo", "Answer in short sentences."."""
    return bool(ONESELF[language].search(text) or WISHES[language].search(text))


def labelled(rows, subjects):
    """Some of `rows` once more, both statements with the same label in front, related as before."""
    dice = random.Random(6)
    out = []
    for later, earlier, kind, s, weight in dice.sample(rows, len(rows) // 12):
        label = dice.choice(LABELS[subjects[s][0]]).format(n=dice.choice(PEOPLE))
        out.append((f"{label} {later}", f"{label} {earlier}", kind, s, weight))
    return out


def two_speakers(subjects, unrelated):
    """As two different people told it, the way the engine puts it: "Marta: I take the bus." What each says about themselves or
    wants done is unrelated to what the other does. What they say about something else is related as without their names, so some of the
    `unrelated` rows are in too."""
    dice = random.Random(4)
    own, shared = [], []
    for s, (language, _, questions) in enumerate(subjects):
        for first, change, other, reworded in questions:
            values = [(change, 2), (other, 3), (reworded, 1), (without_now(change, first), 3)]
            values += [(other_amount(first, [q[0] for q in questions], dice), 3)]
            values = [(t, kind) for t, kind in values if t]
            if of_oneself(first, language):
                own += [(t, first, 0, s) for t, _ in [*values, (first, 0)] if of_oneself(t, language)]
            elif not any(of_oneself(t, language) for t, _ in values):
                shared += [(t, first, kind, s) for t, kind in values]
    out = []
    for later, earlier, kind, s in own * WAYS + dice.sample(shared, min(len(shared), len(own) * WAYS)):
        pair = [spoken(t, subjects[s][0], dice) for t in (later, earlier)]
        out.append((*(f"{n}: {t}" for n, t in zip(dice.sample(PEOPLE, 2), pair)), kind, s, 1))
    for later, earlier, kind, s, _ in dice.sample([r for r in unrelated if not r[2]], len(own) * WAYS):
        out.append((*(f"{n}: {t}" for n, t in zip(dice.sample(PEOPLE, 2), (later, earlier))), kind, s, 1))
    return out


def happenings(path, first):
    """What happens again and again: "I ran 3 km this morning" a day after "I ran 8 km this morning" is unrelated to it, although it
    looks like a change. Only a correction ends such an event. Two sources who name different amounts contradict each other, but one
    source tells of two events. The habits in the same file, "My usual run is 5 km", do change. `path` explains its format. Its lines
    are the subjects from number `first` on."""
    dice = random.Random(7)
    out, event, language = [], None, None
    text = path.read_text(encoding="utf-8")
    small = set(re.findall(r"\b[^\W\d_A-Z]\w*", text))
    lines = [l.strip() for l in text.splitlines() if l.strip() and not l.startswith("#")]
    for s, line in enumerate(lines, first):
        if line.startswith("@"):
            language, event = line[1:].split()[0], None
            continue
        values, *told = line.removeprefix(":").strip().split(" | ")
        values = re.split("; ?" if ";" in values else ", ", values)
        ways = [t for t in told if t[0] not in "=>"]

        def add(later, earlier, kind, weight=1):
            out.append((spoken(later, language, dice), spoken(earlier, language, dice), kind, s, weight))

        def told_by(source, text):
            word = text.split()[0].rstrip(",").lower()
            return f"{source} {text[0].lower() + text[1:] if word in small else text}"

        for new in values:
            for old in values:
                if new == old:
                    continue
                say = lambda way, value: way.replace("_", value).replace("^", old)
                if line.startswith(":"):
                    plain, *changed = ways
                    add(say(plain, new), say(plain, old), 3, 1 / WAYS)
                    for way in changed:
                        add(say(way, new), say(plain, old), 2, 1 / WAYS)
                        add(say(way, new), say(dice.choice(changed), old), 2, 1 / WAYS)
                    if event:
                        add(event(), say(plain, old), 0)
                        add(say(dice.choice(ways), new), event(), 0)
                    continue
                for way in ways:
                    add(say(way, new), say(way, old), 0)
                    add(say(way, new), say(dice.choice(ways), old), 0)
                    one, two = (source.format(n=dice.choice(PEOPLE)) for source in dice.sample(SOURCES[language], 2))
                    add(told_by(one, say(way, new)), told_by(one, say(way, old)), 0, 1 / WAYS)
                    if all(re.match(r"\W?\d|vers", v) for v in (new, old)):
                        add(told_by(one, say(way, new)), told_by(two, say(way, old)), 3)
                    if event:
                        add(told_by(one, say(way, new)), told_by(two, event()), 0, 1 / WAYS)
                for correction in (t[1:].strip() for t in told if t[0] == ">"):
                    add(say(correction, new), say(dice.choice(ways), old), 2, 1 / WAYS)
                    add(say(correction, new), say(dice.choice(ways), dice.choice([v for v in values if v not in (new, old)])), 0)
        if not line.startswith(":"):
            event = lambda ways=ways, values=values: dice.choice(ways).replace("_", dice.choice(values))
            for always in (t[1:].strip() for t in told if t[0] == "="):
                for _ in values:
                    add(event(), always, 0)
                    add(always, event(), 0)
    return out


def two_things(thing, things, dice, person=False):
    """What to call two different things, one of them maybe `thing` itself: "Marlin" and "Heron", "room 5" and "room 8", "the login
    service" and "the search page", or "the login service A" and "the login service B". With `person` two ordinary names, whatever
    `thing` is."""
    if person:
        return dice.sample(PEOPLE, 2)
    number = re.search(r"\d+", thing)
    if number:
        pair = thing, thing[: number.start()] + str(int(number[0]) + dice.choice([1, 2, 3, 10])) + thing[number.end() :]
    elif thing[0].isupper() or dice.random() < 0.5:
        pair = thing, dice.choice([t for t in things if t != thing and t[0].isupper() == thing[0].isupper()])
    else:
        pair = [f"{thing} {mark}" for mark in dice.choice(["AB", "12", "23"])]
    return dice.sample(pair, 2)


def other_things(subjects):
    """What is said about one thing is unrelated to the same about another, however alike the two sound."""
    out = []
    dice = random.Random(1)
    for s, (language, thing, questions) in enumerate(subjects):
        if not thing:
            continue
        things = [t for l, t, _ in subjects if l == language and t]
        named = re.compile(rf"\b{re.escape(thing)}\b", re.IGNORECASE)

        firsts = [q[0] for q in questions]

        def add(a, b, one, two, kind, weight):
            out.append((spoken(named.sub(one, a), language, dice), spoken(named.sub(two, b), language, dice), kind, s, weight))

        for question in questions:
            said = [t for t in question if t and named.search(t)]
            first, change, *_ = question
            # What changed for one is still true of the other: "Omar left the mobile team", "Amara is on the mobile team".
            values = [(change, first)] * WAYS if change else []
            values += [(v, first) for v in (other_amount(first, firsts, dice), without_now(change, first)) if v]
            values += changed_again(first, change, [q[1] for q in questions if q[1]], dice) if change else []
            values = [v for v in values if all(map(named.search, v))]
            for k in range(OTHERS if said else 0):
                two = lambda: two_things(thing, things, dice, thing[0].isupper() and k % 2)
                add(dice.choice(said), dice.choice(said), *two(), 0, 1)
                # The same sentence with another value replaces or contradicts the first one only if it is about the same thing.
                for value in values:
                    add(*value, *two(), 0, 1)
            # The mark or the name itself says nothing: about one and the same thing it is as before.
            if question[0] in said:
                one = two_things(thing, things, dice, thing[0].isupper())[0]
                for text, kind in zip([*question[1:], without_now(change, first)], (2, 3, 1, 3)):
                    if text and named.search(text):
                        add(text, first, one, one, kind, 1 / WAYS)
                        # Nor does another name mean another subject: one person can have a new boss.
                        names = own_name(text, first), own_name(first, text)
                        if kind > 1 and all(names):
                            add(*with_names(text, first, *names, dice), one, one, kind, 1)
    return out


def alike(subjects):
    """Each statement with one about another thing that has many of its words, the rare ones above all."""
    dice = random.Random(2)
    said = [(s, t) for s, (*_, questions) in enumerate(subjects) for q in questions for t in q if t]
    words = [set(re.findall(r"\w+", t.lower())) for _, t in said]
    known = {w: k for k, w in enumerate(sorted(set().union(*words)))}
    x = torch.zeros(len(said), len(known))
    for row, own in zip(x, words):
        row[[known[w] for w in own]] = 1
    x = F.normalize(x * (len(said) / x.sum(0)).log(), dim=1)
    out = []
    for i, near in enumerate((x @ x.T).topk(20).indices.tolist()):
        s, text = said[i]
        language, thing, _ = subjects[s]
        # Two subjects without a name, or with the same one, may be about the same thing.
        others = [j for j in near if subjects[said[j][0]][0] == language and subjects[said[j][0]][1] != thing]
        if others:
            pair = dice.sample([text, said[dice.choice(others[:4])][1]], 2)
            out.append((*(spoken(t, language, dice) for t in pair), 0, s, 1))
    return out


class Added(torch.nn.Module):
    """A layer of the verifier with the product of two thin matrices added to its weights."""

    def __init__(self, layer):
        super().__init__()
        self.layer = layer
        self.a = torch.nn.Parameter(torch.randn(layer.in_features, RANK) / math.sqrt(layer.in_features))
        self.b = torch.nn.Parameter(torch.zeros(RANK, layer.out_features))

    def forward(self, x):
        return self.layer(x) + x @ self.a @ self.b


class Comparison(torch.nn.Module):
    """The verifier with an addition, and how to read what its last layers leave."""

    def __init__(self, folder):
        super().__init__()
        self.tokenizer = AutoTokenizer.from_pretrained(folder)
        self.verifier = load(folder).requires_grad_(False)
        # In the order in which the engine reads them.
        self.added = torch.nn.ModuleList()
        for layer in self.verifier.base_model.encoder.layer:
            own = layer.attention.self
            places = [(own, n) for n in ("query", "key", "value")]
            for at, name in [*places, *((m, "dense") for m in (layer.attention.output, layer.intermediate, layer.output))]:
                self.added.append(Added(getattr(at, name)))
                setattr(at, name, self.added[-1])
        self.hidden = self.verifier.config.hidden_size
        # Added to the vector of every word that the other text has too. Without it the verifier may take one name for another.
        self.shared = torch.nn.Parameter(torch.zeros(self.hidden))
        self.read_out = torch.nn.Linear(3 * self.hidden, len(KINDS))
        torch.nn.init.zeros_(self.read_out.weight)

    def tokens(self, rows):
        """Of `(later, earlier)`, in that order alone, and which of them both texts have."""
        options = {"truncation": True, "max_length": 160, "return_token_type_ids": self.verifier.config.type_vocab_size > 1}
        out = []
        for later, earlier, *_ in rows:
            one = self.tokenizer(later, earlier, **options)
            of, ids = one.sequence_ids(0), one["input_ids"]
            both = {i for i, k in zip(ids, of) if k == 0} & {i for i, k in zip(ids, of) if k == 1}
            out.append({**one, "shared": [float(k is not None and i in both) for i, k in zip(ids, of)]})
        return out

    def forward(self, tokens):
        x = self.tokenizer.pad([{k: v for k, v in t.items() if k != "shared"} for t in tokens], return_tensors="pt")
        shared = torch.nn.utils.rnn.pad_sequence([torch.tensor(t["shared"]) for t in tokens], batch_first=True)
        words = self.verifier.base_model.embeddings.word_embeddings(x.pop("input_ids")) + shared[..., None] * self.shared
        layers = self.verifier.base_model(inputs_embeds=words, **x, output_hidden_states=True).hidden_states
        mask = x["attention_mask"][..., None].float()
        mean = lambda h: (h * mask).sum(1) / mask.sum(1)
        # The first token of the last layer, and the means of what the last two layers read.
        states = torch.stack([layers[-1][:, 0], mean(layers[-2]), mean(layers[-3])], 1).float()
        return self.read_out(F.layer_norm(states, (self.hidden,)).flatten(1)).float()

    def odds(self, rows):
        tokens, out = self.tokens(rows), torch.zeros(len(rows), len(KINDS))
        order = sorted(range(len(rows)), key=lambda i: len(tokens[i]["input_ids"]))
        self.eval()
        with torch.inference_mode():
            for k in range(0, len(order), 128):
                batch = order[k : k + 128]
                out[batch] = self([tokens[i] for i in batch]).softmax(1)
        return out

    def write(self, target):
        """As `relation.rs` reads it: BF16, what shared words get, the thin matrices, then the weights and the bias of each kind."""
        own = torch.cat([self.read_out.weight, self.read_out.bias[:, None]], 1)
        values = [self.shared, *(m for added in self.added for m in (added.a, added.b)), own]
        values = torch.cat([v.detach().flatten() for v in values]).to(torch.bfloat16)
        values.view(torch.int16).numpy().astype("<i2").tofile(target)


def loss_of(log_odds, y, weight):
    return (F.nll_loss(log_odds, y, reduction="none") * weight).sum() / weight.sum()


def batches(lengths, dice):
    """Everything once, in batches of about the same length."""
    order = list(range(len(lengths)))
    dice.shuffle(order)
    out = []
    for k in range(0, len(order), 50 * BATCH):
        part = sorted(order[k : k + 50 * BATCH], key=lambda i: lengths[i])
        out += [part[j : j + BATCH] for j in range(0, len(part) - BATCH + 1, BATCH)]
    dice.shuffle(out)
    return out


def train(comparison, rows, seed):
    dice = random.Random(seed)
    tokens = comparison.tokens(rows)
    y, weight = torch.tensor([r[2] for r in rows]), torch.tensor([r[4] for r in rows])
    trained = [p for p in comparison.parameters() if p.requires_grad]
    optimizer = torch.optim.AdamW(trained, RATE, weight_decay=0.01)
    order = [b for _ in range(EPOCHS) for b in batches([len(t["input_ids"]) for t in tokens], dice)]
    slower = lambda s: min((s + 1) / (0.06 * len(order) + 1), max(0.02, (1 + math.cos(math.pi * s / len(order))) / 2))
    schedule = torch.optim.lr_scheduler.LambdaLR(optimizer, slower)
    comparison.train()
    for step, batch in enumerate(order, 1):
        with torch.autocast("cpu", torch.bfloat16):
            out = comparison([tokens[i] for i in batch])
        loss = loss_of(out.float().log_softmax(1), y[batch], weight[batch])
        optimizer.zero_grad()
        loss.backward()
        torch.nn.utils.clip_grad_norm_(trained, 1.0)
        optimizer.step()
        schedule.step()
        if step % 100 == 0:
            print(f"{step} of {len(order)}: loss {loss.item():.3f}", flush=True)


def report(p, rows):
    y, weight = torch.tensor([r[2] for r in rows]), torch.tensor([r[4] for r in rows])
    # What the engine asks: may the earlier one be closed, and are the two to be linked?
    found = {"closed": (p[:, 1] + p[:, 2] >= 0.9, (y == 1) | (y == 2)), "linked": (p[:, 0] < 0.5, y > 0)}
    print(f"loss {loss_of(p.log(), y, weight):.4f}")
    for name, (said, true) in found.items():
        right = weight[said & true].sum()
        print(f"{name}: finds {right / weight[true].sum():.3f}, right {right / weight[said].sum():.3f}")


# `tests/relation.rs` asks the engine about these.
EXAMPLES = [
    ("Oskar works from the Lyon office now.", "Oskar works from the Nantes office."),
    ("The heating contract costs 90 euros a month.", "The heating contract costs 140 euros a month."),
    ("Leche no le sienta bien a Oskar.", "Oskar no tolera la leche."),
    ("The parcel locker is behind the garage.", "The parcel locker code is 8074."),
]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("verifier")
    parser.add_argument("target")
    parser.add_argument("--hold", type=int, help="leave every n-th subject out and report on those")
    parser.add_argument("--seed", type=int, default=0)
    args = parser.parse_args()
    torch.manual_seed(args.seed)
    torch.set_flush_denormal(True)

    told = subjects(pathlib.Path(__file__).with_name("slots.txt"))
    apart = other_things(told)
    rows, again = pairs(told) + apart + alike(told), after_a_change(told)
    rows += two_speakers(told, apart) + labelled(rows, told)
    rows += happenings(pathlib.Path(__file__).parent.parent / "train-keeper" / "events.txt", len(told))
    held = [r for r in rows + again if args.hold and r[3] % args.hold == 0]
    rows = [r for r in rows if not args.hold or r[3] % args.hold]
    rows += [(r[1], r[0], *r[2:]) for r in rows if r[2] in EITHER_WAY]
    rows += [r for r in again if not args.hold or r[3] % args.hold]
    print("pairs per kind:", dict(zip(KINDS, torch.tensor([r[2] for r in rows]).bincount().tolist())))
    comparison = Comparison(args.verifier)
    train(comparison, rows, args.seed)
    comparison.write(args.target)
    if held:
        report(comparison.odds(held), held)
    print("same, replaces, conflicts of the examples in tests/relation.rs:")
    for p in comparison.odds(EXAMPLES)[:, 1:].tolist():
        print([round(v, 4) for v in p])


if __name__ == "__main__":
    main()
