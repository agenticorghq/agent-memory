"""Cross-encoder rerank of the engine's LongMemEval rankings (round 28 prototype, free).

For each question of a rankings file (`rankings_<cond>_turn.jsonl`, official turn ids, best first),
scores (question, user turn) for the top N with a cross-encoder on onnxruntime (CPU) and writes the
scores, so fusions can be tried without scoring again:

    python -I rerank.py <spike dir> <model dir> <rankings.jsonl> <out scores.jsonl> [--top 50] [--max-len 512]

`<model dir>` holds `tokenizer.json` and `onnx/model.onnx`. The output rows are
{"question_id", "ranked": [top N ids, engine order], "scores": [cross-encoder logits]}.
Reads untrusted data (the dataset): run with `python -I`.
"""
import argparse
import json
import pathlib
import sys
import time

import numpy as np
import onnxruntime as ort
from tokenizers import Tokenizer


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("spike")
    ap.add_argument("model")
    ap.add_argument("rankings")
    ap.add_argument("out")
    ap.add_argument("--top", type=int, default=50)
    ap.add_argument("--max-len", type=int, default=512)
    ap.add_argument("--threads", type=int, default=4)
    a = ap.parse_args()
    sys.path.insert(0, str(pathlib.Path(a.spike).resolve() / "py"))
    import common as C  # noqa: E402

    model = pathlib.Path(a.model)
    tok = Tokenizer.from_file(str(model / "tokenizer.json"))
    tok.enable_truncation(max_length=a.max_len, strategy="only_second")
    so = ort.SessionOptions()
    so.intra_op_num_threads = a.threads
    sess = ort.InferenceSession(str(model / "onnx" / "model.onnx"), so, providers=["CPUExecutionProvider"])
    names = [i.name for i in sess.get_inputs()]
    S = {q["question_id"]: q for q in C.load_json(C.RAW / C.FILES["s"][0])}
    done = set()
    outp = pathlib.Path(a.out)
    if outp.exists():
        done = {json.loads(l)["question_id"] for l in outp.open()}
    t0, n = time.time(), 0
    with outp.open("a") as out:
        for line in open(a.rankings):
            r = json.loads(line)
            qid = r["question_id"]
            if qid in done:
                continue
            q = S[qid]
            text = {}
            for sid, s in zip(q["haystack_session_ids"], q["haystack_sessions"]):
                users = [t for t in s if t["role"] == "user"]
                for (_, cid), t in zip(C.official_turn_ids(sid, s), users):
                    text[cid] = t["content"]
            top = [c for c in r["ranked"] if c in text][: a.top]
            scores = []
            for b in range(0, len(top), 16):
                part = top[b:b + 16]
                enc = tok.encode_batch([(q["question"], text[c]) for c in part])
                L = max(len(e.ids) for e in enc)
                pad = lambda xs, v=0: [x + [v] * (L - len(x)) for x in xs]
                feed = {"input_ids": np.array(pad([e.ids for e in enc]), dtype=np.int64),
                        "attention_mask": np.array(pad([e.attention_mask for e in enc]), dtype=np.int64)}
                if "token_type_ids" in names:
                    feed["token_type_ids"] = np.array(pad([e.type_ids for e in enc]), dtype=np.int64)
                logits = sess.run(None, {k: v for k, v in feed.items() if k in names})[0]
                scores += [float(x) for x in np.asarray(logits).reshape(len(part), -1)[:, 0]]
            out.write(json.dumps({"question_id": qid, "ranked": top, "scores": scores}) + "\n")
            out.flush()
            n += 1
            if n % 25 == 0:
                print(f"{n} questions, {time.time() - t0:.0f} s", flush=True)
    print(f"done: {n} questions in {time.time() - t0:.0f} s")


if __name__ == "__main__":
    main()
