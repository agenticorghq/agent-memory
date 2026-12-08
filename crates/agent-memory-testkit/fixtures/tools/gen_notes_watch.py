#!/usr/bin/env python3
"""Generate the notes and watchpoints traces of P1a A13 (interfaces §8.10, recall §9 and §14):

* traces/s07_notes_p1a.jsonl (S7): per-session note deltas, concurrent sessions, `note commit`
  applying only the caller's deltas, the `if_etag` conflict that spares the other sections, the
  per-section size limit, session-scope privacy, and the pinned NOTES of `context` (byte-identical
  text and etag in every session, a session's own delta outside it: I-10).
* traces/s11_watchpoints_p1a.jsonl (S11): `watch add|list|done`, REMINDERS in `context`, `recall`
  and `about` fired by `touched` values or a spotted entity, at most 5 at once, one-shot
  completion, the always-on watchpoint that keeps firing.

Deterministic, standard library only. `python3 tools/gen_notes_watch.py` rewrites both files;
tools/validate.py checks the committed files equal build().
"""

import json
import os

GEN = "tools/gen_notes_watch.py"
SPEC_COMMON = [
    "agent-memory-evaluation.md#4-deterministic-quality-suites",
    "agent-memory-evaluation.md#41-suite-subsets-by-phase",
    "agent-memory-interfaces.md#810-notes-and-watchpoints",
    "agent-memory-recall.md#9-context-and-identity-delivery",
]
NOTES_MAX_TOKENS = 1200  # limits.notes_max_tokens (architecture §12)


def line(obj):
    return json.dumps(obj, separators=(",", ":"), ensure_ascii=False)


def sess(name):
    return {"session": {"id": name}}


def op(op_name, agent, step_id, session, inp, expect=None, bind=None, t="op"):
    step = {"t": t}
    if t == "op":
        step["op"] = op_name
    step["id"] = step_id
    step["agent"] = agent
    if session:
        step["meta"] = sess(session)
    step["input"] = inp
    if bind:
        step["bind"] = bind
    if expect is not None:
        step["expect"] = expect
    return step


def notes():
    a = "agt_s7_notes"
    out = [{
        "t": "meta", "suite": "S7", "name": "s07_notes_p1a", "phase": "P1a", "modes": ["settle"],
        "spec": SPEC_COMMON + ["agent-memory-interfaces.md#13-interface-acceptance-tests"],
        "description": ("Notes with per-session deltas: two sessions stage into one agent section without seeing "
                        "each other; `note commit` applies only the caller's deltas, appends merge in commit "
                        "order; a stale `if_etag` conflicts for its own section only; a section past "
                        "notes_max_tokens is too_large; session-scope notes stay private; committed agent notes "
                        "are pinned in `context` with a byte-identical text and etag in every session, and a "
                        "session's own uncommitted delta is outside the pinned text (I-10)."),
        "generated_by": GEN,
    }]
    out.append({"t": "clock", "at": "2026-03-04T09:00:00.000Z"})
    out.append({"t": "agent", "create": a, "display_name": "S7 notes"})

    sc = {"scope": "agent"}
    out.append(op("note append", a, "n01_a_stages_plan", "sess-a", dict(sc, section="plan", text="step one"),
                  {"data": {"note": {"scope": "agent", "section": "plan", "staged": "step one"}}}))
    out.append(op("note append", a, "n02_b_stages_plan", "sess-b", dict(sc, section="plan", text="step two"),
                  {"data": {"note": {"scope": "agent", "section": "plan", "staged": "step two"}}}))
    out.append(op("note get", a, "n03_a_sees_only_its_delta", "sess-a", {},
                  {"data": {"notes": [{"section": "plan", "staged": "step one"}]}}, t="op"))
    out.append(op("note get", a, "n04_b_sees_only_its_delta", "sess-b", {},
                  {"data": {"notes": [{"section": "plan", "staged": "step two"}]}}))
    out.append(op("context", a, "c01_empty_notes", "sess-c", {},
                  {"data": {"pinned": {"text": {"$lacks": "NOTES"}}}}, t="context"))
    out.append(op("note commit", a, "n05_a_commits", "sess-a", {}, {"data": {"sections": 1, "conflicts": {"$len": 0}}}))
    out.append(op("note get", a, "n06_b_view_follows_the_commit", "sess-b", {},
                  {"data": {"notes": [{"section": "plan", "committed": "step one", "staged": "step one\nstep two"}]}}))
    out.append(op("context", a, "c02_notes_pinned", "sess-b", {},
                  {"etag_differs_from": "c01_empty_notes", "data": {"pinned": {"text": {"$has": "NOTES\nplan: step one"}}}},
                  bind={"pinned_text": "data.pinned.text"}, t="context"))
    out.append(op("note commit", a, "n07_b_commits", "sess-b", {}, {"data": {"sections": 1, "conflicts": {"$len": 0}}}))
    out.append(op("note get", a, "n08_c_sees_both", "sess-c", {},
                  {"data": {"notes": [{"section": "plan", "committed": "step one\nstep two"}]}}))
    out.append(op("context", a, "c03_session_a", "sess-a", {}, {}, bind={"pinned_text_a": "data.pinned.text"}, t="context"))
    out.append(op("context", a, "c04_session_c", "sess-c", {},
                  {"etag_same_as": "c03_session_a", "data": {"pinned": {"text": {"$ref": "pinned_text_a"}}}}, t="context"))
    # A session's own uncommitted delta is outside the pinned text: same etag, shown as a delta.
    out.append(op("note append", a, "n09_a_stages_more", "sess-a", dict(sc, section="todo", text="write the importer"),
                  {"data": {"note": {"section": "todo", "committed": "", "staged": "write the importer"}}}))
    out.append(op("context", a, "c05_delta_outside_pinned", "sess-a", {},
                  {"etag_same_as": "c03_session_a", "data": {"deltas": {"$has": "todo"}}}, t="context"))
    out.append(op("note clear", a, "n10_a_drops_todo", "sess-a", dict(sc, section="todo"), {}))
    out.append(op("note commit", a, "n11_a_commits_the_clear", "sess-a", {}, {"data": {"conflicts": {"$len": 0}}}))

    # A stale `set` conflicts for its own section; the other section commits.
    out.append(op("note get", a, "n12_a_reads_the_etag", "sess-a", dict(sc, section="plan"), {},
                  bind={"plan_etag": "data.notes.0.etag"}))
    out.append(op("note append", a, "n13_b_appends_again", "sess-b", dict(sc, section="plan", text="step three"), {}))
    out.append(op("note commit", a, "n14_b_commits_again", "sess-b", {}, {"data": {"sections": 1}}))
    out.append(op("note set", a, "n15_a_sets_with_the_old_etag", "sess-a",
                  dict(sc, section="plan", text="rewritten", if_etag={"$ref": "plan_etag"}), {}))
    out.append(op("note set", a, "n16_a_sets_a_new_section", "sess-a",
                  dict(sc, section="fresh", text="new section"), {}))
    out.append(op("note commit", a, "n17_a_commits_one_conflict", "sess-a", {},
                  {"data": {"sections": 1, "conflicts": ["agent:plan"]}}))
    out.append(op("note get", a, "n18_c_sees_the_outcome", "sess-c", {},
                  {"data": {"notes": {"$contains": {"section": "plan", "committed": "step one\nstep two\nstep three"}}}}))
    out.append(op("note get", a, "n19_c_sees_the_new_section", "sess-c", dict(sc, section="fresh"),
                  {"data": {"notes": [{"section": "fresh", "committed": "new section"}]}}))

    # The size limit, per section.
    out.append(op("note append", a, "n20_too_large", "sess-a",
                  dict(sc, section="big", text=" ".join(["word"] * (NOTES_MAX_TOKENS * 2))),
                  {"error": "too_large"}))
    out.append(op("note get", a, "n21_nothing_staged", "sess-a", dict(sc, section="big"),
                  {"data": {"notes": {"$len": 0}}}))

    # Session scope is private, even after a commit.
    out.append(op("note set", a, "n22_a_session_scratch", "sess-a",
                  {"scope": "session", "section": "scratch", "text": "mine"}, {}))
    out.append(op("note commit", a, "n23_a_commits_scratch", "sess-a", {}, {"data": {"sections": 1}}))
    out.append(op("note get", a, "n24_a_reads_scratch", "sess-a", {"scope": "session"},
                  {"data": {"notes": [{"scope": "session", "section": "scratch", "committed": "mine"}]}}))
    out.append(op("note get", a, "n25_b_does_not", "sess-b", {"scope": "session"},
                  {"data": {"notes": {"$len": 0}}}))
    return out


def watchpoints():
    a = "agt_s11_watch"
    out = [{
        "t": "meta", "suite": "S11", "name": "s11_watchpoints_p1a", "phase": "P1a", "modes": ["settle"],
        "spec": SPEC_COMMON + [
            "agent-memory-recall.md#14-watchpoints-and-anchors",
            "agent-memory-recall.md#22-resolving-a-named-entity-about-relations-check",
            "agent-memory-interfaces.md#83-about",
        ],
        "description": ("Watchpoints: `watch add` on a tool, a file glob or an entity (one-shot unless said "
                        "otherwise), refused without a target or for an unknown entity; REMINDERS fire in "
                        "`context`, `recall` and `about` when a `touched` value matches or the entity is spotted, "
                        "never outside the fence's pinned etag; at most 5 fire at once, oldest first; `watch done` "
                        "ends a one-shot, an always-on watchpoint keeps firing; nothing touched, nothing fires."),
        "generated_by": GEN,
    }]
    out.append({"t": "clock", "at": "2026-03-04T10:00:00.000Z"})
    out.append({"t": "agent", "create": a, "display_name": "S11 watchpoints"})
    out.append({"t": "remember", "agent": a, "label": "w_owner", "settle": True,
                "input": {"text": "Priya_Nair owns the invoice importer.",
                          "triple": {"subject": "Priya_Nair", "predicate": "OWNS", "object": "Invoice_Importer"}}})

    out.append(op("watch add", a, "w01_on_tool", "sess-w", {"text": "run the migration dry run first", "on_tool": "deploy"},
                  {"data": {"watchpoint": {"on_tool": "deploy", "one_shot": True}}}, bind={"w_tool": "data.watchpoint.ref"}))
    out.append(op("watch add", a, "w02_on_file", "sess-w",
                  {"text": "the schema file needs a changelog line", "on_file_glob": "db/**/*.sql"},
                  {"data": {"watchpoint": {"on_file_glob": "db/**/*.sql", "one_shot": True}}}))
    out.append(op("watch add", a, "w03_on_entity", "sess-w",
                  {"text": "ask Priya before changing the importer", "on_entity": "Priya_Nair", "one_shot": False},
                  {"data": {"watchpoint": {"on_entity": "Priya_Nair", "one_shot": False}}}))
    out.append(op("watch add", a, "w04_needs_a_target", "sess-w", {"text": "a watchpoint of nothing"},
                  {"error": "invalid_input"}))
    out.append(op("watch add", a, "w05_unknown_entity", "sess-w",
                  {"text": "watch a stranger", "on_entity": "Nobody_Here"}, {"error": "not_found"}))

    touched = {"tools": ["deploy"], "files": ["db/migrations/0003_add.sql"], "entities": ["Priya_Nair"]}
    ctx = {"t": "context", "agent": a, "id": "c10_all_three_fire", "meta": sess("sess-w"),
           "input": {"touched": touched},
           "expect": {"data": {"reminders": {"$has": "dry run first"}}}}
    out.append(ctx)
    out.append({"t": "context", "agent": a, "id": "c11_same_reminders_again", "meta": sess("sess-w"),
                "input": {"touched": touched},
                "expect": {"etag_same_as": "c10_all_three_fire",
                           "data": {"reminders": {"$has": "changelog line"}}}})
    out.append({"t": "context", "agent": a, "id": "c12_nothing_touched", "meta": sess("sess-w"), "input": {},
                "expect": {"etag_same_as": "c10_all_three_fire", "data": {"reminders": None}}})
    out.append({"t": "recall", "agent": a, "id": "q10_recall_tool_and_entity",
                "meta": sess("sess-w"),
                "input": {"query": "invoice importer", "touched": {"tools": ["deploy"]}, "about": ["Priya_Nair"]},
                "expect": {"data": {"text": {"$has": "REMINDERS"}}}})
    out.append({"t": "recall", "agent": a, "id": "q11_recall_leaves_the_file_one",
                "meta": sess("sess-w"),
                "input": {"query": "invoice importer", "touched": {"tools": ["deploy"]}},
                "expect": {"data": {"text": {"$lacks": "changelog line"}}}})
    out.append({"t": "about", "agent": a, "id": "b10_about_the_entity", "meta": sess("sess-w"),
                "input": {"entity": "Priya_Nair"},
                "expect": {"data": {"text": {"$has": "ask Priya"}}}})
    out.append({"t": "about", "agent": a, "id": "b11_about_has_no_tool_reminder", "meta": sess("sess-w"),
                "input": {"entity": "Priya_Nair"},
                "expect": {"data": {"text": {"$lacks": "dry run first"}}}})

    out.append(op("watch list", a, "w06_list_active", "sess-w", {}, {"data": {"watchpoints": {"$len": 3}}}))
    out.append(op("watch done", a, "w07_done_the_one_shot", "sess-w", {"ref": {"$ref": "w_tool"}},
                  {"data": {"watchpoint": {"done_at": {"$ne": None}}}}))
    out.append(op("watch list", a, "w08_list_after_done", "sess-w", {}, {"data": {"watchpoints": {"$len": 2}}}))
    out.append(op("watch list", a, "w09_list_with_done", "sess-w", {"include_done": True},
                  {"data": {"watchpoints": {"$len": 3}}}))
    out.append({"t": "context", "agent": a, "id": "c13_done_does_not_fire", "meta": sess("sess-w"),
                "input": {"touched": touched},
                "expect": {"data": {"reminders": {"$lacks": "dry run first"}}}})
    out.append({"t": "context", "agent": a, "id": "c14_always_on_keeps_firing", "meta": sess("sess-w"),
                "input": {"touched": touched},
                "expect": {"data": {"reminders": {"$has": "ask Priya"}}}})
    out.append(op("watch done", a, "w10_done_unknown", "sess-w", {"ref": "w-0000000000"}, {"error": "not_found"}))

    # At most five fire at once, oldest first.
    for i in range(8):
        out.append(op("watch add", a, "w2%d_lint_%d" % (i, i), "sess-w",
                      {"text": "lint reminder number %d" % i, "on_tool": "lint"}, {}))
    out.append({"t": "context", "agent": a, "id": "c15_at_most_five", "meta": sess("sess-w"),
                "input": {"touched": {"tools": ["lint"]}},
                "expect": {"data": {"reminders": {"$has": "number 0"}}}})
    out.append({"t": "context", "agent": a, "id": "c16_the_oldest_five", "meta": sess("sess-w"),
                "input": {"touched": {"tools": ["lint"]}},
                "expect": {"data": {"reminders": {"$lacks": "number 5"}}}})
    return out


def build():
    return {
        "s07_notes_p1a.jsonl": [line(o) for o in notes()],
        "s11_watchpoints_p1a.jsonl": [line(o) for o in watchpoints()],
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
