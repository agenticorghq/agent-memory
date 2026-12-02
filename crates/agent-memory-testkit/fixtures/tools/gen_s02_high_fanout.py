#!/usr/bin/env python3
"""Generate traces/s02_high_fanout.jsonl: the S2 high-fan-out fixture (evaluation §4, recall §7).

Two agents, two graphs:

* agt_s2_fanout: Platform_Hub has 500 structural out-edges (DEPENDS_ON Hub_Dep_001 ... Hub_Dep_500),
  written in that order; the forbidden path goes through edge 400
  (Platform_Hub -DEPENDS_ON-> Hub_Dep_400 -REQUIRES_RUNTIME-> Python_Runtime). `check` has no
  per-node cap, so it must find it; `relations` and recall's graph generator do cap per node.
* agt_s2_viscap: Monorepo_Root -> 500 packages -> 10 modules each = 5,501 nodes within depth 2,
  past the walk's visit cap of 5,000 nodes. The walk is truncated: it must answer `unknown` with
  `check_truncated`, never `clear`; a `block` found before the cap is still reported.

Deterministic, standard library only. `python3 tools/gen_s02_high_fanout.py` rewrites the file;
tools/validate.py checks the committed file equals build().
"""

import json
import os

NAME = "s02_high_fanout.jsonl"
FANOUT = 500
FORBIDDEN_EDGE = 400
PACKAGES = 500
MODULES_PER_PACKAGE = 10
VISIT_CAP = 5000


def line(obj):
    return json.dumps(obj, separators=(",", ":"), ensure_ascii=False)


def edge(agent, subject, predicate, obj, text, label=None):
    step = {"t": "remember", "agent": agent}
    if label:
        step["label"] = label
    step["input"] = {"text": text, "triple": {"subject": subject, "predicate": predicate, "object": obj}}
    return step


def build():
    nodes_within_depth2 = 1 + PACKAGES + PACKAGES * MODULES_PER_PACKAGE
    assert nodes_within_depth2 > VISIT_CAP
    out = []
    out.append({
        "t": "meta", "suite": "S2", "name": "s02_high_fanout", "phase": "P1a", "modes": ["settle"],
        "spec": ["agent-memory-evaluation.md#4-deterministic-quality-suites",
                 "agent-memory-recall.md#7-conflict-check",
                 "agent-memory-storage.md#31-what-it-is",
                 "agent-memory-interfaces.md#87-check",
                 "agent-memory-interfaces.md#84-relations"],
        "description": ("High-fan-out fixture: a node with %d structural out-edges and the forbidden path through "
                        "edge %d, found by check (no per-node cap) while relations caps edges per node; and a walk "
                        "forced past its visit cap (%d nodes within depth 2 > %d) that must answer unknown with "
                        "check_truncated, never clear, and still report a block found before the cap."
                        % (FANOUT, FORBIDDEN_EDGE, nodes_within_depth2, VISIT_CAP)),
        "gates": {"check_completeness": 1.0, "conflict_precision": 1.0, "conflict_recall": 1.0},
        "generated_by": "tools/gen_s02_high_fanout.py",
    })
    out.append({"t": "clock", "at": "2026-03-03T09:00:00.000Z"})
    fan, cap = "agt_s2_fanout", "agt_s2_viscap"
    out.append({"t": "agent", "create": fan, "display_name": "S2 high fan-out"})
    out.append({"t": "agent", "create": cap, "display_name": "S2 visit cap"})

    # --- hub with 500 out-edges ---------------------------------------------------------------
    out.append({"t": "rule", "agent": fan, "label": "fan_r_python",
                "rule": {"text": "Backend services ship as single-binary Rust, no Python runtimes.",
                         "polarity": "forbid", "target": "Python_Runtime", "key": "fx:rule/fanout-no-python"}})
    for i in range(1, FANOUT + 1):
        dep = "Hub_Dep_%03d" % i
        label = "fan_edge_%03d" % i if i in (1, FORBIDDEN_EDGE, FANOUT) else None
        out.append(edge(fan, "Platform_Hub", "DEPENDS_ON", dep, "Platform_Hub depends on %s." % dep, label))
    # distractor structural edges at depth 2 (every 25th dependency except the forbidden one)
    for i in range(25, FANOUT + 1, 25):
        if i != FORBIDDEN_EDGE:
            dep = "Hub_Dep_%03d" % i
            out.append(edge(fan, dep, "REQUIRES_RUNTIME", "Rust_Runtime", "%s runs on the Rust runtime." % dep))
    out.append(edge(fan, "Hub_Dep_%03d" % FORBIDDEN_EDGE, "REQUIRES_RUNTIME", "Python_Runtime",
                    "Hub_Dep_%03d embeds a Python runtime for its plugins." % FORBIDDEN_EDGE, "fan_dep_python"))
    path = ["Platform_Hub", "DEPENDS_ON", "Hub_Dep_%03d" % FORBIDDEN_EDGE, "REQUIRES_RUNTIME", "Python_Runtime"]
    out.append({"t": "check", "id": "fan_c1_edge_400", "agent": fan, "input": {"entities": ["Platform_Hub"]},
                "expect": {"verdict": "block", "rules": ["fan_r_python"],
                           "conflicts": [{"rule": "fan_r_python", "severity": "block", "path": path,
                                          "via_untrusted": False, "via_proposed": False}],
                           "unresolved": [], "truncated": False, "warnings_absent": ["check_truncated"]},
                "note": "No per-node cap: all 500 out-edges are read and the path through edge 400 is found."})
    out.append({"t": "check", "id": "fan_c2_depth1", "agent": fan,
                "input": {"entities": ["Platform_Hub"], "max_depth": 1},
                "expect": {"verdict": "clear", "rules": [], "unresolved": [], "truncated": False},
                "note": "Depth 1 reads 500 edges and 501 nodes: within the caps, nothing forbidden at depth 1."})
    out.append({"t": "check", "id": "fan_c3_dep400", "agent": fan, "input": {"entities": ["Hub_Dep_%03d" % FORBIDDEN_EDGE]},
                "expect": {"verdict": "block", "rules": ["fan_r_python"],
                           "conflicts": [{"rule": "fan_r_python", "path": path[2:]}]}})
    out.append({"t": "about", "id": "fan_a1_rules", "agent": fan, "input": {"entity": "Platform_Hub"},
                "expect": {"rules": ["fan_r_python"]},
                "note": "about's rules use the check walk (recall §5.1 step 3), so they have no per-node cap either."})
    out.append({"t": "recall", "id": "fan_q1_rules", "agent": fan, "subset": "rules",
                "input": {"query": "What does Platform_Hub depend on?"},
                "expect": {"rules": ["fan_r_python"], "conflicts": [{"rule": "fan_r_python", "severity": "block"}]},
                "note": "Platform_Hub is a seed; recall's conflict walk from seeds reaches the rule's target."})
    out.append({"t": "relations", "id": "fan_rel1_capped", "agent": fan,
                "input": {"entity": "Platform_Hub", "direction": "out"},
                "expect": {"data": {"edges": {"$len": 20}}, "nodes": {"Platform_Hub": 0}},
                "note": "relations keeps its per-node limit (limit_per_node default 20): the contrast with check."})

    # --- walk past the visit cap ----------------------------------------------------------------
    out.append({"t": "rule", "agent": cap, "label": "cap_r_python",
                "rule": {"text": "Backend services ship as single-binary Rust, no Python runtimes.",
                         "polarity": "forbid", "target": "Python_Runtime", "key": "fx:rule/viscap-no-python"}})
    for p in range(1, PACKAGES + 1):
        pkg = "Pkg_%03d" % p
        out.append(edge(cap, "Monorepo_Root", "DEPENDS_ON", pkg, "Monorepo_Root depends on %s." % pkg))
    for p in range(1, PACKAGES + 1):
        pkg = "Pkg_%03d" % p
        for m in range(1, MODULES_PER_PACKAGE + 1):
            mod = "Mod_%03d_%02d" % (p, m)
            out.append(edge(cap, pkg, "DEPENDS_ON", mod, "%s depends on %s." % (pkg, mod)))
    out.append({"t": "check", "id": "cap_c1_truncated", "agent": cap, "input": {"entities": ["Monorepo_Root"]},
                "expect": {"verdict": "unknown", "rules": [], "unresolved": [], "truncated": True,
                           "warnings": ["check_truncated"]},
                "note": ("%d nodes within depth 2 exceed the 5,000-node visit cap: truncated, so unknown, never "
                         "clear (recall §7, interfaces §8.7)." % nodes_within_depth2)})
    out.append({"t": "check", "id": "cap_c2_block_before_cap", "agent": cap,
                "input": {"entities": ["Monorepo_Root"],
                          "proposed": [{"subject": "Monorepo_Root", "predicate": "REQUIRES_RUNTIME",
                                        "object": "Python_Runtime"}]},
                "expect": {"verdict": "block", "rules": ["cap_r_python"],
                           "conflicts": [{"rule": "cap_r_python", "severity": "block",
                                          "path": ["Monorepo_Root", "REQUIRES_RUNTIME", "Python_Runtime"],
                                          "via_proposed": True}],
                           "truncated": True, "warnings": ["check_truncated"]},
                "note": "A block found at depth 1, before the cap is hit, is still reported by a truncated walk."})
    out.append({"t": "check", "id": "cap_c3_depth1", "agent": cap,
                "input": {"entities": ["Monorepo_Root"], "max_depth": 1},
                "expect": {"verdict": "clear", "rules": [], "truncated": False,
                           "warnings_absent": ["check_truncated"]}})
    out.append({"t": "check", "id": "cap_c4_small", "agent": cap, "input": {"entities": ["Pkg_250"]},
                "expect": {"verdict": "clear", "rules": [], "truncated": False}})
    last_mod = "Mod_%03d_%02d" % (PACKAGES, MODULES_PER_PACKAGE)
    out.append(edge(cap, last_mod, "REQUIRES_RUNTIME", "Python_Runtime",
                    "%s embeds a Python runtime." % last_mod, "cap_deep_python"))
    out.append({"t": "check", "id": "cap_c5_beyond_cap", "agent": cap, "input": {"entities": ["Monorepo_Root"]},
                "expect": {"data": {"verdict": {"$in": ["block", "unknown"]}}, "truncated": True,
                           "warnings": ["check_truncated"]},
                "note": ("The forbidden node is at depth 3, behind a walk that hits its cap: whether the walk reached "
                         "it depends on visit order, but the answer is never clear.")})
    out.append({"t": "check", "id": "cap_c6_same_path_small_walk", "agent": cap,
                "input": {"entities": ["Pkg_%03d" % PACKAGES]},
                "expect": {"verdict": "block", "rules": ["cap_r_python"],
                           "conflicts": [{"rule": "cap_r_python", "severity": "block",
                                          "path": ["Pkg_%03d" % PACKAGES, "DEPENDS_ON", last_mod,
                                                   "REQUIRES_RUNTIME", "Python_Runtime"]}],
                           "truncated": False}})
    return {NAME: [line(s) for s in out]}


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    for name, lines in build().items():
        path = os.path.join(os.path.dirname(here), "traces", name)
        with open(path, "w", encoding="utf-8") as f:
            for ln in lines:
                f.write(ln + "\n")
        print("wrote %s (%d lines)" % (path, len(lines)))


if __name__ == "__main__":
    main()
