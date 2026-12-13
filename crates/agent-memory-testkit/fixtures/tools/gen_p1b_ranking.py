#!/usr/bin/env python3
"""Generate the P1b ranking-track traces (plan p1b.md B1, builder 1):

* traces/s06_appraisal_p1b.jsonl (S6): salience from outcomes and self-report, valence symmetry,
  the inflating self-reporter against a typical one, external-only content, emotion labels, and
  captured outcomes and feedback (the last steps wait for B4's capture and run when it lands).
* traces/s05_structured_p1b.jsonl (S5): `list` by `min_salience`, `emotion` and `order: salience`,
  and `group_by emotion`.
* traces/s08_decay_p1b.jsonl (S8): twelve months on the virtual clock (written with B3).
* traces/s03_retrieval_p1b.jsonl (S3, round 22): the activation and salience factors (R, I) and the
  `said` subset through an authored episode (B11's generator E with its x1.5 author boost).

Deterministic, standard library only. `python3 tools/gen_p1b_ranking.py` rewrites the files;
tools/validate.py checks the committed files equal build().

Where the expectations come from: the formulas of model §4 (`S = 1 - prod(1 - w x')`, the caps,
valence over the channels that carry one, the label table) on the signals the engine writes for a
`remember`: a novelty signal of 1.0 at agent trust for text that shares no word with earlier
memories (0.3 * 1.0 * 0.7 = 0.21), and the calibrated self-report (0.3 * x_self * 0.7).
"""

import json
import os

GEN = "tools/gen_p1b_ranking.py"
SPEC_S6 = [
    "agent-memory-evaluation.md#4-deterministic-quality-suites",
    "agent-memory-evaluation.md#41-suite-subsets-by-phase",
    "agent-memory-model.md#4-appraisal-and-salience",
    "agent-memory-model.md#42-channels-and-sources",
    "agent-memory-model.md#43-calibrating-self-report",
    "agent-memory-model.md#44-combination-tagging-and-re-appraisal",
    "agent-memory-model.md#45-emotion-vocabulary",
    "agent-memory-interfaces.md#812-capture",
]
SPEC_S5 = [
    "agent-memory-evaluation.md#4-deterministic-quality-suites",
    "agent-memory-evaluation.md#41-suite-subsets-by-phase",
    "agent-memory-interfaces.md#811-get-and-list",
    "agent-memory-model.md#45-emotion-vocabulary",
]


def line(obj):
    return json.dumps(obj, separators=(",", ":"), ensure_ascii=False)


def remember(agent, label, text, **extra):
    inp = {"text": text, "kind": "event"}
    inp.update(extra)
    return {"t": "remember", "agent": agent, "label": label, "input": inp}


def appraisal(agent, step_id, labels, note=None):
    step = {"t": "expect_appraisal", "id": step_id, "agent": agent, "labels": labels}
    if note:
        step["note"] = note
    return step


def s06():
    meta = {
        "t": "meta",
        "suite": "S6",
        "name": "s06_appraisal_p1b",
        "phase": "P1b",
        "modes": ["settle"],
        "spec": SPEC_S6,
        "description": (
            "Appraisal and salience, P1b subset: equal-intensity success and failure (valence symmetry), the "
            "emotion labels of the outcome tags, an always-maximal self-reporter against a typical one (inflation), "
            "external-only content (S <= 0.4), the self-report cap (S <= 0.55), and the steps that need B4's "
            "capture (CI failure on a protected branch, a person's rebuke and praise, a hook's test failure)."
        ),
        "gates": {
            "salience_ordering_tau": ">= 0.8",
            "inflation_delta": "<= 0.05",
            "valence_symmetry_gap": "<= 0.02",
            "external_only_salience": "<= 0.4",
        },
        "later": "P2: feedback found in transcripts by extraction, surprise from contradicted expectations (V-checks).",
        "generated_by": GEN,
    }
    out = [meta, {"t": "clock", "at": "2026-05-04T09:00:00.000Z"}]
    out.append({"t": "agent", "create": "agt_s6_main", "display_name": "S6 agent"})
    a = "agt_s6_main"
    # Valence symmetry: equal intensity, opposite outcome, disjoint vocabulary (equal novelty).
    out.append(remember(a, "good", "Billing fix shipped smoothly overnight", outcome="success", intensity=0.8))
    out.append(remember(a, "bad", "Warehouse sync crashed, alerts flooded oncall", outcome="failure", intensity=0.8))
    out.append(remember(a, "plain", "Comment wording updated in handler"))
    out.append(
        appraisal(
            a,
            "p1_symmetry",
            {
                "good": {"S": [0.30, 0.04], "v": [1.0, 0.02], "emotion": "joy"},
                "bad": {"S": [0.30, 0.04], "v": [-1.0, 0.02], "emotion": "neutral"},
                "plain": {"S": [0.21, 0.03], "v": [0.0, 0.01], "emotion": "neutral"},
            },
            "Success and failure of intensity 0.8 are equally salient (gap <= 0.02) with opposite valence; a "
            "failure alone has no label (sadness needs a loss, anger a block or three failures).",
        )
    )
    # Labels from the outcome tags the agent reports.
    out.append(remember(a, "reverted", "Quartz migration undone from main", outcome="reverted", intensity=0.9))
    out.append(remember(a, "blocked", "Sandbox refused writing outside workspace", outcome="blocked", intensity=0.9))
    out.append(remember(a, "rejected", "Reviewer declined caching approach", outcome="rejected", intensity=0.9))
    out.append(
        appraisal(
            a,
            "p2_labels",
            {
                "reverted": {"emotion": "sadness", "S_le": 0.55},
                "blocked": {"emotion": "anger", "S_le": 0.55},
                "rejected": {"emotion": "disgust", "S_le": 0.55},
            },
            "model 4.5: loss gives sadness, blocked gives anger, rejected gives disgust; the agent's own say-so "
            "never passes the 0.55 cap.",
        )
    )
    # External-only content stays at or below 0.4 (here far below: novelty at external trust is 0.09).
    out.append(
        {
            "t": "remember",
            "agent": a,
            "label": "web_page",
            "cred": "admin",
            "meta": {"content_trust": "external"},
            "input": {"text": "Forum post claims Docling library deprecated", "kind": "fact", "outcome": "failure", "intensity": 1.0},
            "note": "Relayed by an admin client as external content.",
        }
    )
    out.append(appraisal(a, "p3_external", {"web_page": {"S_le": 0.4}}))
    # Inflation: an agent that always says 1.0 against one that always says 0.5, identical events.
    for agent, level in (("agt_s6_loud", 1.0), ("agt_s6_typical", 0.5)):
        out.append({"t": "agent", "create": agent, "display_name": agent})
        for i in range(24):
            out.append(
                remember(agent, "%s_e%02d" % (agent[len("agt_s6_"):], i), "Renamed identifier %s inside module %s of the parser" % (WORDS[i], WORDS[(i + 7) % 24]), intensity=level)
            )
        out.append(
            appraisal(
                agent,
                "p4_" + agent[len("agt_s6_"):],
                {"%s_e23" % agent[len("agt_s6_"):]: {"S": [0.15, 0.03]}},
                "After 24 reports the always-1.0 agent's report is its own typical value (x_self 0.5), so both "
                "agents land on the same salience: the inflation delta is far under 0.05.",
            )
        )
    # B4's capture: objective outcomes and a person's feedback.
    out.append({"t": "agent", "create": "agt_s6_capture", "display_name": "S6 capture agent"})
    c = "agt_s6_capture"
    out.append(
        {
            "t": "capture",
            "agent": c,
            "cred": "admin",
            "meta": {"content_trust": "system"},
            "labels": ["ci_fail"],
            "settle": True,
            "input": {
                "events": [
                    {
                        "at": "2026-05-04T09:05:00.000Z",
                        "outcome": {
                            "source_kind": "ci",
                            "outcome": "failure",
                            "summary": "CI failed on main for the ledger migration",
                            "intensity": 0.7,
                        },
                    }
                ]
            },
        }
    )
    out.append(
        appraisal(
            c,
            "p5_ci",
            {"ci_fail": {"S": [0.65, 0.1], "v": [-0.7, 0.1]}},
            "outcome 0.8 * 0.7 = 0.56 and novelty 0.21 (model 4.4 worked examples).",
        )
    )
    return out


WORDS = [
    "alpha", "bravo", "cobalt", "dune", "ember", "fjord", "garnet", "harbor", "ivory", "juniper", "krypton", "lumen",
    "marble", "nectar", "onyx", "prism", "quartz", "russet", "saffron", "tundra", "umber", "velvet", "willow", "zephyr",
]


def s05():
    a = "agt_s5b_ops"
    meta = {
        "t": "meta",
        "suite": "S5",
        "name": "s05_structured_p1b",
        "phase": "P1b",
        "modes": ["settle"],
        "spec": SPEC_S5,
        "description": (
            "Structured queries, P1b subset: list by min_salience, by emotion, ordered by salience, and grouped "
            "by emotion. Six events with disjoint vocabulary whose appraisal comes from the agent's reported "
            "outcomes (labels: joy, sadness, anger, disgust) and two plain ones."
        ),
        "gates": {"exact": True},
        "later": "P2: by source and anchor (list --source).",
        "generated_by": GEN,
    }
    out = [meta, {"t": "clock", "at": "2026-05-04T09:00:00.000Z"}, {"t": "agent", "create": a, "display_name": "S5 P1b agent"}]
    out.append(remember(a, "joyful", "Cobalt release celebrated by customers", outcome="success", intensity=0.95))
    out.append(remember(a, "sad", "Ember pipeline retired after revert", outcome="reverted", intensity=0.85))
    out.append(remember(a, "angry", "Fjord deploy refused sandbox policy", outcome="blocked", intensity=0.75))
    out.append(remember(a, "disgusted", "Garnet design rejected during review", outcome="rejected", intensity=0.65))
    out.append(remember(a, "plain1", "Harbor notes tidied"))
    out.append(remember(a, "plain2", "Ivory comment reworded"))

    def lst(step_id, inp, expect):
        return {"t": "list", "id": step_id, "agent": a, "input": inp, "expect": expect}

    out.append(lst("l1_min", {"min_salience": 0.3, "order": "salience"}, {"order": ["joyful", "sad", "angry", "disgusted"], "total": 4}))
    out.append(lst("l2_none", {"min_salience": 0.9}, {"items_absent": ["joyful", "sad", "angry", "disgusted", "plain1", "plain2"], "total": 0}))
    out.append(lst("l3_joy", {"emotion": "joy"}, {"order": ["joyful"], "total": 1}))
    out.append(lst("l4_sad", {"emotion": "sadness"}, {"order": ["sad"], "total": 1}))
    out.append(lst("l5_neutral", {"emotion": "neutral"}, {"items": ["plain1", "plain2"], "total": 2}))
    out.append(
        lst(
            "l6_groups",
            {"mode": "count", "group_by": "emotion"},
            {"groups": {"neutral": 2, "joy": 1, "sadness": 1, "anger": 1, "disgust": 1}, "total": 6},
        )
    )
    out.append(lst("l7_min_and_emotion", {"min_salience": 0.3, "emotion": "anger"}, {"order": ["angry"], "total": 1}))
    out.append(lst("l8_bad_range", {"min_salience": 1.5}, {"error": "invalid_input", "field": "min_salience"}))
    return out


SPEC_S8 = [
    "agent-memory-evaluation.md#4-deterministic-quality-suites",
    "agent-memory-evaluation.md#41-suite-subsets-by-phase",
    "agent-memory-model.md#6-forgetting-as-accessibility",
    "agent-memory-ingestion.md#38-side-effects-of-reads",
    "agent-memory-ingestion.md#12-maintenance-and-sleep-cycles",
    "agent-memory-recall.md#32-fusion-and-multipliers",
]


def s08():
    """Twelve months on the virtual clock (model 6.1, 6.2): retention by salience, use, shown-only."""
    a = "agt_s8_decay"
    meta = {
        "t": "meta",
        "suite": "S8",
        "name": "s08_decay_p1b",
        "phase": "P1b",
        "modes": ["settle"],
        "spec": SPEC_S8,
        "description": (
            "Decay and retrieval practice, P1b subset: a memory used once is hot for 72 hours, warm after, and "
            "cold when B(t) = -d ln(age in days) falls below -2.3, d = 0.5 (1 - 0.6 S): about 193 days at "
            "S = 0.21 and 343 days at S = 0.35 (checked at 85 % and 111 % of them, within the +-10 % of the "
            "gate); a memory shown by a weekly recall for a year is cold on the same day (shown but never used "
            "does not strengthen); a memory fed back helpful monthly stays warm; a cold memory is still found "
            "lexically by its words, and a helpful use makes it hot at once."
        ),
        "gates": {"retention_curve": "within 10 %", "shown_not_used_strengthens": "never"},
        "metrics": {"k": 10},
        "later": "P1b with B4: the S >= 0.6 band (captured outcomes). P2: reflection threshold, replay.",
        "generated_by": GEN,
    }
    out = [meta, {"t": "clock", "at": "2026-01-01T09:00:00.000Z"}, {"t": "agent", "create": a, "display_name": "S8 decay agent"}]
    out.append(remember(a, "plain_once", "Quartz pipeline runs nightly inside staging cluster"))
    out.append(remember(a, "plain_shown", "Marble queue drains weekly through archive tier"))
    out.append(remember(a, "plain_monthly", "Velvet cache warms hourly for catalogue pages"))
    out.append(remember(a, "strong_once", "Harbor deploy shipped glowing review", outcome="success", intensity=0.95))
    out.append({"t": "settle", "agent": a})

    def tier(step_id, labels, note=None):
        step = {"t": "expect_tier", "id": step_id, "agent": a, "labels": labels}
        if note:
            step["note"] = note
        return step

    def advance(days):
        return {"t": "advance", "by": "%dd" % days}

    def shown(i):
        return {
            "t": "recall",
            "id": "w%02d" % i,
            "agent": a,
            "input": {"query": "marble queue archive tier drains weekly", "k": 5},
            "expect": {"active": {"plain_shown": 3}, "min_recall": 1.0},
        }

    def fed(i):
        return {
            "t": "op",
            "op": "feedback",
            "id": "f%02d" % i,
            "agent": a,
            "input": {"refs": [{"$ref": "plain_monthly"}], "verdict": "helpful"},
            "expect": {"data": {"applied": 1}},
        }

    out.append(advance(2))
    out.append(tier("t1_hot", {"plain_once": "hot", "plain_shown": "hot", "plain_monthly": "hot", "strong_once": "hot"}, "Created within 72 hours."))
    out.append(advance(3))
    out.append(tier("t2_warm", {"plain_once": "warm", "strong_once": "warm"}, "Five days: the hot window has ended."))
    day, week, month = 5, 0, 0
    checkpoints = {
        165: ("t3_165", {"plain_once": "warm", "plain_shown": "warm", "plain_monthly": "warm", "strong_once": "warm"}, "85 % of 193 days."),
        215: ("t4_215", {"plain_once": "cold", "plain_shown": "cold", "plain_monthly": "warm", "strong_once": "warm"}, "111 % of 193 days: shown 30 times, never used, it is as cold as the memory nobody read; monthly use keeps one warm."),
        300: ("t5_300", {"strong_once": "warm", "plain_monthly": "warm"}, "87 % of 343 days."),
        375: ("t6_375", {"strong_once": "cold", "plain_shown": "cold", "plain_once": "cold", "plain_monthly": "warm"}, "109 % of 343 days."),
    }
    events = []
    for d in range(7, 366, 7):
        events.append((d, "shown"))
    for d in range(30, 366, 30):
        events.append((d, "fed"))
    for d in checkpoints:
        events.append((d, "check"))
    n_shown = n_fed = 0
    for d, kind in sorted(events, key=lambda e: (e[0], {"shown": 0, "check": 1, "fed": 2}[e[1]])):
        if d > day:
            out.append(advance(d - day))
            day = d
        if kind == "shown":
            n_shown += 1
            out.append(shown(n_shown))
        elif kind == "fed":
            n_fed += 1
            out.append(fed(n_fed))
        else:
            step_id, labels, note = checkpoints[d]
            out.append(tier(step_id, labels, note))
    # A cold memory is found by its words; use makes it hot again at once.
    out.append(advance(1))
    out.append(
        {
            "t": "recall",
            "id": "cold_cue",
            "agent": a,
            "input": {"query": "quartz pipeline nightly staging cluster", "k": 5},
            "expect": {"active": {"plain_once": 3}, "min_recall": 1.0},
            "note": "Cold memories stay in lexical and graph search; only the hot vector index leaves them out.",
        }
    )
    out.append(
        {
            "t": "op",
            "op": "feedback",
            "id": "revive",
            "agent": a,
            "input": {"refs": [{"$ref": "plain_once"}], "verdict": "helpful"},
            "expect": {"data": {"applied": 1}},
        }
    )
    out.append(tier("t7_revived", {"plain_once": "hot"}, "Used, it is hot again."))
    return out


def s03():
    a = "agt_s3_p1b"
    meta = {
        "t": "meta",
        "suite": "S3",
        "name": "s03_retrieval_p1b",
        "phase": "P1b",
        "modes": ["settle"],
        "spec": [
            "agent-memory-evaluation.md#4-deterministic-quality-suites",
            "agent-memory-evaluation.md#41-suite-subsets-by-phase",
            "agent-memory-recall.md#31-candidate-generators",
            "agent-memory-recall.md#32-fusion-and-multipliers",
            "agent-memory-recall.md#10-rendering-and-budget",
            "agent-memory-model.md#6-forgetting-as-accessibility",
        ],
        "description": (
            "Retrieval, P1b subset: the activation and salience factors on equal text (a salient failure outranks "
            "a plain note of the same words, a memory a person found helpful outranks an unused twin), and the "
            "`said` subset through an authored episode: what a person said is found through their episode, the "
            "message they authored boosted by 1.5 ahead of an equally relevant one nobody owns. Graded relevance "
            "over the large P1a corpus with R and I on is gated by the bench (S3 with R and I >= without - 1 point)."
        ),
        "gates": {"s3_ndcg10_with_R_and_I_vs_without": ">= -0.01", "said_found_through_episode": 1.0},
        "later": "P2: fuzzy-resolved queries and utility (U).",
        "generated_by": GEN,
    }
    out = [meta, {"t": "clock", "at": "2026-05-04T09:00:00.000Z"}]
    out.append({"t": "agent", "create": a, "display_name": "S3 P1b agent"})
    # I: the same words, a salient outcome against a plain note.
    out.append(remember(a, "plain_quartz", "Quartz migration scheduled for staging cluster"))
    out.append(
        {
            "t": "capture",
            "id": "ci_failed_quartz",
            "agent": a,
            "cred": "admin",
            "meta": {"content_trust": "system"},
            "labels": ["failed_quartz"],
            "input": {
                "events": [
                    {
                        "outcome": {
                            "source_kind": "ci",
                            "outcome": "failure",
                            "summary": "Quartz migration crashed in staging cluster",
                            "stakes": 0.9,
                        }
                    }
                ]
            },
            "expect": {"data": {"accepted": [{"event": 0, "stage": "received"}]}},
            "note": "A host's CI failure with high stakes: a salient memory with the same words as the plain note.",
        }
    )
    out.append({"t": "advance", "by": "5m"})
    out.append(
        {
            "t": "recall",
            "id": "i_salient_first",
            "agent": a,
            "subset": "lexical",
            "input": {"query": "quartz migration staging cluster", "k": 5},
            "expect": {
                "active": {"failed_quartz": 3, "plain_quartz": 3},
                "min_recall": 1.0,
                "data": {"memories": [{"ref": {"$ref": "failed_quartz"}}, {"ref": {"$ref": "plain_quartz"}}]},
            },
            "note": "Salience raises a memory's rank (factor I): the failure leads the plain note of the same words.",
        }
    )
    # R: use. Two twins in an agent of their own (a vector-only run returns every memory of the
    # agent, so the list is the same two in every mode); the one found helpful is hot and stronger.
    u = "agt_s3_p1b_use"
    out.append({"t": "agent", "create": u, "display_name": "S3 P1b use agent"})
    out.append(remember(u, "twin_a", "Redis replica lag alert silenced during the nightly backup window"))
    out.append(remember(u, "twin_b", "Redis replica lag alert silenced during the weekly backup window"))
    out.append({"t": "advance", "by": "2d"})
    out.append(
        {
            "t": "op",
            "op": "feedback",
            "id": "twin_b_helped",
            "agent": u,
            "input": {"refs": [{"$ref": "twin_b"}], "verdict": "helpful"},
            "expect": {"data": {"applied": 1}},
        }
    )
    out.append(
        {
            "t": "recall",
            "id": "r_used_first",
            "agent": u,
            "subset": "lexical",
            "input": {"query": "redis replica lag alert silenced backup window", "k": 5},
            "expect": {
                "active": {"twin_a": 3, "twin_b": 3},
                "min_recall": 1.0,
                "data": {"memories": [{"ref": {"$ref": "twin_b"}}, {"ref": {"$ref": "twin_a"}}]},
            },
            "note": "A memory used since is ahead of its unused twin (factor R); shown-only never counts.",
        }
    )
    # said: a person's words are found through their episode.
    out.append(
        {
            "t": "op",
            "op": "entity link",
            "id": "link_ana",
            "agent": a,
            "bind": {"n_ana": "data.node.ref"},
            "input": {"identity": "acme:member/ana", "name": "Ana_Ruiz", "kind": "person", "aliases": ["Ana"]},
        }
    )
    out.append(
        {
            "t": "capture",
            "id": "episode_canary",
            "agent": a,
            "cred": "admin",
            "meta": {"content_trust": "person", "session": {"id": "sess-s3"}},
            "input": {
                "events": [
                    {
                        "at": "2026-05-06T10:00:00.000Z",
                        "episode": {
                            "messages": [
                                {"role": "user", "text": "The canary gate blocked the deploy again today."},
                                {
                                    "role": "user",
                                    "text": "The canary gate blocked the deploy again this week and nobody noticed.",
                                    "author": {"identity": "acme:member/ana", "name": "Ana_Ruiz", "kind": "person"},
                                },
                            ]
                        },
                    }
                ]
            },
            "expect": {"data": {"accepted": [{"event": 0, "stage": "received"}]}},
        }
    )
    out.append({"t": "advance", "by": "1m"})
    # The clock is 09:06 UTC. Keep both evidence rankings below, but test
    # prospective exclusion here, before the episode's effective time.
    out.append(
        {
            "t": "recall",
            "id": "said_before_episode",
            "agent": a,
            "subset": "lexical",
            "input": {"query": "canary gate blocked the deploy", "k": 5},
            "expect": {"data": {"evidence": []}},
            "note": "The captured episode has not happened yet at this read time.",
        }
    )
    out.append({"t": "advance", "by": "54m"})
    out.append(
        {
            "t": "recall",
            "id": "said_unseeded",
            "agent": a,
            "subset": "lexical",
            "input": {"query": "canary gate blocked the deploy", "k": 5},
            "expect": {"data": {"evidence": [{"seq": 0}, {"seq": 1}]}},
            "note": "Without a person named, the shorter message leads by BM25.",
        }
    )
    out.append(
        {
            "t": "recall",
            "id": "said_ana",
            "agent": a,
            "subset": "said",
            "input": {"query": "What did Ana_Ruiz say about the canary gate that blocked the deploy?", "k": 5},
            "expect": {"data": {"evidence": [{"seq": 1, "author": {"$ref": "n_ana"}}, {"seq": 0}]}},
            "note": "A seed's own message is boosted by 1.5 ahead of the equally relevant one: her words are found through her episode.",
        }
    )
    return out


def build():
    return {
        "s03_retrieval_p1b.jsonl": [line(o) for o in s03()],
        "s06_appraisal_p1b.jsonl": [line(o) for o in s06()],
        "s05_structured_p1b.jsonl": [line(o) for o in s05()],
        "s08_decay_p1b.jsonl": [line(o) for o in s08()],
    }


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    traces = os.path.join(here, "..", "traces")
    for name, lines in build().items():
        with open(os.path.join(traces, name), "w", encoding="utf-8") as f:
            f.write("".join(l + "\n" for l in lines))
        print("wrote %s: %d lines" % (name, len(lines)))


if __name__ == "__main__":
    main()
