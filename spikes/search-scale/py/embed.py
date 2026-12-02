"""Embed a JSONL corpus with granite-embedding-97m-multilingual-r2 (ONNX f32, onnxruntime).

CLS pooling + L2 normalisation, no prefixes, truncation at 512 tokens: the same pipeline as the
S-2 reference (spikes/embed-candle/py/reference.py), whose ort f32 vectors match
sentence-transformers at cosine 1.000000.

Output: row-major float32, N x 384, in input order. Work is done in chunks of CHUNK rows (sorted by
token length inside a chunk to keep padding small) and appended, so an interrupted run resumes at
the last complete chunk.

Run: .venv/bin/python -I py/embed.py <model_dir> <in.jsonl> <out.f32> [--threads 4] [--shard k/K]
     .venv/bin/python -I py/embed.py <model_dir> --check <inputs.json> <ref.f32>
"""
import argparse
import json
import os
import pathlib
import sys
import time

import numpy as np
import onnxruntime as ort
from tokenizers import Tokenizer

DIMS = 384
MAX_TOKENS = 512
PAD_ID = 179935
CHUNK = 20000
BATCH_TOKENS = 2048  # padded tokens per ORT call (best for 1 thread per process)
MAX_BATCH = 256


def load(model_dir, threads):
    tok = Tokenizer.from_file(str(model_dir / "tokenizer.json"))
    tok.enable_truncation(MAX_TOKENS)
    tok.no_padding()
    so = ort.SessionOptions()
    so.intra_op_num_threads = threads
    so.inter_op_num_threads = 1
    so.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
    sess = ort.InferenceSession(str(model_dir / "onnx" / "model.onnx"), so,
                                providers=["CPUExecutionProvider"])
    return tok, sess


def embed_ids(sess, ids_list):
    """ids_list: list of token-id lists. Returns float32 (n, 384), unit norm, same order."""
    n = len(ids_list)
    out = np.empty((n, DIMS), dtype=np.float32)
    order = sorted(range(n), key=lambda i: len(ids_list[i]))
    i = 0
    while i < n:
        j = i + 1  # at least one row; grow while the padded batch stays under BATCH_TOKENS
        while j < n and (j - i) < MAX_BATCH and len(ids_list[order[j]]) * (j - i + 1) <= BATCH_TOKENS:
            j += 1
        batch = order[i:j]
        width = len(ids_list[batch[-1]])
        a = np.full((len(batch), width), PAD_ID, dtype=np.int64)
        m = np.zeros((len(batch), width), dtype=np.int64)
        for r, k in enumerate(batch):
            x = ids_list[k]
            a[r, :len(x)] = x
            m[r, :len(x)] = 1
        h = sess.run(None, {"input_ids": a, "attention_mask": m})[0][:, 0, :]
        h = h / np.linalg.norm(h, axis=1, keepdims=True)
        out[batch] = h.astype(np.float32)
        i = j
    return out


def check(args):
    tok, sess = load(pathlib.Path(args.model), args.threads)
    texts = [x["text"] for x in json.loads(pathlib.Path(args.check).read_text(encoding="utf-8"))]
    ref = np.fromfile(args.ref, dtype=np.float32).reshape(-1, DIMS)
    ids = [e.ids for e in tok.encode_batch(texts)]
    print("first/last special ids:", ids[1][0], ids[1][-1])
    e = embed_ids(sess, ids)
    c = (e * ref).sum(1)
    print(f"vs reference: n={len(texts)} min cos {c.min():.7f} mean {c.mean():.7f}")


def run(args):
    model = pathlib.Path(args.model)
    tok, sess = load(model, args.threads)
    rows = []
    with open(args.inp, encoding="utf-8") as f:
        for line in f:
            rows.append(json.loads(line)[args.field])
            if args.limit and len(rows) >= args.limit:
                break
    if args.shard:
        k, kk = map(int, args.shard.split("/"))
        rows = rows[k::kk]
    n = len(rows)
    out = pathlib.Path(args.out)
    done = out.stat().st_size // (DIMS * 4) if out.exists() else 0
    done -= done % CHUNK if done < n else 0
    if done:
        with open(out, "r+b") as f:
            f.truncate(done * DIMS * 4)
    print(f"{n} texts, resuming at {done}", flush=True)
    t0 = time.time()
    toks = 0
    with open(out, "ab") as f:
        for s in range(done, n, CHUNK):
            chunk = rows[s:s + CHUNK]
            ids = [e.ids for e in tok.encode_batch(chunk)]
            toks += sum(map(len, ids))
            e = embed_ids(sess, ids)
            f.write(e.tobytes())
            f.flush()
            el = time.time() - t0
            k = s + len(chunk) - done
            rate = k / el
            print(f"{s + len(chunk)}/{n}  {rate:.0f} texts/s  {toks / el:.0f} tok/s  "
                  f"mean {toks / k:.1f} tok  eta {(n - s - len(chunk)) / rate / 60:.1f} min  "
                  f"load {os.getloadavg()[0]:.2f}", flush=True)
    print(f"done in {time.time() - t0:.0f} s", flush=True)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("model")
    p.add_argument("inp", nargs="?")
    p.add_argument("out", nargs="?")
    p.add_argument("--field", default="text")
    p.add_argument("--threads", type=int, default=4)
    p.add_argument("--limit", type=int, default=0)
    p.add_argument("--shard", help="k/K: only rows with index %% K == k (merge with py/merge.py)")
    p.add_argument("--check")
    p.add_argument("--ref")
    args = p.parse_args()
    if args.check:
        check(args)
    else:
        run(args)


if __name__ == "__main__":
    sys.exit(main())
