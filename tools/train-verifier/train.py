#!/usr/bin/env python3
"""Train a dedicated 22M-param MiniLM-L6-H384 4-class Memory Semantic Verifier.

Classes:
  0 = absent        (passage does not answer query / missing attribute / wrong entity/scope/day;
                     or two passages do NOT contradict each other)
  1 = supports      (passage directly answers query, supplies a required multi-hop/temporal
                     endpoint, or entails the hypothesis)
  2 = contradicts   (two passages assert incompatible claims about the same subject/slot/event)
  3 = context_only  (related background discussion, not a grounded direct answer)

Zero-leakage guarantee: uses ONLY public HF datasets (rajpurkar/squad_v2, nyu-mll/multi_nli)
plus programmatic synthetic memory-relation examples from a disjoint vocabulary. Never reads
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

LABELS = ["absent", "supports", "contradicts", "context_only"]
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


def load_public_pairs(rng: random.Random, squad_n: int = 12000, mnli_n: int = 15000) -> List[Tuple[str, str, int]]:
    pairs: List[Tuple[str, str, int]] = []

    print("Loading rajpurkar/squad_v2 ...", flush=True)
    sq = load_dataset("rajpurkar/squad_v2", split="train")
    pos_sq, neg_sq = [], []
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
        else:
            if len(neg_sq) < squad_n * 2:
                sent = best_overlap_sentence(q, ctx)
                if len(sent) >= 15:
                    neg_sq.append((q, sent, 0))
    rng.shuffle(pos_sq)
    rng.shuffle(neg_sq)
    pairs.extend(pos_sq[:squad_n])
    pairs.extend(neg_sq[:squad_n])
    print(f"  squad_v2: +{min(len(pos_sq), squad_n)} supports, +{min(len(neg_sq), squad_n)} absent", flush=True)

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
            "conflict", "conflict", "ambiguity", "ambiguity",
            "multihop", "multihop", "offer", "context_only", "context_only",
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
            fact_cur = f"The clerk updated {p1}'s directory entry after relocating to {c2} on {d.isoformat()}."
            fact_old = f"{p1} listed {c1} as home on the original member card."
            q = rng.choice([
                f"Which city is recorded as {p1}'s home on the directory?",
                f"What town does the member register list for {p1}?",
                f"Where does {p1} currently live?",
            ])
            out.append((q, fact_cur, 1))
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
            ])
            out.append((q, ev_a, 1))
            out.append((q, ev_b, 1))
            # Unrelated third event -> absent
            (c_past, _, _) = rng.choice(activities)
            if c_past not in (a_past, b_past):
                ev_c = f"[Event {rel1} ({d1.isoformat()}) | Today {today.isoformat()}] {p2} {c_past}."
                out.append((q, ev_c, 0))

        elif kind == "temporal_yesterday":
            (a_past, _, _), (b_past, _, _) = rng.sample(activities, 2)
            d_old = base_date + dt.timedelta(days=rng.randint(1, 120))
            d_yest = d_old + dt.timedelta(days=rng.randint(3, 12))
            today = d_yest + dt.timedelta(days=1)
            ago_old = (today - d_old).days
            ev_yest = f"[Event yesterday ({d_yest.isoformat()}) | Today {today.isoformat()}] {p1} {b_past}."
            ev_old = f"[Event {ago_old} days ago ({d_old.isoformat()}) | Today {today.isoformat()}] {p1} {a_past}."
            q = rng.choice([
                f"What milestone did {p1} complete yesterday?",
                f"What work did {p1} finish yesterday?",
                f"What did {p1} work on yesterday?",
                f"What happened yesterday for {p1}?",
            ])
            out.append((q, ev_yest, 1))
            out.append((q, ev_old, 0))  # Older day is NOT yesterday!

        elif kind == "conflict":
            n1 = rng.randint(12, 400)
            n2 = n1 + rng.randint(15, 120)
            unit = rng.choice(["euros", "dollars", "meters", "degrees Celsius", "liters", "hours"])
            doc1 = rng.choice(["signed warehouse invoice", "field captain's signed inspection report", "signed workshop release slip"])
            doc2 = rng.choice(["independently signed bank voucher", "range engineer's signed audit record", "independently signed checkout tally"])
            ctype = rng.choice(["num", "bool", "antonym"])
            if ctype == "num":
                s1 = f"The {doc1} for {p1}'s shipment states a total of {n1} {unit}."
                s2 = f"The {doc2} for {p1}'s same shipment states a total of {n2} {unit}."
                q = f"What was the total in {unit} for {p1}'s shipment?"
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

    rng.shuffle(out)
    return out[:n_total]


class PairDataset(Dataset):
    def __init__(self, rows: List[Tuple[str, str, int]], tokenizer, max_len: int = 160):
        self.rows = rows
        self.tokenizer = tokenizer
        self.max_len = max_len

    def __len__(self) -> int:
        return len(self.rows)

    def __getitem__(self, idx: int):
        a, b, y = self.rows[idx]
        enc = self.tokenizer(a, b, truncation="longest_first", max_length=self.max_len, padding=False)
        enc["labels"] = y
        return enc


def make_collate(pad_id: int):
    def collate(batch):
        max_len = max(len(x["input_ids"]) for x in batch)
        ids, mask, types, labels = [], [], [], []
        for x in batch:
            n = len(x["input_ids"])
            pad = max_len - n
            ids.append(x["input_ids"] + [pad_id] * pad)
            mask.append(x["attention_mask"] + [0] * pad)
            t = x.get("token_type_ids", [0] * n)
            types.append(t + [0] * pad)
            labels.append(x["labels"])
        return {
            "input_ids": torch.tensor(ids, dtype=torch.long),
            "attention_mask": torch.tensor(mask, dtype=torch.long),
            "token_type_ids": torch.tensor(types, dtype=torch.long),
            "labels": torch.tensor(labels, dtype=torch.long),
        }
    return collate


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default="~/.cache/agent-memory/models/rerank-best")
    ap.add_argument("--out", default="~/.cache/agent-memory/models/verifier-v2")
    ap.add_argument("--teacher", default=None, help="Optional larger 4-class teacher checkpoint for KL distillation")
    ap.add_argument("--distill-temp", type=float, default=2.0)
    ap.add_argument("--distill-alpha", type=float, default=0.5)
    ap.add_argument("--epochs", type=int, default=3)
    ap.add_argument("--batch-size", type=int, default=64)
    ap.add_argument("--lr", type=float, default=3e-5)
    ap.add_argument("--max-len", type=int, default=160)
    ap.add_argument("--squad-n", type=int, default=12000)
    ap.add_argument("--mnli-n", type=int, default=15000)
    ap.add_argument("--synth-n", type=int, default=14000)
    ap.add_argument("--seed", type=int, default=42)
    args = ap.parse_args()

    rng = random.Random(args.seed)
    torch.manual_seed(args.seed)
    np.random.seed(args.seed)

    args.base = str(Path(args.base).expanduser())
    args.out = str(Path(args.out).expanduser())
    if args.teacher:
        args.teacher = str(Path(args.teacher).expanduser())

    if torch.cuda.is_available():
        device = torch.device("cuda")
    elif torch.backends.mps.is_available():
        device = torch.device("mps")
    else:
        device = torch.device("cpu")
    print(f"Device: {device} | Base: {args.base} | Out: {args.out}", flush=True)

    rows = load_public_pairs(rng, args.squad_n, args.mnli_n) + generate_synthetic_memory_pairs(rng, args.synth_n)
    rng.shuffle(rows)
    split = int(len(rows) * 0.92)
    train_rows, val_rows = rows[:split], rows[split:]
    counts = [sum(1 for _, _, y in train_rows if y == c) for c in range(4)]
    print(f"Dataset: train={len(train_rows)} val={len(val_rows)} class_counts={dict(zip(LABELS, counts))}", flush=True)

    tokenizer = AutoTokenizer.from_pretrained(args.base)
    cfg = AutoConfig.from_pretrained(args.base)
    cfg.num_labels = 4
    cfg.id2label = ID2LABEL
    cfg.label2id = LABEL2ID
    model = AutoModelForSequenceClassification.from_pretrained(
        args.base, config=cfg, ignore_mismatched_sizes=True
    ).to(device)
    teacher = None
    if args.teacher:
        print(f"Loading distillation teacher: {args.teacher}", flush=True)
        teacher = AutoModelForSequenceClassification.from_pretrained(args.teacher).to(device).eval()
        for p in teacher.parameters():
            p.requires_grad_(False)

    train_dl = DataLoader(
        PairDataset(train_rows, tokenizer, args.max_len),
        batch_size=args.batch_size,
        shuffle=True,
        collate_fn=make_collate(tokenizer.pad_token_id or 0),
        num_workers=0,
    )
    val_dl = DataLoader(
        PairDataset(val_rows, tokenizer, args.max_len),
        batch_size=args.batch_size * 2,
        shuffle=False,
        collate_fn=make_collate(tokenizer.pad_token_id or 0),
        num_workers=0,
    )

    # Slight extra weight on class 0 (absent) to minimize false-positive unsupported returns.
    weights = torch.tensor([1.20, 1.00, 1.10, 1.25], device=device)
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
        cm = confusion_matrix(golds, preds, labels=[0, 1, 2, 3])
        print(f"=== Epoch {epoch} Val: acc={acc:.4f} macro_f1={macro_f1:.4f} ===", flush=True)
        print(classification_report(golds, preds, target_names=LABELS, digits=4, zero_division=0), flush=True)
        print("Confusion matrix (rows=gold, cols=pred):\n", cm, flush=True)

        if macro_f1 > best_f1:
            best_f1 = macro_f1
            # Save clean F32 safetensors + config.json + tokenizer.json compatible with agent-memory-embed.
            model_cpu = model.to("cpu")
            state = {k: v.contiguous().to(torch.float32) for k, v in model_cpu.state_dict().items()}
            save_file(state, str(out_dir / "model.safetensors"))
            cfg.save_pretrained(str(out_dir))
            tokenizer.save_pretrained(str(out_dir))
            (out_dir / "metrics.json").write_text(json.dumps({
                "epoch": epoch, "accuracy": acc, "macro_f1": macro_f1,
                "report": rep, "confusion_matrix": cm.tolist(),
                "train_size": len(train_rows), "val_size": len(val_rows),
            }, indent=2) + "\n")
            model.to(device)
            print(f"  Saved best checkpoint -> {out_dir} (macro_f1={best_f1:.4f})", flush=True)

    print(f"DONE in {time.time()-t0:.1f}s! Best macro_f1={best_f1:.4f}", flush=True)


if __name__ == "__main__":
    main()
