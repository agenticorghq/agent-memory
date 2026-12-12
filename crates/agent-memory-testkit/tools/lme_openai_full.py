"""Full LongMemEval-S QA run over the OpenAI API: reader then official GPT-4o judge. Resumable.

usage: run.py reader --prompts d12k_p1.jsonl --model gpt-5-mini --out dir
       run.py judge  --out dir
       run.py score  --out dir
Answers go to <out>/answers.jsonl, judge labels to <out>/judged.jsonl, usage to <out>/usage.jsonl.
The key comes from OPENAI_API_KEY or is injected by the network proxy; it is never written.
"""
import argparse, concurrent.futures as cf, json, os, pathlib, sys, threading, time
from collections import Counter, defaultdict
import openai

sys.path.insert(0, "/home/user/agent-memory/spikes/lme-baseline/py")
from templates import judge_prompt  # official evaluate_qa.py templates, verbatim

DATA = "/home/user/agent-memory/spikes/lme-baseline/data/raw/lme/longmemeval_s_cleaned.json"
JUDGE = "gpt-4o-2024-08-06"   # evaluate_qa.py model_zoo['gpt-4o']
LOCK = threading.Lock()


def load(p):
    p = pathlib.Path(p)
    return [json.loads(l) for l in p.open()] if p.exists() else []


def call(client, model, prompt, kind):
    kw = dict(model=model, messages=[{"role": "user", "content": prompt}])
    if model.startswith(("gpt-5", "gpt-6")):
        kw["max_completion_tokens"] = 32000
        kw["reasoning_effort"] = "medium"   # gpt-5-mini's default, which Mastra ran
    else:
        kw.update(temperature=0, max_tokens=10 if kind == "judge" else 800)  # official settings
    for a in range(6):
        try:
            r = client.chat.completions.create(**kw)
            return (r.choices[0].message.content or "").strip(), r.choices[0].finish_reason, r.usage
        except (openai.RateLimitError, openai.APIConnectionError, openai.InternalServerError, openai.APITimeoutError) as e:
            last = e
            time.sleep(15 * (a + 1))
    raise last


def run(rows, kind, model, out, workers):
    out.mkdir(parents=True, exist_ok=True)
    fn = out / ("answers.jsonl" if kind == "reader" else "judged.jsonl")
    done = {r["question_id"] for r in load(fn)}
    todo = [r for r in rows if r["question_id"] not in done]
    print(f"{kind} {model}: {len(todo)} to do, {len(done)} done", flush=True)
    client = openai.OpenAI(api_key=os.environ.get("OPENAI_API_KEY", "injected-by-proxy"), max_retries=2, timeout=900)
    with fn.open("a") as f, (out / "usage.jsonl").open("a") as uf, cf.ThreadPoolExecutor(workers) as ex:
        futs = {ex.submit(call, client, model, r["prompt"], kind): r for r in todo}
        for i, fu in enumerate(cf.as_completed(futs), 1):
            r = futs[fu]
            try:
                text, stop, u = fu.result()
            except Exception as e:
                print(f"  {r['question_id']}: failed {type(e).__name__}: {e}", flush=True)
                continue
            rec = {"question_id": r["question_id"], "stop": stop}
            if kind == "judge":
                rec["label"] = "yes" in text.lower()   # official rule
                rec["raw"] = text
            else:
                rec["hypothesis"] = text
            det = getattr(u, "completion_tokens_details", None)
            with LOCK:
                f.write(json.dumps(rec) + "\n"); f.flush()
                uf.write(json.dumps({"kind": kind, "model": model, "qid": r["question_id"], "in": u.prompt_tokens,
                                     "out": u.completion_tokens,
                                     "reasoning": getattr(det, "reasoning_tokens", 0) if det else 0}) + "\n"); uf.flush()
            if i % 25 == 0:
                print(f"  {i}/{len(todo)}", flush=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("kind", choices=["reader", "judge", "score"])
    ap.add_argument("--prompts")
    ap.add_argument("--model")
    ap.add_argument("--out", required=True)
    ap.add_argument("--workers", type=int, default=16)
    ap.add_argument("--limit", type=int, default=0)
    a = ap.parse_args()
    out = pathlib.Path(a.out)
    data = {q["question_id"]: q for q in json.load(open(DATA))}
    if a.kind == "reader":
        rows = load(a.prompts)
        for r in rows:  # the packed prompt must end with this dataset question
            q = data[r["question_id"]]
            assert r["prompt"].endswith(f"Question: {q['question']}\nAnswer (step by step):"), r["question_id"]
        run(rows[: a.limit] if a.limit else rows, "reader", a.model, out, a.workers)
    elif a.kind == "judge":
        rows = []
        for h in load(out / "answers.jsonl"):
            q = data[h["question_id"]]
            rows.append({"question_id": q["question_id"], "prompt": judge_prompt(
                q["question_type"], q["question"], q["answer"], h["hypothesis"], "_abs" in q["question_id"])})
        run(rows, "judge", JUDGE, out, a.workers)
    else:
        lab = {r["question_id"]: r["label"] for r in load(out / "judged.jsonl")}
        tot, ok = Counter(), Counter()
        for qid, q in data.items():
            for t in [q["question_type"]] + (["(abstention subset)"] if "_abs" in qid else []):
                tot[t] += 1
                ok[t] += bool(lab.get(qid))
        res = {"judged": len(lab), "correct": sum(lab.values()), "accuracy": sum(lab.values()) / len(data),
               "by_type": {t: {"n": tot[t], "correct": ok[t], "missed": tot[t] - ok[t]} for t in sorted(tot)}}
        cost = defaultdict(lambda: [0, 0])
        for u in load(out / "usage.jsonl"):
            cost[u["model"]][0] += u["in"]; cost[u["model"]][1] += u["out"]
        res["tokens"] = {m: {"in": v[0], "out": v[1]} for m, v in cost.items()}
        print(json.dumps(res, indent=1))
        (out / "score.json").write_text(json.dumps(res, indent=1))


if __name__ == "__main__":
    main()
