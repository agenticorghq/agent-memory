"""Embed a JSONL text corpus with granite-embedding-97m-multilingual-r2 (ONNX f32, onnxruntime).

The S-2/S-6 pipeline: CLS pooling + L2 normalisation, no prefixes, truncation at 512 tokens
(spikes/embed-candle/py/reference.py: ort f32 matches sentence-transformers at cosine 1.000000).
Output: row-major little-endian float32, N x 384, in input order.

Run (with the embed-candle venv, which has onnxruntime + tokenizers):
  ../embed-candle/.venv/bin/python -I py/embed.py ../embed-candle/models/granite <in.jsonl> <field> <out.f32> [--limit N] [--threads 4]
"""
import argparse, json, pathlib, sys, time
import numpy as np
import onnxruntime as ort
from tokenizers import Tokenizer

DIMS, MAX_TOKENS = 384, 512
BATCH_TOKENS, MAX_BATCH = 4096, 256

def main():
    p = argparse.ArgumentParser()
    p.add_argument("model"); p.add_argument("inp"); p.add_argument("field"); p.add_argument("out")
    p.add_argument("--limit", type=int, default=0); p.add_argument("--threads", type=int, default=4)
    a = p.parse_args()
    m = pathlib.Path(a.model)
    tok = Tokenizer.from_file(str(m / "tokenizer.json"))
    tok.enable_truncation(MAX_TOKENS); tok.no_padding()
    pad = tok.token_to_id("<|endoftext|>")  # 179935, as S-6 (PAD_ID)
    so = ort.SessionOptions(); so.intra_op_num_threads = a.threads; so.inter_op_num_threads = 1
    so.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
    sess = ort.InferenceSession(str(m / "onnx" / "model.onnx"), so, providers=["CPUExecutionProvider"])
    texts = []
    with open(a.inp, encoding="utf-8") as f:
        for line in f:
            texts.append(json.loads(line)[a.field])
            if a.limit and len(texts) >= a.limit:
                break
    t0 = time.time()
    ids = [e.ids for e in tok.encode_batch(texts)]
    print(f"{len(texts)} texts, mean tokens {sum(map(len, ids)) / len(ids):.1f}, pad id {pad}", flush=True)
    out = np.empty((len(ids), DIMS), dtype=np.float32)
    order = sorted(range(len(ids)), key=lambda i: len(ids[i]))
    i, done = 0, 0
    while i < len(order):
        j = i + 1
        while j < len(order) and (j - i) < MAX_BATCH and len(ids[order[j]]) * (j - i + 1) <= BATCH_TOKENS:
            j += 1
        batch = order[i:j]
        w = len(ids[batch[-1]])
        x = np.full((len(batch), w), pad, dtype=np.int64); am = np.zeros((len(batch), w), dtype=np.int64)
        for r, k in enumerate(batch):
            x[r, :len(ids[k])] = ids[k]; am[r, :len(ids[k])] = 1
        h = sess.run(None, {"input_ids": x, "attention_mask": am})[0][:, 0, :]
        out[batch] = (h / np.linalg.norm(h, axis=1, keepdims=True)).astype(np.float32)
        done += len(batch); i = j
        if done // 10000 != (done - len(batch)) // 10000:
            print(f"{done} embedded, {done / (time.time() - t0):.0f}/s", flush=True)
    out.tofile(a.out)
    print(f"wrote {a.out} {out.shape} in {time.time() - t0:.0f} s", flush=True)

if __name__ == "__main__":
    main()
