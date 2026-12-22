#!/usr/bin/env python3
"""Turn four histories of a blind set (JSON, see check.py) into the `scenes.rs` that the persona audit compiles.

    to_rust.py histories.json > scenes-a.rs
"""

import json
import sys
from pathlib import Path

from check import CONT, check

ORDER = (
    "name bridge sessions towns address ask_address choices ask_choice ask_compatible routine ask_routine hop ask_hop "
    "timeline_days timeline ask_timeline ambiguity ask_ambiguity conflict ask_conflict missing continuity "
    "capacity_ascii capacity_utf8 capacity_filler"
).split()


def rust(value) -> str:
    if isinstance(value, list):
        return "[" + ", ".join(map(rust, value)) + "]"
    return json.dumps(value, ensure_ascii=False)  # the same escapes as a Rust literal for plain text


def scene(history) -> str:
    fields = []
    for key in ORDER:
        value = history[key]
        if key == "missing":
            value = "[" + ", ".join(
                f"NearMiss {{text: {rust(m['text'])}, about: &{rust(m['about'])}, query: {rust(m['query'])}}}" for m in value
            ) + "]"
        elif key == "continuity":
            value = "Scenes {" + ", ".join(f"{k}: {rust(value[k])}" for k in CONT) + "}"
        else:
            value = rust(value)
        fields.append(f"{key}: {value}")
    return "Scene {" + ", ".join(fields) + "}"


if __name__ == "__main__":
    histories = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    problems = [p for h in histories for p in check(h)]
    if len(histories) != 4 or problems:
        sys.exit(f"four well-formed histories are needed: {problems}")
    # The types come from the file that the audit compiles today.
    current = Path(__file__).parents[2] / "crates/agent-memory-testkit/src/persona/audit/scenes.rs"
    types, found, _ = current.read_text(encoding="utf-8").partition("pub(super) const SCENES")
    if not found:
        sys.exit(f"{current}: no SCENES")
    print(types + "pub(super) const SCENES: [Scene; 4] = [\n" + ",\n".join(map(scene, histories)) + ",\n];")
