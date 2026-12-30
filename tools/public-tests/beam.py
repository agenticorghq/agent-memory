"""Unpacks the chats of BEAM, as `agent-memory-bench beam` reads them.

    python3 -m venv ~/venv && ~/venv/bin/pip install pyarrow
    ~/venv/bin/python -I tools/public-tests/beam.py <data/100K-00000-of-00001.parquet> <folder>/chats/100K

The data is CC BY-SA 4.0: keep it outside this repository, and never train on it.
"""

import ast
import json
import pathlib
import sys

import pyarrow.parquet


def main():
    source, out = sys.argv[1], pathlib.Path(sys.argv[2])
    for row in pyarrow.parquet.read_table(source, columns=["conversation_id", "chat", "probing_questions"]).to_pylist():
        questions = row["probing_questions"]
        try:
            questions = json.loads(questions)
        except ValueError:
            # Most are written as Python prints them.
            questions = ast.literal_eval(questions)
        # The number becomes the name of a folder.
        folder = out / str(int(row["conversation_id"]))
        (folder / "probing_questions").mkdir(parents=True, exist_ok=True)
        (folder / "chat.json").write_text(json.dumps(row["chat"]))
        (folder / "probing_questions" / "probing_questions.json").write_text(json.dumps(questions))


if __name__ == "__main__":
    main()
