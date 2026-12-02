"""Prompt reader and answer writer for the reader and judge sub-agents (stdlib only).

A sub-agent never opens a batch file directly. It loops:
  python3 -I py/agent_io.py next <batch.jsonl>               # next unanswered item, page 1
  python3 -I py/agent_io.py show <batch.jsonl> <id> <page>   # further pages of that prompt
  python3 -I py/agent_io.py put <batch.jsonl> <id> <<'END_OF_ANSWER_7F3A'
  <answer text, or yes/no for a judge batch>
  END_OF_ANSWER_7F3A
Each `put` writes one part file atomically (temp file + rename) under <out>/<name>.parts/; when the
batch's last part is written, <out>/<name>.jsonl is assembled atomically. So an interrupted run
loses at most the item being answered, and any agent can resume a batch with `next`.

Batches under batches/ are reader batches: output dir answers/, rows {question_id, answer}.
Batches under judge_batches/ are judge batches: output dir judged/ (or --out judged_run2 for a
second, independent judge run), rows {question_id, label} with label "yes" or "no".
Pages are at most PAGE_CHARS characters, so one page fits in a tool result.

Other commands:
  python3 -I py/agent_io.py collect <batch.jsonl> [--out DIR]   # assemble from parts if complete
  python3 -I py/agent_io.py progress <batch.jsonl> [--out DIR]  # answered / total, next ids
"""
import argparse
import json
import os
import pathlib
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import common as C  # noqa: E402

PAGE_CHARS = 20000


def kind_of(batch):
    return "judge" if pathlib.Path(batch).resolve().parent.name.startswith("judge_batches") else "reader"


def default_out(batch):
    b = pathlib.Path(batch).resolve()
    return b.parent.parent / ("judged" if kind_of(batch) == "judge" else "answers")


def load_batch(batch):
    rows = C.read_jsonl(batch)
    ids = [r["question_id"] for r in rows]
    if len(ids) != len(set(ids)):
        sys.exit(f"duplicate question ids in {batch}")
    return rows


def parts_dir(out, batch):
    return pathlib.Path(out) / (pathlib.Path(batch).stem + ".parts")


def field(batch):
    return "label" if kind_of(batch) == "judge" else "answer"


def valid_value(batch, v):
    if not isinstance(v, str) or not v.strip():
        return False
    return v in ("yes", "no") if kind_of(batch) == "judge" else True


def read_part(path, qid, batch):
    try:
        d = json.loads(pathlib.Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if not isinstance(d, dict) or d.get("question_id") != qid or not valid_value(batch, d.get(field(batch))):
        return None
    return d


def done_ids(batch, out):
    """Ids with a valid part (or present in a valid assembled file)."""
    rows = load_batch(batch)
    final = pathlib.Path(out) / (pathlib.Path(batch).stem + ".jsonl")
    if final.exists():
        try:
            got = {r["question_id"] for r in C.read_jsonl(final) if valid_value(batch, r.get(field(batch)))}
            if got == {r["question_id"] for r in rows}:
                return got
        except (ValueError, KeyError):
            pass
    pd = parts_dir(out, batch)
    return {r["question_id"] for r in rows if read_part(pd / f"{r['question_id']}.json", r["question_id"], batch)}


def pages(prompt):
    return [prompt[i:i + PAGE_CHARS] for i in range(0, len(prompt), PAGE_CHARS)] or [""]


def show(row, page):
    ps = pages(row["prompt"])
    if not 1 <= page <= len(ps):
        sys.exit(f"page {page} out of range 1..{len(ps)}")
    print(f"=== question_id={row['question_id']} page={page}/{len(ps)} chars={len(row['prompt'])} ===")
    sys.stdout.write(ps[page - 1])
    print(f"\n=== end of page {page}/{len(ps)}" + (" (prompt complete) ===" if page == len(ps) else f"; next: show {row['question_id']} {page + 1} ==="))


def collect(batch, out, quiet=False):
    rows = load_batch(batch)
    pd = parts_dir(out, batch)
    got = []
    for r in rows:
        d = read_part(pd / f"{r['question_id']}.json", r["question_id"], batch)
        if d is None:
            if not quiet:
                print(f"incomplete: {r['question_id']} has no valid part")
            return False
        got.append({"question_id": r["question_id"], field(batch): d[field(batch)]})
    C.write_jsonl(pathlib.Path(out) / (pathlib.Path(batch).stem + ".jsonl"), got)
    if not quiet:
        print(f"assembled {pathlib.Path(out) / (pathlib.Path(batch).stem + '.jsonl')} ({len(got)} rows)")
    return True


def put_value(batch, qid, v, out, rows=None):
    """Validates and saves one answer/label atomically; assembles the batch file when complete.
    Returns (error or None, items saved, assembled?)."""
    rows = rows if rows is not None else load_batch(batch)
    if qid not in {r["question_id"] for r in rows}:
        return f"unknown question_id {qid}", 0, False
    v = v.strip()
    if kind_of(batch) == "judge":
        v = v.lower().strip(" .\"'")
    if not valid_value(batch, v):
        return ("label must be yes or no" if kind_of(batch) == "judge" else "empty answer"), 0, False
    C.atomic_write(parts_dir(out, batch) / f"{qid}.json", json.dumps({"question_id": qid, field(batch): v}, ensure_ascii=False) + "\n")
    done = done_ids(batch, out)
    assembled = len(done) == len(rows) and collect(batch, out, quiet=True)
    return None, len(done), assembled


def main():
    global PAGE_CHARS
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["next", "show", "put", "collect", "progress"])
    ap.add_argument("batch")
    ap.add_argument("qid", nargs="?")
    ap.add_argument("page", nargs="?", type=int, default=1)
    ap.add_argument("--out")
    ap.add_argument("--value", help="answer/label text instead of stdin")
    ap.add_argument("--page-chars", type=int, default=20000, help="characters per page (raise it if the harness allows larger tool outputs)")
    a = ap.parse_args()
    PAGE_CHARS = a.page_chars
    out = pathlib.Path(a.out) if a.out else default_out(a.batch)
    rows = load_batch(a.batch)
    by_id = {r["question_id"]: r for r in rows}
    if a.cmd == "next":
        done = done_ids(a.batch, out)
        todo = [r for r in rows if r["question_id"] not in done]
        if not todo:
            collect(a.batch, out, quiet=True)
            print(f"ALL_DONE {pathlib.Path(a.batch).stem}: {len(rows)}/{len(rows)} saved")
            return
        print(f"[{len(done)}/{len(rows)} saved in this batch; {len(todo)} to go]")
        show(todo[0], 1)
    elif a.cmd == "show":
        if a.qid not in by_id:
            sys.exit(f"unknown question_id {a.qid}")
        show(by_id[a.qid], a.page)
    elif a.cmd == "put":
        if a.qid not in by_id:
            sys.exit(f"unknown question_id {a.qid}")
        v = a.value if a.value is not None else sys.stdin.read()
        err, n_done, assembled = put_value(a.batch, a.qid, v, out, rows)
        if err:
            sys.exit("rejected: " + err)
        print(f"saved {a.qid}; {n_done}/{len(rows)} saved in this batch")
        if assembled:
            print(f"ALL_DONE {pathlib.Path(a.batch).stem}: wrote {out / (pathlib.Path(a.batch).stem + '.jsonl')}")
    elif a.cmd == "collect":
        sys.exit(0 if collect(a.batch, out) else 1)
    elif a.cmd == "progress":
        done = done_ids(a.batch, out)
        todo = [r["question_id"] for r in rows if r["question_id"] not in done]
        print(json.dumps({"batch": pathlib.Path(a.batch).stem, "saved": len(done), "total": len(rows), "todo": todo}))


if __name__ == "__main__":
    main()
