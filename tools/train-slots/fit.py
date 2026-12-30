"""Trains the addition of `crates/agent-memory-embed/src/relation.rs` for one verifier.

    python fit.py <verifier directory> ../../crates/agent-memory-embed/src/relation_<verifier>.bin

With `--hold 5` it leaves every fifth subject out and says how well it does on those. That run is for choosing, not for
the engine. Needs numpy, torch and transformers. The verifier itself does not change. No evaluation set of this repository
is read here.
"""

import argparse
import itertools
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
# How many characters make a rule a long one.
LONG = 80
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


# What an agent puts in front of several notes. The same words in two of them say nothing.
LABELS = {
    "en": ["Note:", "Rule:", "{n}'s wish:", "{n}'s rule:", "From {n}:", "To remember:", "Agreed with {n}:", "{n}:"],
    "es": ["Nota:", "Regla:", "De {n}:", "Para recordar:", "Acordado con {n}:", "{n}:"],
    "pt": ["Nota:", "Regra:", "De {n}:", "Para lembrar:", "Combinado com {n}:", "{n}:"],
}


# Who tells of an event.
SOURCES = {
    "en": ["According to the log,", "According to {n},", "The report says that", "{n}'s notes say that", "{n} wrote that", "The records show that"],
    "es": ["Según el registro,", "Según {n},", "El informe dice que", "Las notas de {n} dicen que", "{n} escribió que"],
    "pt": ["Segundo o registo,", "Segundo {n},", "O relatório diz que", "As notas de {n} dizem que", "{n} escreveu que"],
}


# How a new rule is told: `{v}` is the rule.
NEW_RULES = {
    "en": [
        "{v}", "As of today: {v}", "Change of plan: {v}", "{v} That is new.",
        "{n} has wanted it like this since {d}: {v}",
    ],
    "es": ["{v}", "Desde hoy: {v}", "Cambio de planes: {v}"],
    "pt": ["{v}", "A partir de hoje: {v}", "Mudança de planos: {v}"],
}
# The same, and it says that it replaces an older one.
REPLACES = {
    "en": ["{v} Forget what I told you about it.", "{v} This overrides the old rule.", "{v} It comes in place of our earlier arrangement.",
           "{v} The old way is over."],
    "es": ["{v} Olvida lo que te dije.", "{v} La regla anterior ya no vale."],
    "pt": ["{v} Esquece o que eu disse.", "{v} A regra anterior já não vale."],
}
# The same, and it names the rule that it replaces: `{x}` is "answering the press ourselves".
NAMED = {
    "en": ["{v} This replaces {x}.", "{v} This replaces the earlier rule about {x}.", "{v} It takes the place of {x}.", "Instead of {x}: {v}",
           "{v} So no more {x}.", "{v} That puts an end to {x}."],
    "es": ["{v} Esto reemplaza lo de {x}.", "En lugar de {x}: {v}", "{v} Se acabó lo de {x}."],
    "pt": ["{v} Isto toma o lugar de {x}.", "Em vez de {x}: {v}", "{v} Acabou-se isso de {x}."],
}
# Since when a rule holds.
SINCE = {"en": ["Since {d}: {v}", "As of {d}: {v}"], "es": ["Desde el lunes: {v}"], "pt": ["Desde segunda-feira: {v}"]}
# What may stand behind a rule and says nothing about whether it replaces another one.
BEHIND = {
    "en": ["We talked about it at lunch.", "It saves us time. Tell {n} if something is unclear.", "This matters to {n}."],
    "es": ["Así ahorramos tiempo.", "Lo hablamos en la comida."],
    "pt": ["Assim poupamos tempo.", "Falámos disso ao almoço."],
}
# A rule that holds in one project, and says nothing about another one.
WITHIN = {"en": "In the {x} project this holds: {v}", "es": "En el proyecto {x} vale esto: {v}", "pt": "No projeto {x} vale isto: {v}"}
PROJECTS = "Amaryllis Bluebell Clover Dahlia Edelweiss Foxglove".split()
PROJECT = re.compile(r"\b(project|proyecto|projeto)\b", re.IGNORECASE)
DAYS = ["3 March", "17 June", "last Tuesday"]


# Tasks that one person has: `(how it is said, how it is said of the next one)`. `{q}` is who had it before.
TASKS = {
    "en": [
        ("{p} supervises {x}.", ["{p} supervises {x} now.", "{p} is supervising {x} these days.", "{p} got {x} from {q}.",
                                 "{x} is supervised by {p} now."]),
        ("{p} coordinates {x}.", ["{p} coordinates {x} now.", "{p} is the new coordinator of {x}.", "{q} handed {x} over to {p}."]),
        ("{p} is the one who keeps {x} in order.", ["{p} is the one who keeps {x} in order now.", "{p} keeps {x} in order since May."]),
        ("{p} is responsible for {x}.", ["{p} is responsible for {x} now.", "{p} is responsible for {x} as of May.",
                                        "{p} has taken {x} over from {q}."]),
        ("{p} is in charge of {x}.", ["{p} is in charge of {x} from now on.", "{p} is in charge of {x} since Friday.",
                                       "{p} replaced {q}, who was in charge of {x}."]),
        ("{p} organizes {x}.", ["{p} organizes {x} from now on.", "{p} is organizing {x} now, not {q}.", "{p} is the new organizer of {x}."]),
        ("{p} is the auditor of {x}.", ["{p} is the auditor of {x} now.", "{p} is the auditor of {x} since May."]),
        ("{p} is the patron of {x}.", ["{p} is the patron of {x} now.", "{p} is the new patron of {x}, not {q}."]),
        ("Questions about {x} go to {p}.", ["Questions about {x} go to {p} now.", "Questions about {x} go to {p} from now on, not to {q}."]),
    ],
    "es": [
        ("{p} lleva {x}.", ["{p} lleva ahora {x}.", "{p} ha asumido {x}.", "Desde mayo lleva {x} {p}, y no {q}."]),
        ("{p} es el contacto para {x}.", ["{p} es ahora el contacto para {x}.", "{p} es el nuevo contacto para {x}."]),
        ("{p} es responsable de {x}.", ["{p} es ahora responsable de {x}.", "{p} es responsable de {x} desde el viernes."]),
    ],
    "pt": [
        ("{p} trata de {x}.", ["{p} trata agora de {x}.", "{p} assumiu {x}.", "Desde maio é {p} que trata de {x}, e não {q}."]),
        ("{p} é o contacto para {x}.", ["{p} é agora o contacto para {x}.", "{p} é o novo contacto para {x}."]),
        ("{p} é responsável por {x}.", ["{p} é agora responsável por {x}.", "{p} é responsável por {x} desde sexta-feira."]),
    ],
}
# What several people do at the same time.
SHARED = {
    "en": ["{p} works on {x}.", "{p} works on {x} now.", "{p} helps with {x} since May.",
           "{p} has started to help with {x}.", "{p} likes {x}.", "{p} asked about {x}.",
           "{p} can explain {x} now.", "{p} has access to {x} now.", "{p} has learned a lot about {x}."],
    "es": ["{p} trabaja en {x}.", "{p} trabaja ahora en {x}.", "{p} ayuda con {x} desde mayo."],
    "pt": ["{p} trabalha em {x}.", "{p} trabalha agora em {x}.", "{p} ajuda com {x} desde maio."],
}
# What somebody has one of, although it looks like a task: the next one ends it.
EMPLOYERS = {
    "en": "the library;the post office;the sawmill;the hospital;the garden centre;the town hall;a travel agency;an insurance company;"
    "the ferry company;Brightwater;Nordhaus".split(";"),
    "es": "la biblioteca;la panadería;el ayuntamiento;Brightwater;Nordhaus".split(";"),
    "pt": "a biblioteca;a padaria;a câmara municipal;Brightwater;Nordhaus".split(";"),
}
TOWNS = "Kiel;Husum;Cork;Ghent;Tampere;Split;Gdansk;Bruges".split(";")
CARS = "an old jeep;a grey pickup;a small Toyota;a diesel estate;a camper van".split(";")
STUDIES = "botany;nursing;economics;music;archaeology;design".split(";")
ONLY_ONE = {
    "en": [
        ("{p} works at {x}.", ["{p} works at {x} now.", "{p} has a job at {x} now.", "{p} works at {x} since May."], EMPLOYERS),
        ("{p} works for {x}.", ["{p} works for {x} now.", "{p} works for {x} since May.", "{p} works for {x} these days."], EMPLOYERS),
        ("{p} is a cook for {x}.", ["{p} is a cook for {x} now.", "{p} cooks for {x} now."], EMPLOYERS),
        ("{p} drives {x} to work.", ["{p} drives {x} to work now.", "{p} drives {x} to work these days."], CARS),
        ("{p} studies {x}.", ["{p} studies {x} now.", "{p} has switched to {x}."], STUDIES),
        ("{p} is employed by {x}.", ["{p} is employed by {x} now.", "{p} is with {x} now."], EMPLOYERS),
        ("{p} works in the {x} warehouse.", ["{p} works in the {x} warehouse now.", "{p} works in the {x} warehouse these days."], TOWNS),
        ("{p} commutes to {x}.", ["{p} commutes to {x} now.", "{p} commutes to {x} since Monday."], TOWNS),
        ("{p} is a goalkeeper for {x}.", ["{p} is a goalkeeper for {x} now.", "{p} keeps goal for {x} these days."], TOWNS),
        ("{p} eats at the {x} café on workdays.", ["{p} eats at the {x} café on workdays now."], TOWNS),
    ],
    "es": [
        ("{p} trabaja para {x}.", ["{p} trabaja ahora para {x}.", "{p} trabaja para {x} desde mayo."], EMPLOYERS),
        ("{p} trabaja en el almacén de {x}.", ["{p} trabaja ahora en el almacén de {x}."], TOWNS),
    ],
    "pt": [
        ("{p} trabalha para {x}.", ["{p} trabalha agora para {x}.", "{p} trabalha para {x} desde maio."], EMPLOYERS),
        ("{p} trabalha no armazém de {x}.", ["{p} trabalha agora no armazém de {x}."], TOWNS),
    ],
}
# What somebody can have several of: a new one ends none, also with a "now". Only its own end does.
MANY = {
    "en": [
        ("{p} is fluent in {x}.", ["{p} is fluent in {x} now.", "{p} has become fluent in {x} too."], "{p} has forgotten all {x}.",
         "Welsh;Finnish;Arabic;Turkish;Dutch".split(";")),
        ("{p} can drive {x}.", ["{p} can drive {x} now.", "{p} has learned to drive {x}."], "{p} can't drive {x} any more.",
         "a tractor;a forklift;the van;a crane;the minibus".split(";")),
        ("{p} collects {x}.", ["{p} collects {x} now.", "{p} has started to collect {x}."], "{p} stopped collecting {x}.",
         "matchboxes;old keys;beer mats;buttons;teapots".split(";")),
        ("{p} is certified for {x}.", ["{p} is certified for {x} now.", "{p} got certified for {x} in May."], "{p} is no longer certified for {x}.",
         "first aid;welding;scaffolding;food safety;Clover".split(";")),
        ("{p} pays for {x}.", ["{p} pays for {x} now.", "{p} also pays for {x} now."], "{p} no longer pays for {x}.",
         "the phone plan;the music service;the newspaper;the gym;the cloud storage".split(";")),
        ("{p} buys vegetables from {x}.", ["{p} buys vegetables from {x} now.", "{p} buys vegetables from {x} too."],
         "{p} buys no vegetables from {x} any more.", "the farm in Kiel;the market;the neighbours;the monastery".split(";")),
        ("{p} can't stand {x}.", ["{p} can't stand {x} now.", "{p} can't stand {x} either."], "{p} doesn't mind {x} any more.",
         "celery;loud music;wasps;fog;crowds".split(";")),
        ("{p} belongs to {x}.", ["{p} belongs to {x} now.", "{p} has joined {x}."], "{p} has left {x}.",
         "the rowing club;the fire brigade;the reading circle;the union".split(";")),
        ("{p} has a key to {x}.", ["{p} has a key to {x} now.", "{p} got a key to {x} on Friday."], "{p} gave back the key to {x}.",
         "the archive;the boathouse;the workshop;the roof".split(";")),
        ("{p} may use {x}.", ["{p} may use {x} now.", "{p} may use {x} as of May."], "{p} may not use {x} any more.",
         "the laser cutter;the guest flat;the company bike;the dark room".split(";")),
        ("{p} understands {x}.", ["{p} understands {x} now.", "{p} understands {x} by now."], "{p} no longer understands {x}.",
         "the tax rules;the new tariff;the old code;the timetable".split(";")),
        ("{p} receives {x}.", ["{p} receives {x} now.", "{p} receives {x} since Monday."], "{p} no longer receives {x}.",
         "the board minutes;the alarm messages;the price list;the press review".split(";")),
        # Roles that several people have, next to "the auditor of" in `TASKS`.
        ("{p} is an auditor of {x}.", ["{p} is an auditor of {x} now.", "{p} is an auditor of {x} since May."], "{p} is no longer an auditor of {x}.",
         "the bank;the co-op;the foundation;the harbour;Clover".split(";")),
        ("{p} is a patron of {x}.", ["{p} is a patron of {x} now.", "{p} has become a patron of {x}."], "{p} is no longer a patron of {x}.",
         "the zoo;the orchestra;the school;the gallery;the lifeboat".split(";")),
        ("{p} is one of the caretakers of {x}.", ["{p} is one of the caretakers of {x} now.", "{p} is one of the caretakers of {x} as of May."],
         "{p} is not a caretaker of {x} any more.", "the chapel;the sports hall;the campsite;the castle".split(";")),
        ("{p} is one of the contacts for {x}.", ["{p} is one of the contacts for {x} now.", "{p} is now one of the contacts for {x}."],
         "{p} is no longer a contact for {x}.", "the press;the suppliers;new members;Foxglove".split(";")),
        ("{p} is a translator at {x}.", ["{p} is a translator at {x} now.", "{p} is a translator at {x} too."], "{p} is no longer a translator at {x}.",
         "the court;the embassy;the congress;Nordhaus".split(";")),
        ("{p} is a signatory of {x}.", ["{p} is a signatory of {x} now.", "{p} is also a signatory of {x}."], "{p} is no longer a signatory of {x}.",
         "the charter;the bank account;the open letter;the lease".split(";")),
        # What a thing has or does several of.
        ("{p} accepts {x}.", ["{p} accepts {x} now.", "{p} accepts {x} too."], "{p} no longer accepts {x}.",
         "cash;cheques;vouchers;foreign coins;bank cards".split(";"), "The canteen;The car park;The campsite;The ticket machine".split(";")),
        ("{p} exports to {x}.", ["{p} exports to {x} now.", "{p} can export to {x} since May."], "{p} can't export to {x} any more.",
         "CSV;Excel;PDF;the calendar;JSON".split(";"), "The planner;The survey tool;The ledger;Bluebell".split(";")),
        ("{p} delivers to {x}.", ["{p} delivers to {x} now.", "{p} delivers to {x} as of May."], "{p} no longer delivers to {x}.",
         "Husum;the islands;Cork;the old town;Ghent".split(";"), "The bakery;The pharmacy;The brewery;Brightwater".split(";")),
        ("{p} is available in {x}.", ["{p} is available in {x} now.", "{p} is now also available in {x}."], "{p} is not available in {x} any more.",
         "Welsh;Finnish;Turkish;Dutch;Arabic".split(";"), "The audio guide;The form;The brochure;Clover".split(";")),
        ("{p} checks {x}.", ["{p} checks {x} now.", "{p} checks {x} since version 4."], "{p} no longer checks {x}.",
         "the spelling;the links;the file names;the licences;the image sizes".split(";"), "The bot;The nightly job;The hook;Foxglove".split(";")),
        ("{p} serves {x}.", ["{p} serves {x} now.", "{p} serves {x} these days."], "{p} serves no {x} any more.",
         "pancakes;fish soup;dumplings;salads;waffles".split(";"), "The cafe;The inn;The snack bar;The canteen".split(";")),
    ],
    "es": [
        ("{p} es uno de los contactos para {x}.", ["{p} es ahora uno de los contactos para {x}."], "{p} ya no es contacto para {x}.",
         "la prensa;Clover;las familias;Nordhaus".split(";")),
        ("{p} es miembro de {x}.", ["{p} es ahora miembro de {x}.", "{p} es miembro de {x} desde mayo."], "{p} ya no es miembro de {x}.",
         "la junta;Amaryllis;la orquesta;la comisión".split(";")),
        ("{p} acepta {x}.", ["{p} acepta ahora {x}.", "{p} también acepta {x}."], "{p} ya no acepta {x}.",
         "cheques;vales;tarjetas;monedas".split(";"), "La cantina;El aparcamiento;El camping".split(";")),
        ("{p} exporta a {x}.", ["{p} exporta ahora a {x}.", "{p} exporta a {x} desde mayo."], "{p} ya no exporta a {x}.",
         "CSV;Excel;PDF;JSON".split(";"), "La agenda;La encuesta;Bluebell".split(";")),
        ("{p} es socio de {x}.", ["{p} es ahora socio de {x}.", "{p} también es socio de {x}."], "{p} ya no es socio de {x}.",
         "la biblioteca;el club de vela;la cooperativa".split(";")),
        ("{p} sabe conducir {x}.", ["{p} ya sabe conducir {x}.", "Ahora {p} sabe conducir {x}."], "{p} ya no sabe conducir {x}.",
         "un tractor;la furgoneta;una grúa;el autobús".split(";")),
        ("{p} colecciona {x}.", ["{p} colecciona ahora {x}."], "{p} ya no colecciona {x}.", "llaves;botones;cajas de cerillas;teteras".split(";")),
    ],
    "pt": [
        ("{p} é um dos contactos para {x}.", ["{p} é agora um dos contactos para {x}."], "{p} já não é contacto para {x}.",
         "a imprensa;Clover;as famílias;Nordhaus".split(";")),
        ("{p} é membro de {x}.", ["{p} é agora membro de {x}.", "{p} é membro de {x} desde maio."], "{p} já não é membro de {x}.",
         "a direção;Amaryllis;a orquestra;a comissão".split(";")),
        ("{p} aceita {x}.", ["{p} aceita agora {x}.", "{p} também aceita {x}."], "{p} já não aceita {x}.",
         "cheques;vales;cartões;moedas".split(";"), "A cantina;O estacionamento;O parque de campismo".split(";")),
        ("{p} exporta para {x}.", ["{p} exporta agora para {x}.", "{p} exporta para {x} desde maio."], "{p} já não exporta para {x}.",
         "CSV;Excel;PDF;JSON".split(";"), "A agenda;O inquérito;Bluebell".split(";")),
        ("{p} é sócio de {x}.", ["{p} é agora sócio de {x}.", "{p} também é sócio de {x}."], "{p} já não é sócio de {x}.",
         "Clover;Amaryllis;Brightwater".split(";")),
        ("{p} sabe conduzir {x}.", ["{p} já sabe conduzir {x}.", "Agora {p} sabe conduzir {x}."], "{p} já não sabe conduzir {x}.",
         "um trator;a carrinha;uma grua;o autocarro".split(";")),
        ("{p} coleciona {x}.", ["{p} coleciona agora {x}."], "{p} já não coleciona {x}.", "chaves;botões;caixas de fósforos;bules".split(";")),
    ],
}
# What else is known about somebody. It has nothing to do with their tasks.
ABOUT = {
    "en": ["{p} was born on 9 July.", "{p} lives on Mill Lane.", "{p} has three sisters.", "{p} has a parrot called Biscuit.",
           "{p} sleeps badly at full moon.",
           "{p} drives an old van.",
           "The number of {p} is 555 0142.", "{p} works from Oslo.", "{p} is away in the last week of March."],
    "es": ["{p} nació el 9 de julio.", "{p} vive en la calle del Molino.", "{p} tiene un loro."],
    "pt": ["{p} nasceu a 9 de julho.", "{p} mora na Rua do Moinho.", "{p} tem um papagaio."],
}
THINGS = {
    "en": "the archive;the summer party;the import job;the phone line;the welcome pack;the price tool;"
    "Amaryllis;Bluebell;Clover;the canteen;the photo wall;the map service;the visitor list;the parking plan;Foxglove;the job page".split(";"),
    "es": "el archivo;la fiesta de verano;la cantina;Amaryllis;Clover;la lista de visitas".split(";"),
    "pt": "o arquivo;a festa de verão;a cantina;Amaryllis;Clover;a lista de visitas".split(";"),
}
CONTRACTIONS = {
    "en": [],
    "es": [("de el", "del")],
    "pt": [("de o", "do"), ("de a", "da"), ("em o", "no"), ("em a", "na"), ("por o", "pelo"), ("por a", "pela")],
}


# What says something else as soon as two names in it change places, in two wordings each. Swapped, the two can't both be true (3), both can (0),
# or the later one replaces the earlier one, since it is what somebody wants done (2). The names are people, or the words after the second bar.
SWAPPED = {
    "en": """
3 | {a} is taller than {b}. | {b} is not as tall as {a}.
3 | {a} is the boss of {b}. | {b} has {a} as a boss.
3 | {a} lives one floor above {b}. | One floor above {b} lives {a}.
0 | {a} won the final against {b}. | In the final {a} won against {b}.
3 | {a} joined the firm two years before {b}. | Two years before {b}, {a} joined the firm.
3 | {a} is the uncle of {b}. | {b} has {a} as an uncle.
3 | {a} earns 200 euros more than {b}. | Compared with {b}, {a} earns 200 euros more.
3 | {a} took the job over from {b} in spring. | In spring {a} took the job over from {b}.
3 | {a} sits to the left of {b} in the choir. | In the choir {a} sits to the left of {b}.
0 | {a} waters the plants of {b}. | The plants of {b} are watered by {a}.
0 | {a} visited {b} in May. | In May {a} paid {b} a visit.
0 | {a} has a key to the flat of {b}. | To the flat of {b}, {a} has a key.
0 | {a} recommended a dentist to {b}. | It was {a} who recommended a dentist to {b}.
0 | {a} told {b} about the concert. | About the concert, {a} told {b}.
0 | {a} reads the drafts of {b}. | The drafts of {b} are read by {a}.
0 | {a} drives {b} to the station on Fridays. | On Fridays {a} drives {b} to the station.
0 | {a} gave {b} a scarf for the birthday. | For the birthday {a} gave {b} a scarf.
0 | {a} asks {b} when the printer jams. | When the printer jams, {a} asks {b}.
0 | {a} trusts {b}. | {b} is trusted by {a}.
3 | The {a} bin is for paper and the {b} bin for glass. | Paper goes into the {a} bin and glass into the {b} one. | red blue green yellow
3 | The {a} opens at eight and the {b} at ten. | At eight the {a} opens, at ten the {b}. | library pool museum bakery
3 | {a} is the test server and {b} the live one. | The live server is {b}, and {a} is the test one. | Merle Tern Heron Wren
3 | The bus stops at the {a} before it stops at the {b}. | Before the {b} the bus stops at the {a}. | harbor school market church
3 | The {a} costs 12 euros and the {b} costs 30. | For the {b} we pay 30 euros, for the {a} 12. | lamp kettle blanket clock
3 | The {a} of the boat is white and the {b} is black. | White is the {a} of the boat, black the {b}. | mast hull deck cabin
0 | {a} sends its reports to {b}. | {b} gets the reports of {a}. | Merle Tern Heron Wren
3 | The {a} talk is in the morning and the {b} talk after lunch. | In the morning there is the {a} talk, after lunch the {b} one. | music garden history travel
2 | Sort by {a} first and by {b} second. | First sort by {a}, then by {b}. | name date size price
2 | Put the {a} on the top shelf and the {b} on the bottom one. | The {a} go on the top shelf, the {b} on the bottom one. | plates jars books towels
2 | Write titles in {a} and names in {b}. | Titles are written in {a}, names in {b}. | bold italics capitals gray
2 | Call the {a} before you call the {b}. | Before you call the {b}, call the {a}. | office workshop clinic school
2 | Use {a} for invoices and {b} for letters. | For invoices use {a}, for letters {b}. | Merle Tern Heron Wren
2 | Move the old photos from {a} to {b}. | From {a} the old photos move to {b}. | Merle Tern Heron Wren
2 | Ask {a} about money and {b} about rooms. | About money ask {a}, about rooms {b}.
2 | Seat {a} at the window and {b} at the door. | At the window sits {a}, at the door {b}.
""",
    "es": """
3 | {a} corre más rápido que {b}. | {b} no corre tan rápido como {a}.
3 | {a} vive un piso encima de {b}. | Un piso encima de {b} vive {a}.
0 | {a} ganó la final contra {b}. | En la final {a} ganó contra {b}.
3 | {a} entró en la empresa antes que {b}. | Antes que {b} entró {a} en la empresa.
0 | {a} riega las plantas de {b}. | Las plantas de {b} las riega {a}.
0 | {a} visitó a {b} en mayo. | En mayo {a} visitó a {b}.
0 | {a} lleva a {b} a la estación. | A la estación {a} lleva a {b}.
0 | {a} tiene la llave del piso de {b}. | La llave del piso de {b} la tiene {a}.
3 | El cubo {a} es para papel y el cubo {b} para vidrio. | El papel va al cubo {a} y el vidrio al {b}. | rojo azul verde amarillo
3 | {a} abre a las ocho y {b} a las diez. | A las ocho abre {a}, a las diez {b}. | la biblioteca;el museo;la piscina;el mercado
0 | {a} manda sus informes a {b}. | {b} recibe los informes de {a}. | Merle Tern Heron Wren
3 | {a} cuesta 12 euros y {b} cuesta 30. | Por {b} pagamos 30 euros, por {a} 12. | la manta;el reloj;la tetera;el espejo
2 | Ordena primero por {a} y luego por {b}. | Primero por {a}, luego por {b}: así se ordena. | nombre fecha precio tamaño
2 | Pregunta a {a} por el dinero y a {b} por las salas. | Por el dinero pregunta a {a}, por las salas a {b}.
2 | Usa {a} para las facturas y {b} para las cartas. | Para las facturas usa {a}, para las cartas {b}. | Merle Tern Heron Wren
2 | Llama antes a {a} que a {b}. | Antes que a {b}, llama a {a}. | la oficina;la clínica;la escuela;la cocina
""",
    "pt": """
3 | {a} corre mais depressa do que {b}. | {b} não corre tão depressa como {a}.
3 | {a} mora um andar acima de {b}. | Um andar acima de {b} mora {a}.
0 | {a} ganhou a final contra {b}. | Na final {a} ganhou contra {b}.
3 | {a} entrou na empresa antes de {b}. | Antes de {b} entrou {a} na empresa.
0 | {a} rega as plantas de {b}. | As plantas de {b} são regadas por {a}.
0 | {a} visitou {b} em maio. | Em maio {a} visitou {b}.
0 | {a} leva {b} à estação. | À estação {a} leva {b}.
0 | {a} tem a chave da casa de {b}. | A chave da casa de {b} está com {a}.
3 | O balde {a} é para papel e o balde {b} para vidro. | O papel vai para o balde {a} e o vidro para o {b}. | vermelho azul verde amarelo
3 | {a} abre às oito e {b} às dez. | Às oito abre {a}, às dez {b}. | a biblioteca;o museu;a piscina;o mercado
0 | {a} envia os relatórios a {b}. | {b} recebe os relatórios de {a}. | Merle Tern Heron Wren
3 | {a} custa 12 euros e {b} custa 30. | Por {b} pagamos 30 euros, por {a} 12. | a manta;o relógio;a chaleira;o espelho
2 | Ordena primeiro por {a} e depois por {b}. | Primeiro por {a}, depois por {b}: é assim que se ordena. | nome data preço tamanho
2 | Pergunta a {a} sobre o dinheiro e a {b} sobre as salas. | Sobre o dinheiro pergunta a {a}, sobre as salas a {b}.
2 | Usa {a} para as faturas e {b} para as cartas. | Para as faturas usa {a}, para as cartas {b}. | Merle Tern Heron Wren
2 | Põe {a} à esquerda e {b} à direita. | À esquerda põe {a}, à direita {b}. | a mesa;o sofá;a estante;o candeeiro
""",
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
NOW = re.compile(r"\s*\b(from now on|desde ahora|a partir de ahora|a partir de agora|now|ahora|agora)\b", re.IGNORECASE)


class Wish(str):
    """What somebody wants done."""


class Reported(Wish):
    """What the text itself says that somebody wants ("The captain wants no cash on board."), so two people can tell it."""


def subjects(path):
    """`(language, thing, questions)` of each subject, each question `[first, change, other, reworded]`. The first of a line with `!`
    is a `Wish`, with `!!` a `Reported` one."""
    out = []
    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if line.startswith("@"):
            language, *thing = line[1:].split(maxsplit=1)
            out.append((language, thing[0] if thing else None, []))
        elif line and not line.startswith("#"):
            fields = [None if f.strip() == "-" else f.strip() for f in line.lstrip("!").split("|")]
            assert len(fields) == 4, line
            if line.startswith("!"):
                fields[0] = (Reported if line.startswith("!!") else Wish)(fields[0])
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

    Each pair is given once, also where the order does not matter. Only two wishes that exclude each other are given in both orders."""
    out = []
    dice = random.Random(0)
    for s, (language, _, questions) in enumerate(subjects):
        firsts = [q[0] for q in questions]

        def add(a, b, kind, i, j):
            # Of two wishes that exclude each other the later one counts, whatever it says.
            last_counts = kind == 3 and isinstance(questions[i][0], Wish)
            kind = 2 if last_counts else kind
            others = [q[0] for k, q in enumerate(questions) if k not in (i, j)]
            ways = WAYS if kind else 1
            for _ in range(ways):
                later, earlier = spoken(a, language, dice), spoken(b, language, dice)
                if last_counts:
                    out.append((earlier, later, kind, s, 1 / ways))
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
    are not turned around as other contradictions are. Of two wishes the later one counts, whichever it is."""
    dice = random.Random(3)
    said = [(language, s, *q[:2]) for s, (language, _, questions) in enumerate(subjects) for q in questions if q[1]]
    return [
        (spoken(first, l, dice), spoken(change, l, dice), 2 if isinstance(first, Wish) else 3, s, 1 / WAYS)
        for l, s, first, change in said
        for _ in range(WAYS)
    ]


def of_oneself(text, language):
    """Whether whoever says `text` speaks of themselves: "I take the bus", "Vivo en Vigo"."""
    return bool(ONESELF[language].search(text))


def label(language, name, dice):
    return dice.choice(LABELS[language]).format(n=name)


def labelled(rows, subjects):
    """Some of `rows` once more, with a label in front, related as before: the same for both, another one for each, or one alone. If
    both name somebody, it is the same person."""
    dice = random.Random(6)
    out = []
    for later, earlier, kind, s, weight in dice.sample(rows, len(rows) // 8):
        name = dice.choice(PEOPLE)
        one, two = (label(subjects[s][0], name, dice) for _ in range(2))
        one, two = dice.choice([(one, one), (one, one), (one, two), (one, ""), ("", two)])
        out.append((f"{one} {later}".strip(), f"{two} {earlier}".strip(), kind, s, weight))
    return out


def new_rules(subjects):
    """A new rule replaces the old one about the same thing, however it is told and whatever stands in front of the two. It does not
    replace another rule, also if it says that it replaces one, nor what somebody else wants or what holds in another project.
    What the text itself says that somebody wants (`Reported`) is one thing for everybody who tells it."""
    dice = random.Random(8)
    out, every = [], {language: [] for language in NEW_RULES}
    for s, (language, _, questions) in enumerate(subjects):
        every[language] += [(s, t) for q in questions if isinstance(q[0], Wish) for t in q if t]
    for s, (language, _, questions) in enumerate(subjects):

        def told(text, ways, name, project=None, labels=True):
            if project:
                text = WITHIN[language].format(x=project, v=text)
            if dice.random() < 0.25:
                text = f"{text} {dice.choice(BEHIND[language]).format(n=name)}"
            text = dice.choice(ways).format(v=text, d=dice.choice(DAYS), n=name)
            return f"{label(language, name, dice)} {text}" if labels and dice.random() < 0.5 else text

        def add(new, old, kind, times):
            for name in dice.sample(PEOPLE, times):
                elsewhere = dice.random() < 0.2 and not PROJECT.search(new + old)
                one, two = dice.sample(PROJECTS, 2) if elsewhere else (None, None)
                # Of the rules that say they replace one, more are about something else.
                loud = REPLACES[language] if kind == 0 and dice.random() < 0.5 else ways
                out.append((told(new, loud, name, one), told(old, ways, name, one), kind, s, 1))
                if one:
                    out.append((told(new, ways, name, one), told(old, ways, name, two), 0, s, 1))

        wishes = [q for q in questions if isinstance(q[0], Wish)]
        ways = NEW_RULES[language] + REPLACES[language]
        named = [w for w in LABELS[language] if "{n}" in w]
        for first, change, other, reworded in wishes:
            for new, old in ((change, first), (first, change), (change, reworded), (other, first), (change, other)):
                if new and old:
                    # A long rule has few words of the one that it replaces, and so needs more of them.
                    add(new, old, 2, WAYS if min(len(new), len(old)) < LONG else 3 * WAYS)
            if reworded:
                add(reworded, first, 1, 1)
            near = [t for q in wishes if q[0] != first for t in q if t]
            far = [t for i, t in every[language] if i != s]
            for text in filter(None, (first, change)):
                # And as many more of the long rules that hold beside it.
                beside = dice.sample(near, min(WAYS, len(near))) if len(text) < LONG else dice.choices(near, k=3 * WAYS) if near else []
                for old in beside + dice.sample(far, 10):
                    add(text, old, 0, 1)
            if change:
                # The way the engine puts it if one named person wants both.
                for new, old in ((change, first), (first, change)) if not isinstance(first, Reported) else ():
                    one = dice.choice(PEOPLE)
                    out.append((f"{one}: {new}", f"{one}: {old}", 2, s, 1))
                # Two people want something each, but what the captain wants is the same thing for both.
                apart = 2 if isinstance(first, Reported) else 0
                for _ in range(WAYS):
                    said = [(*dice.sample([change, first], 2), apart)]
                    if apart:
                        # Two people can also tell of two different wishes.
                        said.append((dice.choice([change, first]), dice.choice(near if near and dice.random() < 0.6 else far), 0))
                    for new, old, kind in said:
                        one, two = dice.sample(PEOPLE, 2)
                        out.append((f"{dice.choice(named).format(n=one)} {new}", f"{dice.choice(named).format(n=two)} {old}", kind, s, 1))
                        pair = f"{one}: {told(new, ways, one, labels=False)}", f"{two}: {told(old, ways, two, labels=False)}"
                        out.append((*pair, kind, s, 1))
                        # The way the engine puts it, once more for each order: the words of a change alone must not decide.
                        out.append((f"{one}: {new}", f"{two}: {old}", kind, s, 1))
                        out.append((f"{one}: {old}", f"{two}: {new}", kind, s, 1))
    return out


def two_in_one(subjects):
    """A note with two rules of which one changes stays, and is marked: closing it would lose the other rule. In the other order the
    note replaces the old rule, so these are not turned around as other contradictions are."""
    dice = random.Random(10)
    every = {language: [] for language in NEW_RULES}
    for s, (language, _, questions) in enumerate(subjects):
        every[language] += [(s, q[0]) for q in questions if isinstance(q[0], Wish)]

    def note(*rules):
        rules = [t if t.endswith((".", "!", "?")) else t + "." for t in rules]
        dice.shuffle(rules)
        return " ".join(rules)

    out = []
    for s, (language, _, questions) in enumerate(subjects):
        wishes = [q for q in questions if isinstance(q[0], Wish)]
        for first, change, *_ in wishes:
            if not change:
                continue
            near = [q[0] for q in wishes if q[0] != first]
            for rule in dice.sample(near, min(1, len(near))) + [dice.choice([t for i, t in every[language] if i != s])]:
                new = dice.choice(NEW_RULES[language]).format(v=change, d=dice.choice(DAYS), n=dice.choice(PEOPLE))
                out.append((dice.choice([change, new]), note(first, rule), 3, s, 1))
                out.append((note(change, rule), first, 2, s, 0.5))
    return out


def handed_over(subject):
    """A task that goes to another person is a change. That one person has two tasks, or that two people do what several can do, is not,
    and it changes nothing else about the two. But where somebody works changes, and ends no task.
    What somebody can have several of ends with its own end only. Each way to say it counts as a subject, from `subject` on."""
    number = itertools.count(subject)
    dice = random.Random(9)
    out = []

    def say(text, language, p, q, x):
        text = text.format(p=p, q=q, x=x)
        for apart, joined in CONTRACTIONS[language]:
            text = text.replace(f" {apart} ", f" {joined} ")
        return text[0].upper() + text[1:]

    for language in ONLY_ONE:
        for old, news, values in ONLY_ONE[language]:
            s = next(number)
            for _ in range(20 if language == "en" else 10):
                places = values[language] if values is EMPLOYERS else values
                (a, b), (x, y), new = dice.sample(PEOPLE, 2), dice.sample(places, 2), dice.choice(news)
                before, after = say(old, language, a, b, x), say(new, language, a, b, y)
                out.append((after, before, 2, s, 1))
                out.append((say(old, language, a, b, y), before, 3, s, 0.5))
                out.append((say(dice.choice(news), language, a, b, x), after, 2, s, 0.5))
                out.append((say(new, language, b, a, y), before, 0, s, 0.5))
                out.append((say(new, language, b, a, x), before, 0, s, 0.5))
                task = say(dice.choice(SHARED[language]), language, a, b, dice.choice(THINGS[language]))
                out.append((*dice.choice([(after, task), (task, before)]), 0, s, 0.5))
    for language in MANY:
        for old, news, over, values, *things in MANY[language]:
            s = next(number)
            who = things[0] if things else PEOPLE
            for _ in range(16 if language == "en" else 10):
                (a, b), (x, y) = dice.sample(who, 2), dice.sample(values, 2)
                before, after, end = say(old, language, a, b, x), say(dice.choice(news), language, a, b, y), say(over, language, a, b, x)
                out.append((after, before, 0, s, 1))
                out.append((say(dice.choice(news), language, a, b, x), after, 0, s, 0.5))
                out.append((say(old, language, a, b, y), before, 0, s, 0.5))
                # Two people or things can do or have the same.
                out.append((say(dice.choice(news), language, b, a, x), before, 0, s, 1))
                out.append((say(old, language, b, a, x), before, 0, s, 0.5))
                out.append((end, before, 2, s, 1))
                out.append((end, after, 0, s, 0.5))
    for language in TASKS:
        for old, news in TASKS[language]:
            s = next(number)
            for _ in range(20 if language == "en" else 10):
                (a, b), (x, y) = dice.sample(PEOPLE, 2), dice.sample(THINGS[language], 2)
                before = say(old, language, a, b, x)
                for new in dice.sample(news, 2):
                    out.append((say(new, language, b, a, x), before, 2, s, 1))
                    # And back again.
                    out.append((say(dice.choice(news), language, a, b, x), say(new, language, b, a, x), 2, s, 0.5))
                    out.append((say(new, language, a, b, y), before, 0, s, 1))
                    out.append((say(new, language, b, a, y), before, 0, s, 0.5))
                for person in (a, b):
                    task, fact = say(dice.choice(news), language, b, a, x), say(dice.choice(ABOUT[language]), language, person, "", "")
                    out.append((task, fact, 0, s, 1))
                also = dice.choice(SHARED[language])
                out.append((say(old, language, a, b, y), before, 0, s, 1))
                out.append((say(also, language, b, a, x), before, 0, s, 1))
                out.append((say(also, language, b, a, x), say(dice.choice(SHARED[language]), language, a, b, x), 0, s, 1))
    return out


def two_speakers(subjects, unrelated):
    """As two different people told it, the way the engine puts it: "Marta: I take the bus." What each says about themselves or
    wants done is unrelated to what the other does. What they say about something else is related as without their names, so some of the
    `unrelated` rows are in too."""
    dice = random.Random(4)
    own, shared = [], []
    for s, (language, _, questions) in enumerate(subjects):
        for first, change, other, reworded in questions:
            reported, wish = isinstance(first, Reported), isinstance(first, Wish)
            against = 2 if reported else 3
            values = [(change, 2), (other, against), (reworded, 1), (first, 1), (without_now(change, first), against)]
            values += [(other_amount(first, [q[0] for q in questions], dice), against)]
            values = [(t, kind) for t, kind in values if t]
            if not reported and (wish or of_oneself(first, language)):
                own += [(t, first, 0, s) for t, _ in values if wish or of_oneself(t, language)]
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
                    a, b = dice.sample(PEOPLE, 2)
                    out.append((f"{a}: {say(way, new)}", f"{b}: {say(way, old)}", 0, s, 1 / WAYS))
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
                against = 2 if isinstance(first, Wish) else 3
                for text, kind in zip([*question[1:], without_now(change, first)], (2, against, 1, against)):
                    if text and named.search(text):
                        add(text, first, one, one, kind, 1 / WAYS)
                        # Nor does another name mean another subject: one person can have a new boss.
                        names = own_name(text, first), own_name(first, text)
                        if kind > 1 and all(names):
                            add(*with_names(text, first, *names, dice), one, one, kind, 1)
    return out


def repeated(subjects):
    """What is said twice is the same again, word for word or with another beginning."""
    dice = random.Random(11)
    out = []
    for s, (language, _, questions) in enumerate(subjects):
        for q in questions:
            text = dice.choice([t for t in q if t])
            out.append((text, text, 1, s, 0.5) if dice.random() < 0.4 else (spoken(text, language, dice), spoken(text, language, dice), 1, s, 0.5))
    return out


def named(path, subject):
    """A rule that names the older one that it replaces ends that one, and not the note about the same work beside it. Nor does it end a
    rule if what it names is another one. Each line of the file counts as a subject, from `subject` on."""
    dice = random.Random(14)
    lines, language = [], None
    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if line.startswith("@"):
            language = line[1:].strip()
        elif line and not line.startswith("#"):
            lines.append((language, *(part.strip() for part in line.split("|"))))
    out = []
    for s, (language, old, new, what, stays) in enumerate(lines, subject):

        def told(text, replaced=None):
            if replaced:
                text = dice.choice(NAMED[language]).format(v=text, x=replaced)
            if dice.random() < 0.4:
                text = dice.choice(SINCE[language]).format(v=text, d=dice.choice(DAYS))
            if not replaced and dice.random() < 0.2:
                text = f"{text} {dice.choice(BEHIND[language]).format(n=dice.choice(PEOPLE))}"
            return f"{label(language, dice.choice(PEOPLE), dice)} {text}" if dice.random() < 0.3 else text

        others = [row for row in lines if row[0] == language and row[1] != old]
        for _ in range(12):
            _, _, other, another, _ = dice.choice(others)
            out += [(told(new, what), told(old), 2, s, 1), (told(new, what), told(old), 2, s, 1), (told(new), told(old), 2, s, 1)]
            out += [(told(new, what), told(stays), 0, s, 1), (told(new), told(stays), 0, s, 1), (told(stays, another), told(old), 0, s, 1)]
            out += [(told(other, another), told(old), 0, s, 1), (told(old), told(stays), 0, s, 1)]
    return out


def conditional(path, subject):
    """A rule for one case ends no rule for another case ("When Tilda writes …", "When Marek writes …"), and an exception doesn't end the
    usual rule. For the same case the later rule counts. Each line of the file counts as a subject, from `subject` on."""
    dice = random.Random(13)
    out, language, s = [], None, subject

    def told(case, rule, loud=False):
        text = f"{case}, {rule}." if case and dice.random() < 0.6 else f"{rule} {case}." if case else f"{rule}."
        ways = REPLACES[language] if loud else NEW_RULES[language]
        way = dice.choice(ways) if loud or dice.random() < 0.5 else "{v}"
        text = way.format(v=text[0].upper() + text[1:], d=dice.choice(DAYS), n=dice.choice(PEOPLE))
        return spoken(text, language, dice)

    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if line.startswith("@"):
            language = line[1:].strip()
        elif line and not line.startswith("#"):
            case, first, change, other, second, usual = (part.strip() for part in line.split("|"))
            for _ in range(6):
                apart = [((other, second), (case, first)), ((case, first), (other, second)), ((other, second), (case, change)),
                         ((case, change), (other, second)), ((other, first), (case, first))]
                out += [(told(*new, loud=dice.random() < 0.1), told(*old), 0, s, 1) for new, old in apart]
                if usual != "-":
                    out += [(told(*new, loud=dice.random() < 0.1), told(None, usual), 0, s, 1) for new in ((case, first), (other, second), (case, change))]
                for new, old in ((change, first), (first, change)):
                    out += [(told(case, new, loud=dice.random() < 0.4), told(case, old), 2, s, 1) for _ in range(2)]
                out.append((told(case, first), told(case, first), 1, s, 1))
            s += 1
    return out


def swapped(subject):
    """The same words can say something else: "Ada is taller than Boris", "Boris is taller than Ada". Without these pairs the ones of `repeated`
    teach that the same words are the same statement, whatever their order. Each line counts as a subject, from `subject` on."""
    dice = random.Random(12)
    out = []
    for language, lines in SWAPPED.items():
        for s, line in enumerate(lines.strip().split("\n"), subject):
            kind, *forms = (part.strip() for part in line.split("|"))
            kind, forms, names = int(kind), forms[:2], forms[2:]
            names = re.split("; *" if ";" in names[0] else " ", names[0]) if names else PEOPLE

            def say(form, a, b):
                text = form.format(a=a, b=b)
                for apart, joined in CONTRACTIONS[language] + [("a el", "al")] * (language == "es"):
                    text = text.replace(f" {apart} ", f" {joined} ")
                return spoken(text[0].upper() + text[1:], language, dice)

            for _ in range(16 if language == "en" else 12):
                a, b = dice.sample(names, 2)
                one, other = dice.sample(forms, 2)
                out.append((say(one, a, b), say(other, a, b), 1, s, 1))
                out.append((say(one, b, a), say(one, a, b), kind, s, 1))
                out.append((say(one, b, a), say(other, a, b), kind, s, 1))
        subject = s + 1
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

    here = pathlib.Path(__file__).parent
    told = subjects(here / "slots.txt")
    apart = other_things(told)
    rows, again = pairs(told) + apart + alike(told) + repeated(told), after_a_change(told) + two_in_one(told)
    rows += two_speakers(told, apart) + labelled(rows, told) + new_rules(told) + handed_over(len(told) + 1000) + swapped(len(told) + 2000)
    rows += conditional(here / "conditions.txt", len(told) + 3000) + named(here / "replaced.txt", len(told) + 4000)
    rows += happenings(here.parent / "train-keeper" / "events.txt", len(told))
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
