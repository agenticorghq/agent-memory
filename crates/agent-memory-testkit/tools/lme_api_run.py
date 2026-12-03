"""LongMemEval QA runner over the Anthropic API (reader or judge), resumable.

Reads reader batches (batches/<cond>_NN.jsonl) or judge batches (judge_batches/<cond>_NN.jsonl)
under --root, calls the model once per item, and saves each result with the spike's agent_io
(atomic part files; a batch file is assembled when its last item arrives). Items already saved
are skipped, so an interrupted run resumes. Token usage goes to usage_<kind>.jsonl.

Providers: anthropic (key from ANTHROPIC_API_KEY) or openai (key from OPENAI_API_KEY, or injected by
a proxy). Keys are never written to disk by this script. --out picks the output directory (for example
judged_gpt4o for a second, independent judge run).
"""
import argparse
import concurrent.futures as cf
import glob
import json
import os
import pathlib
import sys
import threading
import time

import anthropic

try:
    import openai
except ImportError:  # only needed for --provider openai
    openai = None

sys.path.insert(0, "/home/user/agent-memory/spikes/lme-baseline/py")
import agent_io as A  # noqa: E402

LOCK = threading.Lock()


def out_dir(b, args):
    return pathlib.Path(args.root) / args.out if args.out else A.default_out(b)


def items(root, kind, conds, limit, args):
    sub = "batches" if kind == "reader" else "judge_batches"
    out = []
    for cond in conds:
        for b in sorted(glob.glob(str(root / sub / f"{cond}_[0-9][0-9].jsonl"))):
            rows = A.load_batch(b)
            done = A.done_ids(b, out_dir(b, args))
            out += [(b, rows, r) for r in rows if r["question_id"] not in done]
    return out[:limit] if limit else out


class _Usage:
    def __init__(self, i, o):
        self.input_tokens, self.output_tokens, self.cache_read_input_tokens = i, o, 0


class _Resp:
    def __init__(self, stop, usage):
        self.stop_reason, self.usage = stop, usage


def call(client, args, prompt):
    if args.provider == "openai":
        # the official LongMemEval runners: temperature 0; the judge uses max_tokens 10
        r = client.chat.completions.create(model=args.model, temperature=0, max_tokens=args.max_tokens,
                                           messages=[{"role": "user", "content": prompt}])
        text = (r.choices[0].message.content or "").strip()
        stop = "refusal" if getattr(r.choices[0].message, "refusal", None) else r.choices[0].finish_reason
        return _Resp(stop, _Usage(r.usage.prompt_tokens, r.usage.completion_tokens)), text
    kw = dict(model=args.model, max_tokens=args.max_tokens, messages=[{"role": "user", "content": prompt}])
    if args.effort:
        kw["output_config"] = {"effort": args.effort}
    if args.max_tokens > 16000:
        with client.messages.stream(**kw) as s:
            r = s.get_final_message()
    else:
        r = client.messages.create(**kw)
    text = "".join(b.text for b in r.content if b.type == "text").strip()
    return r, text


def work(client, args, kind, b, rows, row, usage_f):
    qid = row["question_id"]
    for attempt in range(4):
        try:
            r, text = call(client, args, row["prompt"])
            break
        except Exception as e:  # rate limits, connection and server errors of either SDK
            if not any(k in type(e).__name__ for k in ("RateLimit", "Connection", "InternalServer", "Timeout")):
                raise
            time.sleep(10 * (attempt + 1))
            last = e
    else:
        return qid, f"failed: {last}"
    if r.stop_reason == "refusal":
        value = "no" if kind == "judge" else "I cannot answer this question."
    elif kind == "judge":
        value = "yes" if "yes" in text.lower() else "no"   # the official evaluate_qa.py rule
    else:
        value = text or "I cannot answer this question."
    out = out_dir(b, args)
    err, n_done, _ = A.put_value(b, qid, value, out, rows)
    u = r.usage
    rec = {"qid": qid, "batch": pathlib.Path(b).stem, "stop": r.stop_reason, "in": u.input_tokens, "out": u.output_tokens,
           "cache_read": getattr(u, "cache_read_input_tokens", 0) or 0, "err": err}
    with LOCK:
        usage_f.write(json.dumps(rec) + "\n")
        usage_f.flush()
    return qid, err or "saved"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default="/home/user/lme-e2/qa")
    ap.add_argument("--kind", choices=["reader", "judge"], default="reader")
    ap.add_argument("--conds", default="hybrid")
    ap.add_argument("--model", default="claude-haiku-5-5")
    ap.add_argument("--effort", default="low")
    ap.add_argument("--max-tokens", type=int, default=8000)
    ap.add_argument("--workers", type=int, default=8)
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--provider", choices=["anthropic", "openai"], default="anthropic")
    ap.add_argument("--out", help="output directory name under --root (default: answers/ or judged/)")
    ap.add_argument("--tag", default="", help="suffix for the usage log name")
    args = ap.parse_args()
    root = pathlib.Path(args.root)
    if args.provider == "openai" and args.effort == "low":
        args.effort = None
    todo = items(root, args.kind, args.conds.split(","), args.limit, args)
    print(f"{args.kind}: {len(todo)} items to do ({args.conds})", flush=True)
    client = (openai.OpenAI(max_retries=3, timeout=600) if args.provider == "openai"
              else anthropic.Anthropic(max_retries=3, timeout=600))
    ok = fail = 0
    with open(root / f"usage_{args.kind}{args.tag}.jsonl", "a") as uf, cf.ThreadPoolExecutor(args.workers) as ex:
        futs = [ex.submit(work, client, args, args.kind, b, rows, r, uf) for b, rows, r in todo]
        for i, f in enumerate(cf.as_completed(futs), 1):
            qid, status = f.result()
            if status == "saved":
                ok += 1
            else:
                fail += 1
                print(f"  {qid}: {status}", flush=True)
            if i % 50 == 0:
                print(f"  {i}/{len(todo)} done ({ok} saved, {fail} failed)", flush=True)
    print(f"finished: {ok} saved, {fail} failed", flush=True)


if __name__ == "__main__":
    main()
