"""QA preparation for the engine's LongMemEval retrieval (E2), without any LLM call.

Builds the reader batches with the spike's own code (`spikes/lme-baseline/py/make_batches.py`: the
official reader template, the round expansion, top 10 rounds under the 6,000-token cap, 25 rows
per file, `manifest.json` with the token and cost estimate) from the engine's `hybrid` ranking
file, then runs the spike's dry run (`validate_pipeline.py`: templates, batch files, every prompt
parsed back into verbatim dataset turns, negative controls, the synthetic reader/judge/score run).
The spike's files are only read: the batches go to <out>/batches and the dry run's scratch
directory to <out>/data/dryrun (the validator's `C.DATA` is pointed at <out>/data, with
<out>/data/ext linked to the spike's official-code checkout for the template check). The `oracle`
and `fullctx_sample` conditions do not depend on retrieval: they are the spike's, rebuilt.

Reads untrusted data: run with `python -I`; paths are arguments.
Run: spikes/lme-baseline/.venv/bin/python -I crates/agent-memory-testkit/tools/lme_qa_prep.py \
         spikes/lme-baseline <engine out>/rankings_hybrid_turn.jsonl <qa out dir>
Prints DRY RUN PASSED and writes <qa out dir>/dry_run.json; exit code 0 = pass.
"""
import contextlib
import io
import json
import os
import pathlib
import sys


def main():
    spike = pathlib.Path(sys.argv[1]).resolve()
    ranking = pathlib.Path(sys.argv[2]).resolve()
    out = pathlib.Path(sys.argv[3]).resolve()
    out.mkdir(parents=True, exist_ok=True)
    sys.dont_write_bytecode = True  # read the spike, never write into it
    sys.path.insert(0, str(spike / "py"))
    import common as C  # noqa: E402  (the spike's trusted modules)
    import make_batches as MB  # noqa: E402
    import validate_pipeline as VP  # noqa: E402

    batches = out / "batches"
    sys.argv = ["make_batches.py", "--ranking", str(ranking), "--out", str(batches)]
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        MB.main()
    (out / "make_batches.json").write_text(buf.getvalue())
    print(buf.getvalue())

    # The dry run's scratch directory goes under <out>/data, not into the spike.
    data = out / "data"
    data.mkdir(exist_ok=True)
    ext = data / "ext"
    if not ext.exists() and (spike / "data" / "ext").exists():
        os.symlink(spike / "data" / "ext", ext)
    C.DATA = data
    sys.argv = ["validate_pipeline.py", "--batches", str(batches)]
    buf = io.StringIO()
    code = 0
    with contextlib.redirect_stdout(buf):
        try:
            VP.main()
        except SystemExit as e:
            code = int(e.code or 0)
    text = buf.getvalue()
    (out / "dry_run.txt").write_text(text)
    report = text[: text.rindex("}") + 1] if "}" in text else "{}"
    (out / "dry_run.json").write_text(report + "\n")
    print(text)
    man = json.loads((batches / "manifest.json").read_text())
    print(json.dumps({"hybrid": {k: man["conditions"]["hybrid"][k] for k in ("questions", "files", "approx_input_tokens",
                                                                          "approx_tokens_per_prompt", "est_cost_usd_one_call_per_question",
                                                                          "selection")},
                      "totals": man["totals"]}, indent=1))
    sys.exit(code)


if __name__ == "__main__":
    main()
