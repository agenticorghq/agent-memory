#!/usr/bin/env python3
"""Train a Laya-style 5-class Non-Autoregressive System-1 Memory Decision Encoder
(22M MiniLM-L6-H384 teacher + KL-distilled 4.4M BERT-Tiny L2-H128 student).

Classes:
  0 = absent        (passage does not answer query / missing attribute / wrong entity/scope/day;
                     or two memories are orthogonal, scoped alternatives, multi-hop peers, or reversed)
  1 = supports      (passage directly answers query, supplies a required multi-hop/temporal
                     endpoint, or entails the hypothesis)
  2 = contradicts   (two memories assert incompatible concurrent claims — symmetric conflict)
  3 = context_only  (related background discussion, not a grounded direct answer)
  4 = supersedes    (directional: left/newer memory explicitly updates or replaces right/older
                     memory on the same entity+slot -> triggers bi-temporal valid_to invalidation)

Zero-leakage guarantee: uses ONLY public HF datasets (rajpurkar/squad_v2, nyu-mll/multi_nli)
plus programmatic synthetic memory-relation examples from strictly disjoint vocabulary pools
(Pool A for train, Pool B for out-of-distribution supersedes/conflict evaluation). Never reads
any benchmark or persona fixture files.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import math
import os
import random
import re
import time
from pathlib import Path
from typing import List, Tuple

import numpy as np
import torch
import torch.nn as nn
from datasets import load_dataset
from safetensors.torch import save_file
from sklearn.metrics import classification_report, confusion_matrix
from torch.utils.data import DataLoader, Dataset
from transformers import AutoConfig, AutoModelForSequenceClassification, AutoTokenizer, get_cosine_schedule_with_warmup

LABELS = ["absent", "supports", "contradicts", "context_only", "supersedes"]
LABEL2ID = {k: i for i, k in enumerate(LABELS)}
ID2LABEL = {i: k for i, k in enumerate(LABELS)}

SENT_SPLIT = re.compile(r"(?<=[.!?])\s+")


def best_overlap_sentence(question: str, context: str) -> str:
    sents = [s.strip() for s in SENT_SPLIT.split(context.strip()) if len(s.strip()) >= 15]
    if not sents:
        return context.strip()[:300]
    q_words = set(re.findall(r"[a-z0-9]{3,}", question.lower()))
    best = max(sents, key=lambda s: len(q_words & set(re.findall(r"[a-z0-9]{3,}", s.lower()))))
    return best[:360]


def answer_sentence(context: str, answer_start: int) -> str:
    # Extract the sentence containing answer_start (plus adjacent sentence if tiny).
    pos = 0
    sents = []
    for part in SENT_SPLIT.split(context):
        end = pos + len(part)
        sents.append((pos, end, part.strip()))
        pos = end + 1
    for i, (s, e, text) in enumerate(sents):
        if s <= answer_start <= e + 2:
            if len(text) < 40 and i + 1 < len(sents):
                return f"{text} {sents[i + 1][2]}"[:360]
            return text[:360]
    return context[max(0, answer_start - 120) : answer_start + 240].strip()


def wrong_paragraph_sentence(context: str, answer_start: int, rng: random.Random) -> str | None:
    """Picks a different sentence from the SAME Wikipedia paragraph that does NOT contain answer_start
    — natural human-written same-entity / same-topic wrong-slot QA hard negatives."""
    pos = 0
    others = []
    for part in SENT_SPLIT.split(context):
        end = pos + len(part)
        s = part.strip()
        if len(s) >= 25 and not (pos <= answer_start <= end + 2):
            others.append(s[:360])
        pos = end + 1
    return rng.choice(others) if others else None


def load_public_pairs(
    rng: random.Random,
    squad_n: int = 12000,
    mnli_n: int = 15000,
    squad_para_neg_n: int = 0,
    squad_neg_n: int | None = None,
) -> List[Tuple[str, str, int]]:
    pairs: List[Tuple[str, str, int]] = []
    unans_n = squad_n if squad_neg_n is None else squad_neg_n

    print("Loading rajpurkar/squad_v2 ...", flush=True)
    sq = load_dataset("rajpurkar/squad_v2", split="train")
    pos_sq, neg_sq, para_neg_sq = [], [], []
    for row in sq:
        q = row["question"].strip()
        ctx = row["context"].strip()
        ans = row["answers"]["text"]
        starts = row["answers"]["answer_start"]
        if ans and starts:
            if len(pos_sq) < squad_n * 2:
                sent = answer_sentence(ctx, starts[0])
                if len(sent) >= 15:
                    pos_sq.append((q, sent, 1))
                    if squad_para_neg_n > 0 and len(para_neg_sq) < squad_para_neg_n * 2:
                        other = wrong_paragraph_sentence(ctx, starts[0], rng)
                        if other and other != sent and not any(a.lower() in other.lower() for a in ans if len(a) >= 3):
                            para_neg_sq.append((q, other, 0))
        else:
            if len(neg_sq) < unans_n * 2:
                sent = best_overlap_sentence(q, ctx)
                if len(sent) >= 15:
                    neg_sq.append((q, sent, 0))
    rng.shuffle(pos_sq)
    rng.shuffle(neg_sq)
    rng.shuffle(para_neg_sq)
    pairs.extend(pos_sq[:squad_n])
    pairs.extend(neg_sq[:unans_n])
    if squad_para_neg_n > 0:
        pairs.extend(para_neg_sq[:squad_para_neg_n])
    print(
        f"  squad_v2: +{min(len(pos_sq), squad_n)} supports, +{min(len(neg_sq), unans_n)} absent, "
        f"+{min(len(para_neg_sq), squad_para_neg_n)} same-para-wrong-sent absent",
        flush=True,
    )

    print("Loading nyu-mll/multi_nli ...", flush=True)
    mnli = load_dataset("nyu-mll/multi_nli", split="train")
    ent, con, neu = [], [], []
    per = mnli_n // 3
    for row in mnli:
        lbl = row["label"]
        p, h = row["premise"].strip()[:360], row["hypothesis"].strip()[:240]
        if len(p) < 12 or len(h) < 12:
            continue
        if lbl == 0 and len(ent) < per * 2:
            ent.append((h, p, 1))  # hypothesis supported by premise
        elif lbl == 2 and len(con) < per * 2:
            con.append((p, h, 2))  # premise contradicts hypothesis
        elif lbl == 1 and len(neu) < per * 2:
            neu.append((p, h, 0))  # neutral -> absent / non-contradictory
    rng.shuffle(ent)
    rng.shuffle(con)
    rng.shuffle(neu)
    pairs.extend(ent[:per])
    pairs.extend(con[:per])
    pairs.extend(neu[:per])
    print(f"  multi_nli: +{min(len(ent), per)} supports, +{min(len(con), per)} contradicts, +{min(len(neu), per)} absent", flush=True)
    return pairs


def generate_synthetic_memory_pairs(rng: random.Random, n_total: int = 12000) -> List[Tuple[str, str, int]]:
    """Disjoint-vocabulary synthetic generator teaching memory-specific patterns."""
    names = [
        "Clara Reyes", "Devon Brooks", "Priya Nair", "Mateo Silva", "Tessa Lind", "Noah Adler",
        "Hannah Cho", "Owen Mercer", "Elena Kovac", "Samir Patel", "Gwen Foster", "Leo Brandt",
        "Nora Quinn", "Victor Hale", "Maya Lin", "Caleb Shaw", "Iris Novak", "Julian Park",
        "Freya Holm", "Dante Cruz", "Amina Yusuf", "Soren Dahl", "Keiko Sato", "Rohan Bose",
    ]
    cities = [
        "Boston", "Denver", "Portland", "Austin", "Ghent", "Lyon", "Graz", "Odense",
        "Verona", "Cork", "Brest", "Faro", "Basel", "Utrecht", "Oulu", "Krakow",
    ]
    containers = [
        "the red steel toolbox under the workbench",
        "the cedar drawer beside the window",
        "the blue enamel canister on the top shelf",
        "the stitched canvas pouch hanging on the left hook",
        "the glass jar next to the soldering station",
        "the grey accordion binder on the reception desk",
        "the oak chest behind the pantry door",
        "the brass tray beside the drying rack",
    ]
    items = [
        "spare brass washers", "ceramic fuses", "linen thread spools", "steel calipers",
        "rubber gaskets", "glass pipettes", "copper nozzles", "replacement blades",
        "cotton filters", "carbon brushes", "oak dowels", "measuring tapes",
        "quartz timers", "silicone seals", "steel needles", "backup cables",
    ]
    store_verbs = ["keeps", "stores", "stows", "tucks", "parks", "hangs", "places", "files", "leaves", "puts away"]
    activities = [
        ("sanded the maple frame", "sanding the maple frame", "frame sanding"),
        ("sealed the copper pipe", "sealing the copper pipe", "copper pipe sealing"),
        ("calibrated the pressure gauge", "calibrating the pressure gauge", "gauge calibration"),
        ("bolted the steel bracket", "bolting the steel bracket", "bracket bolting"),
        ("threaded the loom harness", "threading the loom harness", "harness threading"),
        ("tuned the brass valves", "tuning the brass valves", "valve tuning"),
        ("wired the control panel", "wiring the control panel", "control panel wiring"),
        ("glazed the ceramic bowls", "glazing the ceramic bowls", "bowl glazing"),
        ("stitched the canvas cover", "stitching the canvas cover", "cover stitching"),
        ("checked the anchor bolts", "checking the anchor bolts", "anchor bolt check"),
        ("tested the backup relay", "testing the backup relay", "relay test"),
        ("varnished the cedar oars", "varnishing the cedar oars", "oar varnishing"),
    ]
    desks = [
        "the North Repair Bench", "the Intake Triage Desk", "the Optical Bench",
        "the Audio Archive Desk", "the Calibration Bay", "the Tool Crib",
    ]
    tasks = [
        "proofread the quarterly report",
        "translate the meeting minutes into French",
        "bring empty glass jars for the dye workshop",
        "record the station announcements in Mandarin",
        "sew cloth covers for the seed trays",
        "label the sample bottles before Friday",
        "pack the spare chargers for the field trip",
        "sketch the wiring diagram for the pump",
    ]
    drinks_or_tools = [
        ("ginger tea", "drink"), ("chamomile tea", "drink"), ("black coffee", "drink"),
        ("canvas tags", "label"), ("dry-erase cards", "card"), ("cotton wraps", "wrap"),
        ("leather gloves", "gear"), ("printed checklists", "handout"),
    ]
    events_ctx = ["choir practice", "morning diagnostics", "safety drills", "evening intake", "kiln loading", "weekly rehearsal"]

    out: List[Tuple[str, str, int]] = []
    base_date = dt.date(2025, 3, 1)

    while len(out) < n_total:
        kind = rng.choice([
            "storage", "storage", "residence", "preference", "preference",
            "temporal_pair", "temporal_yesterday", "temporal_yesterday",
            "conflict", "conflict", "conflict", "ambiguity", "ambiguity",
            "multihop", "multihop", "offer", "context_only", "context_only",
            "supersedes", "supersedes", "supersedes", "supersedes",
            "supersedes", "supersedes", "supersedes", "supersedes",
        ])
        p1, p2 = rng.sample(names, 2)
        item1, item2 = rng.sample(items, 2)
        cont1, cont2 = rng.sample(containers, 2)
        verb = rng.choice(store_verbs)

        if kind == "storage":
            verb_alt = rng.choice(["hangs", "leaves", "files", "puts", "keeps", "stores", "stows"])
            fact = f"{p1} {verb_alt} the spare {item1} in {cont1}."
            q_templates = [
                f"Where does {p1} keep the {item1}?",
                f"Which container holds the {item1} {p1} uses?",
                f"I need a backup {item1[:-1]}; where did {p1} stow the spares?",
                f"Where should I look for the extra {item1} {p1} put away?",
                f"Where did {p1} file the backup {item1}?",
                f"Where can a volunteer grab the {item1} {p1} puts away?",
            ]
            q = rng.choice(q_templates)
            out.append((q, fact, 1))
            # Hard negatives: missing container, wrong person, wrong item, negated
            neg_kind = rng.choice(["missing_attr", "wrong_person", "wrong_item", "negated"])
            if neg_kind == "missing_attr":
                out.append((f"How many {item1} did {p1} buy?", fact, 0))
                out.append((f"Which supplier sold {p1} the {item1}?", fact, 0))
            elif neg_kind == "wrong_person":
                out.append((q, f"{p2} {verb_alt} the spare {item1} in {cont1}.", 0))
            elif neg_kind == "wrong_item":
                out.append((q, f"{p1} {verb_alt} the spare {item2} in {cont1}.", 0))
            else:
                out.append((q, f"Please do not put the {item1} in {cont1}.", 0))

        elif kind == "residence":
            c1, c2 = rng.sample(cities, 2)
            d = base_date + dt.timedelta(days=rng.randint(1, 200))
            fact_cur = rng.choice([
                f"The clerk updated {p1}'s directory entry after relocating to {c2} on {d.isoformat()}.",
                f"{p1} moved from {c1} to {c2} on {d.isoformat()}; send correspondence to {c2}.",
                f"Amendment for {p1}'s contact sheet: {p1} now lives in {c2} (effective {d.isoformat()}).",
                f"{p1}'s current mailing address and residence is in {c2} as of {d.isoformat()}.",
                f"{p1} settled in {c2} on {d.isoformat()} and updated the home address on file.",
                f"Notice from {p1}: home town changed to {c2} starting {d.isoformat()}.",
            ])
            fact_old = rng.choice([
                f"{p1} listed {c1} as home on the original member card.",
                f"On the initial register, {p1} lives in {c1}.",
                f"{p1}'s address on file is {c1}.",
                f"{p1} is based in {c1} according to the enrollment sheet.",
            ])
            q = rng.choice([
                f"Which city is recorded as {p1}'s home on the directory?",
                f"What town does the member register list for {p1}?",
                f"Where does {p1} currently live?",
                f"What is {p1}'s home address on file?",
                f"Where should we send mail to {p1}?",
                f"Which town is {p1} based in?",
                f"What city is listed as {p1}'s residence?",
            ])
            out.append((q, fact_cur, 1))
            out.append((q, fact_old, 1))
            out.append((f"What is the postal code of {p1}'s home in {c2}?", fact_cur, 0))
            out.append((f"Where does {p2} currently live?", fact_cur, 0))
            out.append((f"Which city is {p1}'s home?", f"{p1} borrowed a wrench from the {c1} branch.", 0))
            # Contradiction between active cards without revision wording
            out.append((f"{p1}'s current home city is {c1}.", f"{p1}'s current home city is {c2}.", 2))

        elif kind == "preference":
            (val1, cat1), (val2, _) = rng.sample(drinks_or_tools, 2)
            ev1, ev2 = rng.sample(events_ctx, 2)
            prep = rng.choice(["after", "during", "before"])
            opp = {"after": "before", "before": "after", "during": "after"}[prep]
            fact = f"{p1} prefers {val1} {prep} {ev1}."
            q_pos = rng.choice([
                f"What {cat1} does {p1} prefer {prep} {ev1}?",
                f"What {cat1} does {p1} like to use {prep} {ev1}?",
                f"What does {p1} want {prep} {ev1}?",
            ])
            out.append((q_pos, fact, 1))
            # Flipped circumstance -> MUST abstain!
            out.append((f"What {cat1} does {p1} prefer {opp} {ev1}?", fact, 0))
            out.append((f"What {cat1} does {p1} prefer {prep} {ev2}?", fact, 0))
            # Replaced / switched preference (balanced positive + superseded negative)
            sw_fact = rng.choice([
                f"Paper slips tore easily, so {p1} switched from {val2} to {val1} for {ev1}.",
                f"{p1} changed the routine for {ev1}: use {val1} instead of {val2}.",
                f"After the review, {p1} updated their choice for {ev1} to {val1}.",
            ])
            q_sw = rng.choice([
                f"How should volunteers handle {ev1} for {p1}?",
                f"Which {cat1} should I prepare for {p1}'s next {ev1}?",
                f"What {cat1} does {p1} currently want for {ev1}?",
            ])
            out.append((q_sw, sw_fact, 1))
            out.append((f"What {cat1} does {p1} currently use for {ev1}?", f"Last year {p1} tried {val2} once during {ev2}.", 0))

        elif kind == "temporal_pair":
            (a_past, a_ger, a_nom), (b_past, b_ger, b_nom) = rng.sample(activities, 2)
            d1 = base_date + dt.timedelta(days=rng.randint(1, 120))
            gap = rng.randint(2, 14)
            d2 = d1 + dt.timedelta(days=gap)
            today = d2 + dt.timedelta(days=rng.randint(1, 5))
            ago1 = (today - d1).days
            ago2 = (today - d2).days
            rel1 = "yesterday" if ago1 == 1 else f"{ago1} days ago"
            rel2 = "yesterday" if ago2 == 1 else f"{ago2} days ago"
            ev_a = f"[Event {rel1} ({d1.isoformat()}) | Today {today.isoformat()}] On {d1.isoformat()}, {p1} {a_past}."
            ev_b = f"[Event {rel2} ({d2.isoformat()}) | Today {today.isoformat()}] {p1} {b_past} on {d2.isoformat()}."
            q = rng.choice([
                f"Which came first on {p1}'s project, {a_ger} or {b_ger}?",
                f"Place {p1}'s {a_nom} and {b_nom} in date order.",
                f"Did {p1} do {b_nom} before or after {a_ger}?",
                f"How many days passed between {p1} {a_ger} and {b_ger}?",
                f"How long elapsed between {p1}'s {a_nom} and {b_nom}?",
            ])
            # Train BOTH individual endpoints AND the concatenated pair (`verify.rs` `cmp_pairs`).
            out.append((q, f"{ev_a} {ev_b}", 1))
            out.append((q, ev_a, 1))
            out.append((q, ev_b, 1))
            # Unrelated third event -> absent
            (c_past, _, _) = rng.choice(activities)
            if c_past not in (a_past, b_past):
                ev_c = f"[Event {rel1} ({d1.isoformat()}) | Today {today.isoformat()}] {p2} {c_past}."
                out.append((q, ev_c, 0))
                ev_c_same = f"[Event {rel1} ({d1.isoformat()}) | Today {today.isoformat()}] {p1} {c_past}."
                out.append((q, ev_c_same, 0))

        elif kind == "temporal_yesterday":
            (a_past, _, _), (b_past, _, _) = rng.sample(activities, 2)
            d_old = base_date + dt.timedelta(days=rng.randint(1, 120))
            gap = rng.randint(3, 12)
            d_target = d_old + dt.timedelta(days=gap)
            rel_choice = rng.choice(["yesterday", "one_day_ago", "k_days_ago", "on_date"])
            if rel_choice in ("yesterday", "one_day_ago"):
                today = d_target + dt.timedelta(days=1)
                ago_old = (today - d_old).days
                ev_hit = f"[Event yesterday ({d_target.isoformat()}) | Today {today.isoformat()}] {p1} {b_past}."
                ev_old = f"[Event {ago_old} days ago ({d_old.isoformat()}) | Today {today.isoformat()}] {p1} {a_past}."
                if rel_choice == "yesterday":
                    q = rng.choice([
                        f"What milestone did {p1} complete yesterday?",
                        f"What work did {p1} finish yesterday?",
                        f"What happened yesterday for {p1}?",
                    ])
                else:
                    q = rng.choice([
                        f"What happened with {p1} one day ago?",
                        f"What did {p1} finish 1 day ago?",
                        f"Which task did {p1} complete one day ago?",
                    ])
            elif rel_choice == "k_days_ago":
                k = rng.choice([2, 3, 4, 5])
                today = d_target + dt.timedelta(days=k)
                ago_old = (today - d_old).days
                k_word = {2: "two", 3: "three", 4: "four", 5: "five"}[k]
                ev_hit = f"[Event {k} days ago ({d_target.isoformat()}) | Today {today.isoformat()}] {p1} {b_past}."
                ev_old = f"[Event {ago_old} days ago ({d_old.isoformat()}) | Today {today.isoformat()}] {p1} {a_past}."
                q = rng.choice([
                    f"What did {p1} complete {k} days ago?",
                    f"What happened with {p1} {k_word} days ago?",
                ])
            else:
                today = d_target + dt.timedelta(days=rng.randint(1, 6))
                ago_hit = (today - d_target).days
                ago_old = (today - d_old).days
                rel_hit = "yesterday" if ago_hit == 1 else f"{ago_hit} days ago"
                ev_hit = f"[Event {rel_hit} ({d_target.isoformat()}) | Today {today.isoformat()}] {p1} {b_past}."
                ev_old = f"[Event {ago_old} days ago ({d_old.isoformat()}) | Today {today.isoformat()}] {p1} {a_past}."
                q = f"What did {p1} do on {d_target.isoformat()}?"
            out.append((q, ev_hit, 1))
            out.append((q, ev_old, 0))  # Wrong day is NOT a match!

        elif kind == "conflict":
            n1 = rng.randint(12, 400)
            n2 = n1 + rng.randint(15, 120)
            unit = rng.choice(["euros", "dollars", "meters", "degrees Celsius", "liters", "hours", "GB RAM"])
            doc_pairs = [
                ("signed warehouse invoice", "independently signed bank voucher"),
                ("field captain's signed inspection report", "range engineer's signed audit record"),
                ("signed workshop release slip", "independently signed checkout tally"),
                ("accounting ledger", "vendor receipt"),
                ("warehouse log", "dispatch memo"),
                ("ops printout", "maintenance card"),
                ("shift sheet", "client email"),
                ("budget export", "inventory tally"),
                ("telemetry readout", "status sheet"),
            ]
            doc1, doc2 = rng.choice(doc_pairs)
            svc_c = rng.choice(["billing-api", "ledger-sync", "auth-gateway", "search-proxy", "cache-warmer", "alert-router"])
            co_c = rng.choice(["Northwind Labs", "Redpine Robotics", "Copperleaf Systems", "Suncrest Bio", "Granite Cloud"])
            ctype = rng.choice(["num", "num_doc", "code_doc", "bool", "antonym"])
            if ctype == "num":
                s1 = f"The {doc1} for {p1}'s shipment states a total of {n1} {unit}."
                s2 = f"The {doc2} for {p1}'s same shipment states a total of {n2} {unit}."
                q = f"What was the total in {unit} for {p1}'s shipment?"
            elif ctype == "num_doc":
                s1 = rng.choice([
                    f"The {doc1} quotes {co_c}'s freight fee at {n1} {unit}.",
                    f"The {doc1} estimates {svc_c} consumes {n1} {unit}.",
                    f"The {doc1} records {p1}'s reimbursement as {n1} {unit}.",
                ])
                s2 = s1.replace(doc1, doc2, 1).replace(str(n1), str(n2), 1)
                q = f"What figure in {unit} is recorded for {co_c if co_c in s1 else (svc_c if svc_c in s1 else p1)}?"
            elif ctype == "code_doc":
                pin1, pin2 = rng.sample([1142, 2389, 3574, 4812, 5920, 6731, 7408, 8653, 9127], 2)
                s1 = f"The {doc1} shows the {co_c} alarm code as {pin1}."
                s2 = f"The {doc2} shows the {co_c} alarm code as {pin2}."
                q = f"What is the {co_c} alarm code?"
            elif ctype == "bool":
                s1 = f"The {doc1} for {p1}'s handover states the pad was replaced prior to dispatch."
                s2 = f"The {doc2} for {p1}'s same handover states the pad was not replaced prior to dispatch."
                q = f"Was the pad replaced before {p1}'s handover?"
            else:
                w1, w2 = rng.choice([
                    ("passed its load test", "failed its load test"),
                    ("repaired and returned in working order", "unrepairable and returned broken"),
                    ("approved for public release", "rejected for public release"),
                    ("removed from the wall", "left on the wall"),
                ])
                s1 = f"The {doc1} from {p1}'s safety check states the frame {w1}."
                s2 = f"The {doc2} from {p1}'s same safety check states the frame {w2}."
                q = f"Did the frame pass or fail during {p1}'s safety check?"
            out.append((q, s1, 1))
            out.append((q, s2, 1))
            out.append((s1, s2, 2))
            out.append((s2, s1, 2))

        elif kind == "ambiguity":
            t1, t2, kind_tag, q_prefix, vp = rng.choice([
                ("7:30 a.m.", "6:00 p.m.", "time", "At what time did", "schedule the courtyard walks"),
                ("18 meters", "30 meters", "distance", "At what distance did", "set the shooting line"),
                ("Station Two", "Station Five", "station", "Which station did", "assign to the study group"),
                ("amber coat", "clear oil finish", "finish", "Which finish does", "use on the maple panels"),
                ("Room B", "Room E", "room", "Which room did", "book for the club meeting"),
            ])
            if kind_tag == "time":
                s1 = f"For the weekday group, {p1} scheduled the courtyard walks at {t1}."
                s2 = f"{p1} scheduled the courtyard walks at {t2} for the weekend group."
                q = f"{q_prefix} {p1} {vp}?"
            elif kind_tag == "distance":
                s1 = f"For Thursday practice, {p1} set the shooting line at {t1}."
                s2 = f"{p1} set the shooting line at {t2} for Sunday practice."
                q = f"{q_prefix} {p1} {vp} for practice?"
            elif kind_tag == "station":
                s1 = f"For the morning cohort, {p1} assigned {t1} to the study group."
                s2 = f"{p1} assigned {t2} to the evening study group."
                q = f"{q_prefix} {p1} {vp}?"
            elif kind_tag == "finish":
                s1 = f"For beginner builds, {p1} uses {t1} on the maple panels."
                s2 = f"{p1} uses {t2} on the maple panels for display builds."
                q = f"{q_prefix} {p1} {vp}?"
            else:
                s1 = f"For the Tuesday session, {p1} booked {t1} for the club meeting."
                s2 = f"{p1} booked {t2} for the Friday club meeting."
                q = f"{q_prefix} {p1} {vp}?"
            out.append((q, s1, 1))
            out.append((q, s2, 1))
            # Different cohorts/days are NOT a factual contradiction!
            out.append((s1, s2, 0))
            out.append((s2, s1, 0))

        elif kind == "multihop":
            desk = rng.choice(desks)
            h1 = f"{p1} forwards every motor repair request directly to {desk}."
            h2 = f"{desk} stores its replacement {item1} inside {cont1}."
            q = rng.choice([
                f"Which desk handles the motor repair requests {p1} forwards, and where does that desk keep its replacement {item1}?",
                f"Where does the desk handling {p1}'s motor repairs store its replacement {item1}?",
            ])
            out.append((q, f"{h1} {h2}", 1))
            out.append((q, h1, 1))
            out.append((q, h2, 1))
            out.append((q, f"{p1} painted the hallway outside {desk}.", 0))
            # Multi-hop peers MUST NEVER be mistaken for supersedes or contradicts!
            out.append((h2, h1, 0))
            out.append((h1, h2, 0))

        elif kind == "offer":
            t = rng.choice(tasks)
            q = f"Who offered to {t}?"
            out.append((q, f"{p1} volunteered to {t}.", 1))
            out.append((q, f"{p1} offered to {t}.", 1))
            out.append((q, f"[Speaker: {p1}] I can {t} this weekend.", 1))
            out.append((q, f"[Speaker: {p1}] I finished trying to {t} yesterday.", 0))
            out.append((q, f"[Speaker: {p1}] I can {t} if needed.", 0))
            out.append((q, f"[Speaker: {p1}] I cannot {t}.", 0))

        elif kind == "context_only":
            obj, prob, place = rng.choice([
                ("mesh cover", "keep leaves out of the fountain basin", "the courtyard"),
                ("rubber mat", "stop vibration under the pump", "the cellar"),
                ("silica packet", "prevent moisture inside the lens box", "the studio"),
                ("felt strip", "quiet the rattling sash window", "the sunroom"),
                ("brass shim", "level the wobbling workbench", "the workshop"),
                ("cedar block", "protect wool blankets from moths", "the attic trunk"),
                ("drip tray", "catch condensation beneath the cold pipe", "the utility room"),
                ("canvas tarp", "shield stacked firewood from rain", "the side yard"),
                ("cork pad", "keep hot cookware from marking the counter", "the pantry"),
                ("nylon sleeve", "stop the tow strap from fraying on steel", "the trailer"),
            ])
            fact = rng.choice([
                f"A {obj} helps {prob} in {place}.",
                f"{p1} noticed that a {obj} in {place} helps {prob}.",
                f"{p1} prefers keeping a {obj} near {place} when working outdoors.",
            ])
            q_ctx = rng.choice([
                f"Could you recommend a way to {prob}?",
                f"Any suggestions on how to {prob}?",
                f"What would you advise for trying to {prob}?",
                f"How should we plan to {prob} next weekend?",
                f"Can you give me ideas for {place} to {prob}?",
            ])
            out.append((q_ctx, fact, 3))
            out.append((f"Who purchased the {obj}?", fact, 0))
            out.append((f"What brand is the {obj} in {place}?", fact, 0))

        elif kind == "supersedes":
            # Directional System-1 bi-temporal invalidation (`label = 4`) with 3:1 contrastive
            # hard negatives (reverse, 2x random orthogonal same-entity slots, different-entity
            # same-slot, and scoped non-supersession) to completely eliminate update-verb shortcuts.
            pool_svcs = [
                "billing-api", "ledger-sync", "auth-gateway", "search-proxy",
                "cache-warmer", "alert-router", "quota-enforcer", "schema-registry",
            ]
            pool_cos = [
                "Northwind Labs", "Redpine Robotics", "Copperleaf Systems",
                "Suncrest Bio", "Granite Cloud", "Oakridge Telecom", "Harborline Data",
            ]
            pool_regions = ["us-east-1", "eu-central-1", "ap-south-1", "us-west-2", "eu-west-1"]
            pool_rooms = ["Room 2A", "Room 4C", "Studio North", "Annex B", "Hall East"]

            c1, c2 = rng.sample(cities, 2)
            (d1, cat), (d2, _) = rng.sample(drinks_or_tools, 2)
            ev = rng.choice(events_ctx)
            svc1, svc2 = rng.sample(pool_svcs, 2)
            port1, port2 = rng.sample([3001, 4040, 5050, 6100, 7070, 8080, 8443, 9090, 9443], 2)
            co1, co2 = rng.sample(pool_cos, 2)
            reg1, reg2 = rng.sample(pool_regions, 2)
            rm1, rm2 = rng.sample(pool_rooms, 2)
            t_old, t_new = rng.sample([5, 10, 20, 30, 45, 90, 120], 2)
            plan, v1, v2 = rng.choice([
                ("gym membership", 45, 58),
                ("studio locker rent", 65, 80),
                ("cloud storage plan", 10, 15),
                ("commuter rail pass", 110, 128),
            ])

            # Build per-person and per-service orthogonal attribute pools for hard contrastive negatives
            person_slots = {
                "city": f"{p1} resides in {c1}." if rng.random() < 0.5 else f"{p1} lives in {c1}.",
                "drink": f"{p1} takes {d1} at breakfast." if rng.random() < 0.5 else f"{p1} prefers {d1} during {ev}.",
                "storage": f"{p1} keeps the spare {item1} in {cont1}.",
                "company": f"{p1} works at {co1}.",
                "plan": f"The monthly {plan} for {p1} costs {v1} dollars.",
                "room": f"{p1} holds {ev} in {rm1}.",
            }
            svc_slots = {
                "port": f"The configured port for {svc1} is {port1}." if rng.random() < 0.5 else f"Deploy port for {svc1} is {port1}.",
                "owner": f"{svc1} is maintained by {p1}." if rng.random() < 0.5 else f"{svc1} is looked after by {p1}.",
                "region": f"{svc1} runs in {reg1}.",
                "timeout": f"{svc1} uses a {t_old}-second request timeout.",
            }

            sv = rng.randrange(9)
            scoped_pair = None
            if sv == 0:
                slot_k = "city"
                old_s = person_slots["city"]
                new_s = rng.choice([
                    f"{p1} relocated from {c1} to {c2}.",
                    f"{p1} moved to {c2} last month.",
                    f"{p1} packed up in {c1} and changed residence to {c2}.",
                    f"Update: {p1} now lives in {c2}.",
                    f"{p1}'s directory entry was updated after moving to {c2}.",
                ])
                q_s = f"Where does {p1} currently live?"
                ortho_pool = [v for k, v in person_slots.items() if k != slot_k]
                diff_ent = f"{p2} lives in {c1}." if rng.random() < 0.5 else f"{p2} resides in {c1}."
            elif sv == 1:
                slot_k = "drink"
                old_s = person_slots["drink"]
                new_s = rng.choice([
                    f"{p1} switched from {d1} to {d2} for {ev}.",
                    f"{p1} stopped taking {d1} and chooses {d2} instead now.",
                    f"{p1} no longer uses {d1} during {ev} and now prefers {d2}.",
                    f"{p1} changed their preference for {ev} to {d2} instead of {d1}.",
                ])
                q_s = f"What {cat} does {p1} prefer for {ev}?"
                ortho_pool = [v for k, v in person_slots.items() if k != slot_k]
                diff_ent = f"{p2} prefers {d1} during {ev}."
            elif sv == 2:
                slot_k = "storage"
                old_s = person_slots["storage"]
                new_s = rng.choice([
                    f"{p1} moved the spare {item1} from {cont1} to {cont2}.",
                    f"The spare {item1} for {p1} are now stored in {cont2} instead of {cont1}.",
                    f"{p1} relocated the backup {item1} into {cont2}.",
                ])
                q_s = f"Where does {p1} keep the spare {item1}?"
                ortho_pool = [f"{p1} keeps the spare {item2} in {cont1}."] + [v for k, v in person_slots.items() if k != slot_k]
                diff_ent = f"{p2} keeps the spare {item1} in {cont1}."
            elif sv == 3:
                slot_k = "port"
                old_s = svc_slots["port"]
                new_s = rng.choice([
                    f"Deploy port for {svc1} is now {port2}.",
                    f"After the upgrade, {svc1} switched over to port {port2}.",
                    f"We updated the {svc1} deploy port from {port1} to {port2}.",
                    f"{svc1} switched to port {port2} after the rollout.",
                    f"{svc1} no longer listens on {port1}; it now uses port {port2}.",
                ])
                q_s = f"What port does {svc1} deploy on?"
                ortho_pool = [v for k, v in svc_slots.items() if k != slot_k]
                diff_ent = f"The configured port for {svc2} is {port1}."
            elif sv == 4:
                slot_k = "company"
                old_s = person_slots["company"]
                new_s = rng.choice([
                    f"{p1} left {co1} and joined {co2}.",
                    f"{p1} departed {co1} to work at {co2}.",
                    f"{p1} switched employers from {co1} to {co2} last week.",
                    f"Career update: {p1} now works at {co2}.",
                ])
                q_s = f"Where does {p1} currently work?"
                ortho_pool = [v for k, v in person_slots.items() if k != slot_k]
                diff_ent = f"{p2} works at {co1}."
            elif sv == 5:
                slot_k = "plan"
                old_s = person_slots["plan"]
                new_s = rng.choice([
                    f"Starting this month, {p1}'s monthly {plan} increased from {v1} to {v2} dollars.",
                    f"The monthly {plan} rate for {p1} was updated to {v2} dollars.",
                    f"{p1}'s {plan} is now {v2} dollars per month.",
                ])
                q_s = f"How much is {p1}'s monthly {plan}?"
                ortho_pool = [v for k, v in person_slots.items() if k != slot_k]
                diff_ent = f"The monthly {plan} for {p2} costs {v1} dollars."
            elif sv == 6:
                slot_k = "region"
                old_s = svc_slots["region"]
                new_s = rng.choice([
                    f"{svc1} migrated from {reg1} to {reg2}.",
                    f"After the upgrade, {svc1} now runs in {reg2}.",
                    f"We moved {svc1} out of {reg1} into {reg2}.",
                ])
                q_s = f"Which region does {svc1} currently run in?"
                ortho_pool = [v for k, v in svc_slots.items() if k != slot_k]
                diff_ent = f"{svc2} runs in {reg1}."
            elif sv == 7:
                slot_k = "timeout"
                old_s = svc_slots["timeout"]
                new_s = rng.choice([
                    f"We raised the {svc1} request timeout from {t_old} to {t_new} seconds.",
                    f"{svc1} now uses a {t_new}-second timeout instead of {t_old} seconds.",
                ])
                q_s = f"What is the request timeout for {svc1}?"
                ortho_pool = [v for k, v in svc_slots.items() if k != slot_k]
                diff_ent = f"{svc2} uses a {t_old}-second request timeout."
                scoped_pair = (
                    f"During weekday hours, {svc1} uses a {t_old}-second timeout.",
                    f"During weekend maintenance, {svc1} uses a {t_new}-second timeout.",
                )
            else:
                slot_k = "owner"
                old_s = svc_slots["owner"]
                new_s = rng.choice([
                    f"Ownership of {svc1} transferred from {p1} to {p2}.",
                    f"{p2} replaced {p1} as the primary maintainer for {svc1}.",
                    f"{svc1} is now looked after by {p2} instead of {p1}.",
                ])
                q_s = f"Who currently maintains {svc1}?"
                ortho_pool = [v for k, v in svc_slots.items() if k != slot_k]
                diff_ent = f"{svc2} is maintained by {p1}."

            o1, o2 = rng.sample(ortho_pool, 2)
            out.append((new_s, old_s, 4))       # Forward same-entity same-slot -> supersedes!
            out.append((old_s, new_s, 0))       # Reverse order -> absent (asymmetry!)
            out.append((new_s, o1, 0))          # Same entity, different slot #1 -> absent!
            out.append((new_s, o2, 0))          # Same entity, different slot #2 -> absent!
            out.append((new_s, diff_ent, 0))    # Different entity, same slot -> absent!
            out.append((q_s, new_s, 1))         # Query -> supports!
            if scoped_pair is not None:
                out.append((scoped_pair[0], scoped_pair[1], 0))
                out.append((scoped_pair[1], scoped_pair[0], 0))

    rng.shuffle(out)
    return out[:n_total]


def generate_entity_bank_qa_calibration(rng: random.Random, n_total: int = 16000) -> List[Tuple[str, str, int]]:
    """Zero-leakage Pool A entity-bank QA calibration generator.

    Builds realistic multi-slot banks for a single person `p1` inside a single organization `org`
    and contrasts every slot question against OTHER slots of the EXACT same `(p1, org)` as
    `absent (0)`. Also teaches:
      - active provisional / trial preferences (`has been trying`, `while ... reserve`) -> `supports (1)`
      - 2-hop false attribute transfer (`p1 works with p2` + `p2 holds cert` for `p1?`) -> `absent (0)`
      - unrecorded attributes on orders/equipment (`ordered X` -> `which shop?` / `how much?`) -> `absent (0)`
    """
    names = [
        "Clara Reyes", "Devon Brooks", "Priya Nair", "Mateo Silva", "Tessa Lind", "Noah Adler",
        "Hannah Cho", "Owen Mercer", "Elena Kovac", "Samir Patel", "Gwen Foster", "Leo Brandt",
        "Nora Quinn", "Victor Hale", "Maya Lin", "Caleb Shaw", "Iris Novak", "Julian Park",
        "Freya Holm", "Dante Cruz", "Amina Yusuf", "Soren Dahl", "Keiko Sato", "Rohan Bose",
    ]
    orgs = [
        "the botanical conservatory", "the civic printshop", "the riverside boathouse",
        "the community bakery", "the timber workshop", "the hilltop observatory",
        "the ceramic co-op", "the rail museum", "the alpine hostel", "the textile mill",
    ]
    cities = [
        "Boston", "Denver", "Portland", "Austin", "Ghent", "Lyon", "Graz", "Odense",
        "Verona", "Cork", "Brest", "Faro", "Basel", "Utrecht", "Oulu", "Krakow",
    ]
    drinks = ["ginger tea", "barley tea", "mint infusion", "oat latte", "apple cider", "hibiscus tea"]
    seats_or_tools = ["a front-row bench", "a corner desk", "a wide clipboard", "a numbered ledger", "a linen apron"]
    items = [
        ("brass washers", "washer samples"),
        ("ceramic fuses", "fuse spares"),
        ("linen spools", "thread rolls"),
        ("steel calipers", "caliper gauges"),
        ("copper nozzles", "nozzle tips"),
        ("oak dowels", "dowel pins"),
        ("cotton filters", "filter pads"),
        ("carbon brushes", "brush inserts"),
    ]
    containers = [
        "the red steel toolbox under the bench", "the cedar drawer beside the door",
        "the blue canister on the top rack", "the canvas pouch on the left hook",
        "the glass jar by the sink", "the oak chest behind the counter",
    ]
    rooms = [
        ("Studio North", "Studio South"),
        ("Annex B", "Annex D"),
        ("Hall East", "Hall West"),
        ("Room 2A", "Room 4C"),
    ]
    duties = [
        "the Tuesday inventory rota", "the kiln inspection schedule",
        "the archive intake shift", "the supply room roster",
    ]
    certs = [
        "forklift permit", "first-aid badge", "welding certificate",
        "boiler license", "electrical safety card", "crane ticket",
    ]
    cabinets = [
        "the south tool locker", "the chemical cabinet",
        "the master key safe", "the blueprint vault",
    ]
    comm_channels = [
        ("a direct phone call", "urgent dispatch changes", "If dispatch timing changes on short notice, how does"),
        ("a brief text alert", "last-minute roster swaps", "If the roster changes at short notice, how does"),
        ("a printed summary slip", "late delivery updates", "When a delivery changes unexpectedly, how would"),
        ("a radio ping", "weather holds while touring the yard", "How would"),
    ]
    berths = [("north pier", "east slip"), ("west dock", "south quay"), ("upper bay", "lower mooring")]
    objects_unrec = [
        ("two dozen cedar dowels", "cedar dowel order", "Which shop fulfilled", "How much did"),
        ("six brass pressure valves", "pressure valve order", "Which supplier shipped", "What price did"),
        ("forty linen sample cards", "sample card order", "Which printer delivered", "How much did"),
        ("twelve steel clamp bars", "clamp bar order", "Which vendor fulfilled", "How much did"),
    ]
    vendors = ["grain mill", "lumber yard", "packaging plant", "glassworks", "seed farm"]
    base_date = dt.date(2025, 4, 1)
    out: List[Tuple[str, str, int]] = []

    while len(out) < n_total:
        p1, p2 = rng.sample(names, 2)
        org = rng.choice(orgs)
        c1, c2 = rng.sample(cities, 2)
        drink1, drink2 = rng.sample(drinks, 2)
        seat = rng.choice(seats_or_tools)
        (item, item_syn) = rng.choice(items)
        cont = rng.choice(containers)
        r1, r2 = rng.choice(rooms)
        duty = rng.choice(duties)
        cert = rng.choice(certs)
        cab = rng.choice(cabinets)
        chan, chan_topic, chan_q_pre = rng.choice(comm_channels)
        b1, b2 = rng.choice(berths)
        vendor = rng.choice(vendors)
        qty_obj, obj_name, q_shop, q_price = rng.choice(objects_unrec)
        d1 = base_date + dt.timedelta(days=rng.randint(1, 90))
        d2 = d1 + dt.timedelta(days=rng.randint(2, 10))
        today = d2 + dt.timedelta(days=1)
        ago1 = (today - d1).days
        v1 = rng.randint(20, 180)
        v2 = v1 + rng.randint(15, 90)

        # Build a realistic 12-slot mini-bank all mentioning the SAME `(p1, org)`.
        slots = [
            (
                "residence",
                rng.choice([
                    f"Which town should {org} use as {p1}'s home address?",
                    f"Where is {p1} resident according to {org} records?",
                    f"Where does {p1} live according to {org}'s file?",
                    f"What mailing address is on file for {p1} at {org}?",
                    f"Which city is {p1} based in?",
                ]),
                rng.choice([
                    f"Updated {org} directory for {p1}: resident of {c2} since {d1.isoformat()}.",
                    f"{p1} moved to {c2} on {d1.isoformat()} and updated {org}'s address sheet.",
                    f"{org}'s contact card lists {p1}'s home address in {c2}.",
                    f"{p1} lives in {c2} according to {org}'s membership roster.",
                    f"Address amendment for {p1} at {org}: relocated from {c1} to {c2} effective {d1.isoformat()}.",
                ]),
            ),
            (
                "storage",
                rng.choice([
                    f"Where should I look for the extra {item} {p1} put away at {org}?",
                    f"Where did {p1} file the numbered {item_syn} for {org}?",
                    f"Where does {p1} keep the spare {item} at {org}?",
                ]),
                rng.choice([
                    f"At {org}, {p1} keeps the spare {item} inside {cont}.",
                    f"When {p1} is off duty, the numbered {item} for {org} are in {cont}.",
                ]),
            ),
            (
                "pref_trial",
                rng.choice([
                    f"Which drink should I put in the thermos for {p1}'s next opening shift at {org}?",
                    f"What drink should we prepare for {p1}'s next morning shift at {org}?",
                ]),
                rng.choice([
                    f"For the dawn shifts at {org}, {p1} has been trying {drink1} in the thermos.",
                    f"During the spring trial at {org}, pour {drink1} for {p1} on opening shifts.",
                ]),
            ),
            (
                "pref_compat_drink",
                rng.choice([
                    f"What does {p1} like to drink on afternoon rounds at {org}?",
                    f"Which drink does {p1} prefer during afternoon rounds at {org}?",
                ]),
                f"{p1} likes {drink2} on afternoon rounds at {org}.",
            ),
            (
                "pref_compat_comm",
                f"{chan_q_pre} {p1} prefer to hear about {chan_topic} at {org}?",
                f"{p1} likes {chan} for {chan_topic} at {org}.",
            ),
            (
                "pref_provisional",
                rng.choice([
                    f"Where should we book {p1} to sit at the upcoming rehearsal at {org}?",
                    f"What setup should we reserve for {p1} during sessions at {org}?",
                ]),
                rng.choice([
                    f"While the main hall at {org} is being repainted, reserve {seat} for {p1} during rehearsals.",
                    f"Until the renovations close at {org}, {p1} wants {seat} for daily sessions.",
                ]),
            ),
            (
                "event_yest",
                f"What milestone did {p1} finish yesterday at {org}?",
                f"[Event yesterday ({d2.isoformat()}) | Today {today.isoformat()}] {p1} finished calibrating the {org} kiln sensor.",
            ),
            (
                "event_old",
                f"When did {p1} start the wiring check at {org}?",
                f"[Event {ago1} days ago ({d1.isoformat()}) | Today {today.isoformat()}] {p1} started the wiring check at {org} on {d1.isoformat()}.",
            ),
            (
                "conflict_a",
                f"Do the two mooring logs for {p1}'s utility launch at {org} agree?",
                f"The clerk's signed log says {p1}'s utility launch at {org} was tied at the {b1} all morning.",
            ),
            (
                "conflict_b",
                f"Can we report one confirmed tally for {p1} at {org}?",
                f"The duty warden's signed report says {p1}'s utility launch at {org} never used the {b1} and stayed at the {b2} all morning.",
            ),
            (
                "booking_a",
                f"Which room did {p1} schedule for orientation at {org}?",
                f"{p1} booked {r1} at {org} for the safety orientation.",
            ),
            (
                "booking_b",
                f"Remind me where {p1} scheduled orientation at {org}.",
                f"{p1} assigned the new-member orientation at {org} to {r2}.",
            ),
            (
                "order",
                f"What did {p1} order for {org}?",
                f"{p1} ordered {qty_obj} for {org}'s autumn maintenance drive.",
            ),
        ]

        # 1. Positive + 3 cross-slot SAME-ENTITY SAME-ORG hard negatives per sampled slot!
        chosen = rng.sample(range(len(slots)), 5)
        for idx in chosen:
            sname, q_i, f_i = slots[idx]
            out.append((q_i, f_i, 1))
            if sname == "conflict_a":
                out.append((q_i, slots[9][2], 1))
            elif sname == "booking_a":
                out.append((q_i, slots[11][2], 1))
            disallowed = {idx}
            if sname in ("conflict_a", "conflict_b"):
                disallowed.update({8, 9})
            if sname in ("booking_a", "booking_b"):
                disallowed.update({10, 11})
            others = [j for j in range(len(slots)) if j not in disallowed]
            for j in rng.sample(others, 3):
                out.append((q_i, slots[j][2], 0))

        # 2. Explicitly contrast storage/residence against location-bearing unrelated conflict reports!
        out.append((slots[1][1], slots[8][2], 0))
        out.append((slots[1][1], slots[9][2], 0))
        out.append((slots[0][1], slots[8][2], 0))

        # 3. Scoped alternatives & compatible preferences NEVER supersede or contradict each other!
        sc_a = f"For daytime shifts, {org} keeps a {v1}-second interval for {p1}."
        sc_b = f"For overnight shifts, {org} keeps a {v2}-second interval for {p1}."
        out.append((sc_a, sc_b, 0))
        out.append((sc_b, sc_a, 0))
        out.append((slots[2][2], slots[3][2], 0))
        out.append((slots[3][2], slots[2][2], 0))
        out.append((slots[3][2], slots[4][2], 0))

        # 4. Unrecorded-attribute negatives on order / giveaway / equipment facts (same entity+org!)
        f_ord = slots[12][2]
        out.append((f"{q_shop} {p1}'s {obj_name} at {org}?", f_ord, 0))
        out.append((f"{q_price} {p1} pay for the {obj_name} at {org}?", f_ord, 0))
        f_give = f"{p1} gave away an old brass lantern at {org}'s swap table."
        out.append((f"Who received the brass lantern from {p1} at {org}?", f_give, 0))
        f_eq = f"{p1}'s service van at {org} carries a spare battery in the rear locker."
        out.append((f"What is the engine power of {p1}'s service van at {org}?", f_eq, 0))

        # 5. 2-hop false attribute & action transfer (`p1 works with p2` + `p2 holds/chose Y` -> NOT `p1`!)
        h1 = f"{p1} and {p2} share {duty} at {org}. Direct questions about {p1}'s partner to {p2}."
        h1_hand = f"{p1} handed responsibility for {duty} to {p2} at {org}."
        h2_personal = f"{p2} keeps a {cert} with {org}'s safety papers."
        h2_action = f"{p2} chose the {vendor} supplier for {org}'s supplies at last month's fair."
        h2_delegated = f"{p2} holds the key to {cab} at {org} between shifts."
        out.append((f"What {cert} does {p1} hold at {org}?", f"{h1} {h2_personal}", 0))
        out.append((f"What {cert} does {p1} hold at {org}?", h2_personal, 0))
        out.append((f"Has {p1} been issued a {cert} at {org}?", f"{h1} {h2_personal}", 0))
        out.append((f"Which {vendor} did {p1} choose for {org}?", f"{h1_hand} {h2_action}", 0))
        out.append((f"Which {vendor} did {p1} choose for {org}?", h2_action, 0))
        out.append((f"Who shares {duty} with {p1} at {org}, and which locker can that person unlock?", f"{h1} {h2_delegated}", 1))

    return out[:n_total]


def generate_disjoint_supersedes_eval(rng: random.Random) -> List[Tuple[str, str, int]]:
    """Strictly unseen Pool B entities/phrasings for honest out-of-distribution System-1 eval."""
    people = ["Aisha Bello", "Soren Holm", "Beatriz Moura", "Kenji Watanabe", "Maren Solberg", "Tariq Haddad"]
    cities = ["Oslo", "Porto", "Kyoto", "Bologna", "Halifax", "Reykjavik"]
    services = ["payroll-engine", "order-book", "token-issuer", "telemetry-hub", "mail-relay", "backup-daemon"]
    drinks = ["earl grey tea", "rooibos tea", "yerba mate", "sencha green tea", "macchiato"]
    companies = ["Pinecrest Maritime", "Cobalt Foundry", "Kestrel Aerospace", "Starlight Rail"]

    rows: List[Tuple[str, str, int]] = []
    for _ in range(120):
        p1, p2 = rng.sample(people, 2)
        c1, c2 = rng.sample(cities, 2)
        svc1, svc2 = rng.sample(services, 2)
        d1, d2 = rng.sample(drinks, 2)
        co1, co2 = rng.sample(companies, 2)
        kind = rng.randrange(4)
        if kind == 0:
            old_s = f"{p1} is based in {c1}."
            new_s = f"{p1} just settled in {c2} after leaving {c1}."
            ortho = f"{p1} enjoys {d1}."
            diff = f"{p2} is based in {c1}."
            conf_a = f"The harbor docket lists {co1} charge as 310 EUR."
            conf_b = f"The treasury voucher lists {co1} charge as 495 EUR."
        elif kind == 1:
            p_old, p_new = rng.sample([3100, 4200, 5300, 7443, 8181, 9666], 2)
            old_s = f"The active port for {svc1} is {p_old}."
            new_s = f"Following the cutover, {svc1} has moved to port {p_new}."
            ortho = f"{svc1} is owned by {p1}."
            diff = f"The active port for {svc2} is {p_old}."
            conf_a = f"The intake sheet says {svc1} needs 16 GB RAM."
            conf_b = f"The audit export says {svc1} needs 32 GB RAM."
        elif kind == 2:
            old_s = f"{p1} drinks {d1} every morning."
            new_s = f"{p1} gave up {d1} and drinks {d2} instead now."
            ortho = f"{p1} works at {co1}."
            diff = f"{p2} drinks {d1} every morning."
            conf_a = f"The inspection log states the {co1} gate PIN is 4419."
            conf_b = f"The shift handover log states the {co1} gate PIN is 7820."
        else:
            old_s = f"{p1} works at {co1}."
            new_s = f"{p1} transitioned from {co1} to {co2} this quarter."
            ortho = f"{p1} is based in {c1}."
            diff = f"{p2} works at {co1}."
            conf_a = f"For daytime shifts, {svc1} uses a 15-second timeout."
            conf_b = f"For overnight shifts, {svc1} uses a 60-second timeout."
            rows.append((conf_b, conf_a, 0))  # Scoped alternative -> absent!
            rows.append((conf_a, conf_b, 0))
            conf_a = None

        rows.append((new_s, old_s, 4))
        rows.append((old_s, new_s, 0))
        rows.append((new_s, ortho, 0))
        rows.append((new_s, diff, 0))
        if conf_a is not None:
            rows.append((conf_a, conf_b, 2))
            rows.append((conf_b, conf_a, 2))
    return rows


class PairDataset(Dataset):
    def __init__(
        self,
        rows: List[Tuple[str, str, int]],
        tokenizer,
        max_len: int = 160,
        teacher_logits: np.ndarray | None = None,
        has_teacher: np.ndarray | None = None,
    ):
        self.rows = rows
        self.tokenizer = tokenizer
        self.max_len = max_len
        self.teacher_logits = teacher_logits
        self.has_teacher = has_teacher

    def __len__(self) -> int:
        return len(self.rows)

    def __getitem__(self, idx: int):
        a, b, y = self.rows[idx]
        enc = self.tokenizer(a, b, truncation="longest_first", max_length=self.max_len, padding=False)
        enc["labels"] = y
        if self.teacher_logits is not None and self.has_teacher is not None:
            enc["t_logits"] = self.teacher_logits[idx]
            enc["has_t"] = bool(self.has_teacher[idx])
        return enc


def load_xnli_pairs(rng: random.Random, langs: Tuple[str, ...] = ("es", "fr", "de"), per_lang: int = 6000) -> List[Tuple[str, str, int]]:
    """Loads native multilingual NLI pairs from `facebook/xnli` (entailment -> supports,
    contradiction -> contradicts, neutral -> absent)."""
    pairs: List[Tuple[str, str, int]] = []
    per_cls = per_lang // 3
    for lang in langs:
        print(f"Loading facebook/xnli ({lang}) ...", flush=True)
        ds = load_dataset("facebook/xnli", lang, split="train")
        ent, con, neu = [], [], []
        for row in ds:
            lbl = row["label"]
            p = row["premise"].strip()[:360]
            h = row["hypothesis"].strip()[:240]
            if len(p) < 12 or len(h) < 12:
                continue
            if lbl == 0 and len(ent) < per_cls * 2:
                ent.append((h, p, 1))
            elif lbl == 2 and len(con) < per_cls * 2:
                con.append((p, h, 2))
            elif lbl == 1 and len(neu) < per_cls * 2:
                neu.append((p, h, 0))
            if len(ent) >= per_cls * 2 and len(con) >= per_cls * 2 and len(neu) >= per_cls * 2:
                break
        rng.shuffle(ent)
        rng.shuffle(con)
        rng.shuffle(neu)
        pairs.extend(ent[:per_cls])
        pairs.extend(con[:per_cls])
        pairs.extend(neu[:per_cls])
        print(f"  xnli[{lang}]: +{min(len(ent), per_cls)} supports, +{min(len(con), per_cls)} contradicts, +{min(len(neu), per_cls)} absent", flush=True)
    return pairs


def generate_multilingual_memory_pairs(rng: random.Random, n_total: int = 16000) -> List[Tuple[str, str, int]]:
    """Strictly Pool-A multilingual (ES + PT + cross-lingual EN<->ES/PT) 5-class memory pairs
    covering supports, contradicts, context_only, asymmetric supersedes, and hard negatives."""
    people = [
        "Clara Reyes", "Devon Brooks", "Priya Nair", "Mateo Silva", "Tessa Lind", "Noah Adler",
        "Hannah Cho", "Owen Mercer", "Elena Kovac", "Samir Patel", "Gwen Foster", "Leo Brandt",
        "Nora Quinn", "Victor Hale", "Maya Lin", "Caleb Shaw",
    ]
    cities = ["Boston", "Denver", "Portland", "Austin", "Ghent", "Lyon", "Graz", "Verona", "Basel", "Krakow"]
    services = ["billing-api", "ledger-sync", "auth-gateway", "checkout-worker", "search-proxy", "cache-warmer", "alert-router", "audit-collector"]
    drinks = ["té oolong", "espresso", "matcha latte", "agua con gas", "café filtrado", "té de manzanilla", "cortado"]
    companies = ["Northwind Labs", "Redpine Robotics", "Copperleaf Systems", "Silverline Freight", "Granite Cloud", "Riverbend Analytics"]
    regions = ["eu-west-1", "us-east-2", "ap-northeast-1", "sa-east-1", "eu-central-1"]

    out: List[Tuple[str, str, int]] = []
    while len(out) < n_total:
        lang = rng.choice(["es", "pt"])
        p1, p2 = rng.sample(people, 2)
        c1, c2 = rng.sample(cities, 2)
        svc1, svc2 = rng.sample(services, 2)
        d1, d2 = rng.sample(drinks, 2)
        co1, co2 = rng.sample(companies, 2)
        reg1, reg2 = rng.sample(regions, 2)
        port1, port2 = rng.sample([3001, 4040, 5050, 6100, 7070, 8080, 8443, 9090, 9443], 2)
        v1 = rng.choice([180, 240, 310, 420, 580])
        v2 = v1 + rng.choice([65, 95, 130])
        cross = rng.random() < 0.25  # 25% cross-lingual EN <-> ES/PT!

        kind = rng.randrange(5)
        if lang == "es":
            if kind == 0:
                old_s = f"Deploy port for {svc1} is {port1}." if cross else f"El puerto de despliegue de {svc1} es {port1}."
                new_s = rng.choice([
                    f"Actualizamos el puerto de despliegue de {svc1} de {port1} a {port2}.",
                    f"Desde hoy {svc1} escucha en el puerto {port2} en lugar de {port1}.",
                    f"El puerto activo de {svc1} cambió a {port2}.",
                ])
                q_s = f"¿En qué puerto se despliega {svc1}?"
                ortho = f"{svc1} corre en la región {reg1}."
                diff = f"El puerto de despliegue de {svc2} es {port1}."
                conf_a = f"La factura firmada de {co1} indica un cargo de {v1} EUR."
                conf_b = f"El comprobante bancario de {co1} indica un cargo de {v2} EUR."
            elif kind == 1:
                old_s = f"{p1} lives in {c1}." if cross else f"{p1} vive en {c1}."
                new_s = rng.choice([
                    f"{p1} se mudó de {c1} a {c2} esta semana.",
                    f"{p1} ahora reside en {c2} después de dejar {c1}.",
                    f"Actualización: {p1} vive ahora en {c2}.",
                ])
                q_s = f"¿En qué ciudad vive actualmente {p1}?"
                ortho = f"{p1} trabaja en {co1}."
                diff = f"{p2} vive en {c1}."
                conf_a = f"El manifiesto indica que {svc1} necesita 16 GB de RAM."
                conf_b = f"La auditoría indica que {svc1} necesita 32 GB de RAM."
            elif kind == 2:
                old_s = f"{p1} prefers {d1}." if cross else f"{p1} prefiere {d1}."
                new_s = rng.choice([
                    f"{p1} dejó de tomar {d1} y ahora prefiere {d2}.",
                    f"{p1} cambió su bebida favorita de {d1} a {d2}.",
                ])
                q_s = f"¿Qué bebida prefiere {p1}?"
                ortho = f"{p1} vive en {c1}."
                diff = f"{p2} prefiere {d1}."
                conf_a = f"El registro de entrada dice que el PIN de {co1} es 4419."
                conf_b = f"El cambio de turno dice que el PIN de {co1} es 7820."
            elif kind == 3:
                old_s = f"{svc1} runs in {reg1}." if cross else f"{svc1} se ejecuta en la región {reg1}."
                new_s = f"Migramos {svc1} de {reg1} a {reg2}."
                q_s = f"¿En qué región corre {svc1}?"
                ortho = f"El responsable principal de {svc1} es {p1}."
                diff = f"{svc2} se ejecuta en la región {reg1}."
                conf_a = f"En horario diurno, {svc1} usa un timeout de 15 segundos."
                conf_b = f"En horario nocturno, {svc1} usa un timeout de 60 segundos."
                out.append((conf_a, conf_b, 0))
                out.append((conf_b, conf_a, 0))
                conf_a = None
            else:
                # context_only in Spanish
                q_ctx = f"¿Recomiendas cambiar el motor de base de datos de {svc1}?"
                ctx_p = f"En la reunión pasada comentamos brevemente los costes de almacenamiento de {svc1}."
                out.append((q_ctx, ctx_p, 3))
                continue
        else:
            if kind == 0:
                old_s = f"Deploy port for {svc1} is {port1}." if cross else f"A porta de deploy de {svc1} é {port1}."
                new_s = rng.choice([
                    f"Mudamos a porta de deploy de {svc1} de {port1} para {port2}.",
                    f"Agora {svc1} roda na porta {port2} em vez de {port1}.",
                    f"A porta ativa de {svc1} foi alterada para {port2}.",
                ])
                q_s = f"Em qual porta o serviço {svc1} faz deploy?"
                ortho = f"{svc1} roda na região {reg1}."
                diff = f"A porta de deploy de {svc2} é {port1}."
                conf_a = f"A fatura assinada de {co1} registra um valor de {v1} EUR."
                conf_b = f"O comprovante bancário de {co1} informa um valor de {v2} EUR."
            elif kind == 1:
                old_s = f"{p1} lives in {c1}." if cross else f"{p1} mora em {c1}."
                new_s = rng.choice([
                    f"{p1} mudou-se de {c1} para {c2} nesta semana.",
                    f"{p1} agora reside em {c2} após deixar {c1}.",
                    f"Atualização: {p1} mora em {c2} agora.",
                ])
                q_s = f"Em qual cidade {p1} mora atualmente?"
                ortho = f"{p1} trabalha na {co1}."
                diff = f"{p2} mora em {c1}."
                conf_a = f"A ficha técnica diz que {svc1} precisa de 16 GB de RAM."
                conf_b = f"O relatório de auditoria diz que {svc1} precisa de 32 GB de RAM."
            elif kind == 2:
                old_s = f"{p1} prefers {d1}." if cross else f"{p1} prefere {d1}."
                new_s = rng.choice([
                    f"{p1} parou de beber {d1} e agora prefere {d2}.",
                    f"{p1} trocou {d1} por {d2} recentemente.",
                ])
                q_s = f"Qual bebida {p1} prefere?"
                ortho = f"{p1} mora em {c1}."
                diff = f"{p2} prefere {d1}."
                conf_a = f"O log de portaria informa que o PIN da {co1} é 4419."
                conf_b = f"A passagem de turno informa que o PIN da {co1} é 7820."
            elif kind == 3:
                old_s = f"{svc1} runs in {reg1}." if cross else f"{svc1} roda na região {reg1}."
                new_s = f"Migramos {svc1} de {reg1} para {reg2}."
                q_s = f"Em qual região {svc1} roda?"
                ortho = f"O responsável por {svc1} é {p1}."
                diff = f"{svc2} roda na região {reg1}."
                conf_a = f"No turno diurno, {svc1} usa timeout de 15 segundos."
                conf_b = f"No turno noturno, {svc1} usa timeout de 60 segundos."
                out.append((conf_a, conf_b, 0))
                out.append((conf_b, conf_a, 0))
                conf_a = None
            else:
                q_ctx = f"Você recomenda trocar o banco de dados de {svc1}?"
                ctx_p = f"Na última reunião discutimos rapidamente os custos de disco de {svc1}."
                out.append((q_ctx, ctx_p, 3))
                continue

        out.append((new_s, old_s, 4))
        out.append((old_s, new_s, 0))
        out.append((new_s, ortho, 0))
        out.append((new_s, diff, 0))
        out.append((q_s, new_s, 1))
        out.append((q_s, diff, 0))
        if conf_a is not None:
            out.append((conf_a, conf_b, 2))
            out.append((conf_b, conf_a, 2))
    rng.shuffle(out)
    return out[:n_total]


def generate_disjoint_multilingual_eval(rng: random.Random) -> List[Tuple[str, str, int]]:
    """Strictly unseen Pool B Spanish & Portuguese entities/phrasings for honest multilingual OOD eval."""
    people = ["Aisha Bello", "Soren Holm", "Beatriz Moura", "Kenji Watanabe", "Maren Solberg", "Tariq Haddad"]
    cities = ["Oslo", "Porto", "Kyoto", "Bologna", "Halifax", "Reykjavik"]
    services = ["payroll-engine", "order-book", "token-issuer", "telemetry-hub", "mail-relay", "backup-daemon"]
    companies = ["Pinecrest Maritime", "Cobalt Foundry", "Kestrel Aerospace", "Starlight Rail"]

    rows: List[Tuple[str, str, int]] = []
    for i in range(80):
        lang = "es" if i % 2 == 0 else "pt"
        p1, p2 = rng.sample(people, 2)
        c1, c2 = rng.sample(cities, 2)
        svc1, svc2 = rng.sample(services, 2)
        co1, co2 = rng.sample(companies, 2)
        p_old, p_new = rng.sample([3100, 4200, 5300, 7443, 8181, 9666], 2)
        if lang == "es":
            if i % 4 == 0:
                old_s = f"El puerto activo de {svc1} es {p_old}."
                new_s = f"Tras el corte de red, {svc1} pasó al puerto {p_new}."
                ortho = f"{svc1} pertenece al equipo de {p1}."
                diff = f"El puerto activo de {svc2} es {p_old}."
            else:
                old_s = f"{p1} tiene base en {c1}."
                new_s = f"{p1} se trasladó definitivamente de {c1} a {c2}."
                ortho = f"{p1} trabaja para {co1}."
                diff = f"{p2} tiene base en {c1}."
            conf_a = f"El expediente portuario de {co1} marca un cobro de 310 EUR."
            conf_b = f"El vale de tesorería de {co1} marca un cobro de 495 EUR."
            sc_a = f"Para cuentas de prueba, {svc1} permite 15 segundos."
            sc_b = f"Para cuentas empresariales, {svc1} permite 60 segundos."
        else:
            if i % 4 == 1:
                old_s = f"A porta ativa do {svc1} é {p_old}."
                new_s = f"Depois da virada de rede, {svc1} passou para a porta {p_new}."
                ortho = f"{svc1} é mantido pela equipe de {p1}."
                diff = f"A porta ativa do {svc2} é {p_old}."
            else:
                old_s = f"{p1} fica baseado em {c1}."
                new_s = f"{p1} transferiu-se definitivamente de {c1} para {c2}."
                ortho = f"{p1} trabalha na {co1}."
                diff = f"{p2} fica baseado em {c1}."
            conf_a = f"O recibo portuário da {co1} registra cobrança de 310 EUR."
            conf_b = f"O comprovante de tesouraria da {co1} registra cobrança de 495 EUR."
            sc_a = f"Em contas de teste, {svc1} permite 15 segundos."
            sc_b = f"Em contas corporativas, {svc1} permite 60 segundos."

        rows.append((new_s, old_s, 4))
        rows.append((old_s, new_s, 0))
        rows.append((new_s, ortho, 0))
        rows.append((new_s, diff, 0))
        rows.append((conf_a, conf_b, 2))
        rows.append((conf_b, conf_a, 2))
        rows.append((sc_a, sc_b, 0))
    return rows


def make_collate(pad_id: int, include_token_types: bool = True):
    def collate(batch):
        max_len = max(len(x["input_ids"]) for x in batch)
        ids, mask, types, labels = [], [], [], []
        has_t_field = "t_logits" in batch[0]
        t_logits_list, has_t_list = [], []
        for x in batch:
            n = len(x["input_ids"])
            pad = max_len - n
            ids.append(x["input_ids"] + [pad_id] * pad)
            mask.append(x["attention_mask"] + [0] * pad)
            if include_token_types:
                t = x.get("token_type_ids", [0] * n)
                types.append(t + [0] * pad)
            labels.append(x["labels"])
            if has_t_field:
                t_logits_list.append(x["t_logits"])
                has_t_list.append(x["has_t"])
        out = {
            "input_ids": torch.tensor(ids, dtype=torch.long),
            "attention_mask": torch.tensor(mask, dtype=torch.long),
            "labels": torch.tensor(labels, dtype=torch.long),
        }
        if include_token_types:
            out["token_type_ids"] = torch.tensor(types, dtype=torch.long)
        if has_t_field:
            out["t_logits"] = torch.tensor(np.asarray(t_logits_list, dtype=np.float32), dtype=torch.float32)
            out["has_t"] = torch.tensor(has_t_list, dtype=torch.bool)
        return out
    return collate


def precompute_cross_tokenizer_teacher(
    teacher_dir: str,
    rows: List[Tuple[str, str, int]],
    is_en_flags: List[bool],
    max_len: int,
    device: torch.device,
    batch_size: int = 256,
) -> Tuple[np.ndarray, np.ndarray]:
    """Precomputes English teacher logits across tokenizers (e.g. WordPiece verifier-v3 -> XLM-R student)."""
    print(f"Precomputing cross-tokenizer English teacher logits from {teacher_dir} ...", flush=True)
    t0 = time.time()
    t_tok = AutoTokenizer.from_pretrained(teacher_dir)
    t_model = AutoModelForSequenceClassification.from_pretrained(teacher_dir).float().to(device).eval()
    en_indices = [i for i, flag in enumerate(is_en_flags) if flag]
    all_logits = np.zeros((len(rows), len(LABELS)), dtype=np.float32)
    has_t = np.zeros(len(rows), dtype=bool)
    with torch.no_grad():
        for start in range(0, len(en_indices), batch_size):
            idxs = en_indices[start : start + batch_size]
            a_list = [rows[i][0] for i in idxs]
            b_list = [rows[i][1] for i in idxs]
            enc = t_tok(a_list, b_list, truncation="longest_first", max_length=max_len, padding=True, return_tensors="pt")
            enc = {k: v.to(device) for k, v in enc.items()}
            logits = t_model(**enc).logits.cpu().numpy()
            for j, idx in enumerate(idxs):
                all_logits[idx] = logits[j]
                has_t[idx] = True
    del t_model
    print(f"  Precomputed {len(en_indices)} English teacher logits in {time.time()-t0:.1f}s.", flush=True)
    return all_logits, has_t


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default="~/.cache/agent-memory/models/rerank-best")
    ap.add_argument("--out", default="~/.cache/agent-memory/models/verifier-v3")
    ap.add_argument("--teacher", default=None, help="Optional same-tokenizer 5-class teacher checkpoint for KL distillation")
    ap.add_argument("--en-teacher", default=None, help="Optional cross-tokenizer English 5-class teacher (distills EN pairs only)")
    ap.add_argument("--distill-temp", type=float, default=2.0)
    ap.add_argument("--distill-alpha", type=float, default=0.5)
    ap.add_argument("--epochs", type=int, default=3)
    ap.add_argument("--batch-size", type=int, default=64)
    ap.add_argument("--lr", type=float, default=3e-5)
    ap.add_argument("--max-len", type=int, default=160)
    ap.add_argument("--squad-n", type=int, default=12000)
    ap.add_argument("--squad-neg-n", type=int, default=None, help="Optional explicit SQuADv2 unanswerable count (defaults to --squad-n)")
    ap.add_argument("--squad-para-neg-n", type=int, default=0, help="Natural SQuADv2 same-paragraph wrong-sentence absent pairs")
    ap.add_argument("--mnli-n", type=int, default=15000)
    ap.add_argument("--synth-n", type=int, default=28000)
    ap.add_argument("--bank-qa-n", type=int, default=16000, help="Pool A same-entity cross-slot QA calibration pairs")
    ap.add_argument("--multilingual", action="store_true", help="Include XNLI (es/fr/de) + multilingual ES/PT synthetic pairs")
    ap.add_argument("--xnli-per-lang", type=int, default=6000)
    ap.add_argument("--multi-synth-n", type=int, default=16000)
    ap.add_argument("--bf16-embeddings", action="store_true", help="Store word_embeddings in BF16 (halves 250k vocab disk size; 0 RSS via StFile pread)")
    ap.add_argument("--seed", type=int, default=42)
    args = ap.parse_args()

    rng = random.Random(args.seed)
    torch.manual_seed(args.seed)
    np.random.seed(args.seed)

    if args.base.startswith("~") or args.base.startswith("/") or args.base.startswith("."):
        args.base = str(Path(args.base).expanduser())
    args.out = str(Path(args.out).expanduser())
    if args.teacher:
        args.teacher = str(Path(args.teacher).expanduser())
    if args.en_teacher:
        args.en_teacher = str(Path(args.en_teacher).expanduser())

    if torch.cuda.is_available():
        device = torch.device("cuda")
    elif torch.backends.mps.is_available():
        device = torch.device("mps")
    else:
        device = torch.device("cpu")
    print(f"Device: {device} | Base: {args.base} | Out: {args.out}", flush=True)

    en_rows = (
        load_public_pairs(rng, args.squad_n, args.mnli_n, args.squad_para_neg_n, args.squad_neg_n)
        + generate_synthetic_memory_pairs(rng, args.synth_n)
        + (generate_entity_bank_qa_calibration(rng, args.bank_qa_n) if args.bank_qa_n > 0 else [])
    )
    tagged = [(a, b, y, True) for (a, b, y) in en_rows]
    if args.multilingual:
        m_rows = load_xnli_pairs(rng, ("es", "fr", "de"), args.xnli_per_lang)
        m_rows += generate_multilingual_memory_pairs(rng, args.multi_synth_n)
        tagged += [(a, b, y, False) for (a, b, y) in m_rows]
    rng.shuffle(tagged)
    split = int(len(tagged) * 0.92)
    train_tagged, val_tagged = tagged[:split], tagged[split:]
    train_rows = [(a, b, y) for (a, b, y, _) in train_tagged]
    train_is_en = [is_en for (_, _, _, is_en) in train_tagged]
    val_rows = [(a, b, y) for (a, b, y, _) in val_tagged]
    counts = [sum(1 for _, _, y in train_rows if y == c) for c in range(len(LABELS))]
    print(f"Dataset: train={len(train_rows)} val={len(val_rows)} class_counts={dict(zip(LABELS, counts))}", flush=True)
    ood_rows = generate_disjoint_supersedes_eval(random.Random(args.seed + 999))
    print(f"Disjoint OOD eval (EN): {len(ood_rows)} pairs (unseen Pool B entities/phrasings)", flush=True)
    multi_ood_rows = generate_disjoint_multilingual_eval(random.Random(args.seed + 1999)) if args.multilingual else []
    if multi_ood_rows:
        print(f"Disjoint OOD eval (ES/PT): {len(multi_ood_rows)} pairs (unseen Pool B entities/phrasings)", flush=True)

    tokenizer = AutoTokenizer.from_pretrained(args.base)
    base_cfg = AutoConfig.from_pretrained(args.base)
    prev_num_labels = getattr(base_cfg, "num_labels", 1)
    include_types = getattr(base_cfg, "type_vocab_size", 2) > 1
    cfg = AutoConfig.from_pretrained(args.base)
    cfg.num_labels = len(LABELS)
    cfg.id2label = ID2LABEL
    cfg.label2id = LABEL2ID
    model = AutoModelForSequenceClassification.from_pretrained(
        args.base, config=cfg, ignore_mismatched_sizes=True
    )
    # 4-class -> 5-class head surgery: preserve converged [absent, supports, contradicts, context_only]
    # weights when warm-starting from verifier-v2 / verifier-tiny-v2!
    if prev_num_labels == 4 and len(LABELS) == 5:
        prev = AutoModelForSequenceClassification.from_pretrained(args.base)
        with torch.no_grad():
            model.classifier.weight[:4].copy_(prev.classifier.weight[:4])
            model.classifier.bias[:4].copy_(prev.classifier.bias[:4])
            nn.init.normal_(model.classifier.weight[4], mean=0.0, std=0.02)
            model.classifier.bias[4].fill_(-0.5)
        del prev
        print("Warm-start 4->5 head surgery applied (preserved 4 converged class rows).", flush=True)
    model = model.float().to(device)
    teacher = None
    if args.teacher:
        print(f"Loading distillation teacher: {args.teacher}", flush=True)
        teacher = AutoModelForSequenceClassification.from_pretrained(args.teacher).to(device).eval()
        for p in teacher.parameters():
            p.requires_grad_(False)

    pre_t_logits, pre_has_t = None, None
    if args.en_teacher:
        pre_t_logits, pre_has_t = precompute_cross_tokenizer_teacher(
            args.en_teacher, train_rows, train_is_en, args.max_len, device
        )

    pad_id = tokenizer.pad_token_id if tokenizer.pad_token_id is not None else 0
    train_dl = DataLoader(
        PairDataset(train_rows, tokenizer, args.max_len, pre_t_logits, pre_has_t),
        batch_size=args.batch_size,
        shuffle=True,
        collate_fn=make_collate(pad_id, include_types),
        num_workers=0,
    )
    val_dl = DataLoader(
        PairDataset(val_rows, tokenizer, args.max_len),
        batch_size=args.batch_size * 2,
        shuffle=False,
        collate_fn=make_collate(pad_id, include_types),
        num_workers=0,
    )

    ood_dl = DataLoader(
        PairDataset(ood_rows, tokenizer, args.max_len),
        batch_size=args.batch_size * 2,
        shuffle=False,
        collate_fn=make_collate(pad_id, include_types),
        num_workers=0,
    )
    multi_ood_dl = (
        DataLoader(
            PairDataset(multi_ood_rows, tokenizer, args.max_len),
            batch_size=args.batch_size * 2,
            shuffle=False,
            collate_fn=make_collate(pad_id, include_types),
            num_workers=0,
        )
        if multi_ood_rows
        else None
    )

    # Balanced class weights (prevent over-abstention on unseen phrasing while keeping rare classes sharp).
    weights = torch.tensor([1.05, 1.05, 1.15, 1.25, 1.35], device=device)
    loss_fn = nn.CrossEntropyLoss(weight=weights)
    opt = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=0.01)
    total_steps = len(train_dl) * args.epochs
    sched = get_cosine_schedule_with_warmup(opt, num_warmup_steps=total_steps // 10, num_training_steps=total_steps)

    t0 = time.time()
    best_f1 = -1.0
    out_dir = Path(args.out)
    out_dir.mkdir(parents=True, exist_ok=True)

    for epoch in range(1, args.epochs + 1):
        model.train()
        running = 0.0
        for step, batch in enumerate(train_dl, 1):
            opt.zero_grad()
            batch = {k: v.to(device) for k, v in batch.items()}
            labels = batch.pop("labels")
            pre_t = batch.pop("t_logits", None)
            has_t = batch.pop("has_t", None)
            logits = model(**batch).logits
            ce_loss = loss_fn(logits, labels)
            if teacher is not None:
                with torch.no_grad():
                    t_logits = teacher(**batch).logits
                T = args.distill_temp
                kl = nn.functional.kl_div(
                    nn.functional.log_softmax(logits / T, dim=-1),
                    nn.functional.softmax(t_logits / T, dim=-1),
                    reduction="batchmean",
                ) * (T * T)
                loss = (1.0 - args.distill_alpha) * ce_loss + args.distill_alpha * kl
            elif pre_t is not None and has_t is not None and bool(has_t.any()):
                T = args.distill_temp
                kl = nn.functional.kl_div(
                    nn.functional.log_softmax(logits[has_t] / T, dim=-1),
                    nn.functional.softmax(pre_t[has_t] / T, dim=-1),
                    reduction="batchmean",
                ) * (T * T)
                en_frac = float(has_t.float().mean().item())
                w_kl = args.distill_alpha * en_frac
                loss = (1.0 - w_kl) * ce_loss + w_kl * kl
            else:
                loss = ce_loss
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            opt.step()
            sched.step()
            running += loss.item()
            if step % 150 == 0 or step == len(train_dl):
                print(
                    f"  epoch {epoch}/{args.epochs} step {step}/{len(train_dl)} "
                    f"loss={running/step:.4f} elapsed={time.time()-t0:.1f}s",
                    flush=True,
                )

        # Validation
        model.eval()
        preds, golds = [], []
        with torch.no_grad():
            for batch in val_dl:
                labels = batch.pop("labels").numpy()
                batch = {k: v.to(device) for k, v in batch.items()}
                logits = model(**batch).logits.cpu().numpy()
                preds.extend(np.argmax(logits, axis=1).tolist())
                golds.extend(labels.tolist())
        rep = classification_report(golds, preds, target_names=LABELS, output_dict=True, zero_division=0)
        macro_f1 = rep["macro avg"]["f1-score"]
        acc = rep["accuracy"]
        cm = confusion_matrix(golds, preds, labels=list(range(len(LABELS))))
        print(f"=== Epoch {epoch} Val: acc={acc:.4f} macro_f1={macro_f1:.4f} ===", flush=True)
        print(classification_report(golds, preds, target_names=LABELS, digits=4, zero_division=0), flush=True)
        print("Confusion matrix (rows=gold, cols=pred):\n", cm, flush=True)

        # Disjoint OOD Pool B check (supersedes vs contradicts vs asymmetric/orthogonal/scoped absent)
        ood_preds, ood_golds = [], []
        with torch.no_grad():
            for batch in ood_dl:
                labels = batch.pop("labels").numpy()
                batch = {k: v.to(device) for k, v in batch.items()}
                logits = model(**batch).logits.cpu().numpy()
                ood_preds.extend(np.argmax(logits, axis=1).tolist())
                ood_golds.extend(labels.tolist())
        ood_rep = classification_report(
            ood_golds, ood_preds, labels=[0, 2, 4], target_names=["absent", "contradicts", "supersedes"], output_dict=True, zero_division=0
        )
        print(
            f"  [Disjoint OOD Pool B EN] supersedes P={ood_rep['supersedes']['precision']:.4f} R={ood_rep['supersedes']['recall']:.4f} F1={ood_rep['supersedes']['f1-score']:.4f} | "
            f"contradicts F1={ood_rep['contradicts']['f1-score']:.4f} | absent F1={ood_rep['absent']['f1-score']:.4f}",
            flush=True,
        )
        multi_ood_rep = None
        if multi_ood_dl is not None:
            m_preds, m_golds = [], []
            with torch.no_grad():
                for batch in multi_ood_dl:
                    labels = batch.pop("labels").numpy()
                    batch = {k: v.to(device) for k, v in batch.items()}
                    logits = model(**batch).logits.cpu().numpy()
                    m_preds.extend(np.argmax(logits, axis=1).tolist())
                    m_golds.extend(labels.tolist())
            multi_ood_rep = classification_report(
                m_golds, m_preds, labels=[0, 2, 4], target_names=["absent", "contradicts", "supersedes"], output_dict=True, zero_division=0
            )
            print(
                f"  [Disjoint OOD Pool B ES/PT] supersedes P={multi_ood_rep['supersedes']['precision']:.4f} R={multi_ood_rep['supersedes']['recall']:.4f} F1={multi_ood_rep['supersedes']['f1-score']:.4f} | "
                f"contradicts F1={multi_ood_rep['contradicts']['f1-score']:.4f} | absent F1={multi_ood_rep['absent']['f1-score']:.4f}",
                flush=True,
            )

        if macro_f1 > best_f1:
            best_f1 = macro_f1
            # Save clean safetensors + config.json + tokenizer.json compatible with agent-memory-embed.
            model_cpu = model.to("cpu")
            state = {}
            for k, v in model_cpu.state_dict().items():
                if args.bf16_embeddings and k.endswith("word_embeddings.weight"):
                    state[k] = v.contiguous().to(torch.bfloat16)
                else:
                    state[k] = v.contiguous().to(torch.float32)
            save_file(state, str(out_dir / "model.safetensors"))
            cfg.save_pretrained(str(out_dir))
            tokenizer.save_pretrained(str(out_dir))
            # Save PyTorch parity reference samples (EN + ES + PT) for Rust parity verification.
            parity_pairs = [
                ("Where are the spare keys kept?", "The spare keys are kept inside the blue tin on the top pantry shelf."),
                ("Following the cutover, payroll-engine has moved to port 9443.", "The active port for payroll-engine is 8080."),
                ("The active port for payroll-engine is 8080.", "Following the cutover, payroll-engine has moved to port 9443."),
                ("The signed invoice states 240 euros.", "The bank voucher states 315 euros."),
                ("Tras el corte de red, payroll-engine pasó al puerto 9443.", "El puerto activo de payroll-engine es 8080."),
                ("Depois da virada de rede, payroll-engine passou para a porta 9443.", "A porta ativa do payroll-engine é 8080."),
            ]
            parity_out = []
            model_cpu.eval()
            with torch.no_grad():
                for a, b in parity_pairs:
                    enc = tokenizer(a, b, truncation="longest_first", max_length=args.max_len, return_tensors="pt")
                    if not include_types and "token_type_ids" in enc:
                        del enc["token_type_ids"]
                    probs = torch.softmax(model_cpu(**enc).logits[0], dim=-1).tolist()
                    parity_out.append({"a": a, "b": b, "probs": [round(float(x), 6) for x in probs]})
            (out_dir / "parity_samples.json").write_text(json.dumps(parity_out, indent=2, ensure_ascii=False) + "\n")
            (out_dir / "metrics.json").write_text(json.dumps({
                "epoch": epoch, "accuracy": acc, "macro_f1": macro_f1,
                "report": rep, "confusion_matrix": cm.tolist(),
                "ood_disjoint_report": ood_rep,
                "ood_multilingual_report": multi_ood_rep,
                "train_size": len(train_rows), "val_size": len(val_rows),
            }, indent=2) + "\n")
            model.to(device)
            print(f"  Saved best checkpoint -> {out_dir} (macro_f1={best_f1:.4f})", flush=True)

    print(f"DONE in {time.time()-t0:.1f}s! Best macro_f1={best_f1:.4f}", flush=True)


if __name__ == "__main__":
    main()
