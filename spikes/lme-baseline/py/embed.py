"""Embed a JSONL corpus with granite-embedding-97m-multilingual-r2 (ONNX f32, onnxruntime).

Adapted from spikes/search-scale/py/embed.py (S-6): CLS pooling, L2 normalisation, no prefixes,
truncation at 512 tokens; ort f32 matches sentence-transformers at cosine 0.9999998 (S-2, S-6).

Output: row-major float32, N x 384, in input order. Work is done in chunks of CHUNK rows (sorted by
token length inside a chunk to keep padding small) and appended, so an interrupted run resumes at
the last complete chunk. `--shard k/K` embeds rows k, k+K, ... (merge with `--merge`).

Run: .venv/bin/python -I py/embed.py <model_dir> <in.jsonl> <out.f32> [--threads 1] [--shard k/K]
     .venv/bin/python -I py/embed.py <model_dir> <in.jsonl> --count       (token statistics only)
     .venv/bin/python -I py/embed.py --merge <out.f32> K                  (interleave K shards)
     .venv/bin/python -I py/embed.py <model_dir> --check <inputs.json> <ref.f32>
"""
import argparse
import json
import os
import pathlib
import sys
import time

import numpy as np

DIMS = 384
MAX_TOKENS = 512
PAD_ID = 179935
CHUNK = 5000
BATCH_TOKENS = 2048  # padded tokens per ORT call (best for 1 thread per process, S-6)
MAX_BATCH = 256


def load(model_dir, threads):
    import onnxruntime as ort
    from tokenizers import Tokenizer
    tok = Tokenizer.from_file(str(model_dir / "tokenizer.json"))
    tok.enable_truncation(MAX_TOKENS)
    tok.no_padding()
    if threads == 0:
        return tok, None
    so = ort.SessionOptions()
    so.intra_op_num_threads = threads
    so.inter_op_num_threads = 1
    so.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
    sess = ort.InferenceSession(str(model_dir / "onnx" / "model.onnx"), so, providers=["CPUExecutionProvider"])
    return tok, sess


def embed_ids(sess, ids_list):
    """ids_list: list of token-id lists. Returns float32 (n, 384), unit norm, same order."""
    n = len(ids_list)
    out = np.empty((n, DIMS), dtype=np.float32)
    order = sorted(range(n), key=lambda i: len(ids_list[i]))
    i = 0
    while i < n:
        j = i + 1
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


def read_rows(path, field):
    rows = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            rows.append(json.loads(line)[field])
    return rows


def count(args):
    tok, _ = load(pathlib.Path(args.model), 0)
    rows = read_rows(args.inp, args.field)
    lens = []
    for s in range(0, len(rows), 20000):
        lens += [len(e.ids) for e in tok.encode_batch(rows[s:s + 20000])]
    a = np.array(lens)
    tok.no_truncation()
    full = []
    for s in range(0, len(rows), 20000):
        full += [len(e.ids) for e in tok.encode_batch(rows[s:s + 20000])]
    b = np.array(full)
    print(json.dumps({"rows": len(a), "tokens_truncated": int(a.sum()), "tokens_untruncated": int(b.sum()),
                      "mean": round(float(a.mean()), 1), "p50": int(np.percentile(a, 50)), "p90": int(np.percentile(a, 90)),
                      "truncated_rows": int((b > MAX_TOKENS).sum()), "sum_sq_tokens_1e6": round(float((a.astype(float) ** 2).sum()) / 1e6, 1)}))


def check(args):
    tok, sess = load(pathlib.Path(args.model), args.threads)
    texts = [x["text"] for x in json.loads(pathlib.Path(args.check).read_text(encoding="utf-8"))]
    ref = np.fromfile(args.ref, dtype=np.float32).reshape(-1, DIMS)
    e = embed_ids(sess, [e.ids for e in tok.encode_batch(texts)])
    c = (e * ref).sum(1)
    print(f"vs reference: n={len(texts)} min cos {c.min():.7f} mean {c.mean():.7f}")


def merge(out, k):
    parts = [np.fromfile(f"{out}.{i}", dtype=np.float32).reshape(-1, DIMS) for i in range(k)]
    n = sum(len(p) for p in parts)
    m = np.empty((n, DIMS), dtype=np.float32)
    for i, p in enumerate(parts):
        m[i::k] = p
    m.tofile(out)
    print("merged", out, m.shape, "norm min/max", float(np.linalg.norm(m, axis=1).min()), float(np.linalg.norm(m, axis=1).max()))


def run(args):
    tok, sess = load(pathlib.Path(args.model), args.threads)
    rows = read_rows(args.inp, args.field)
    if args.shard:
        k, kk = map(int, args.shard.split("/"))
        rows = rows[k::kk]
    n = len(rows)
    out = pathlib.Path(args.out)
    done = out.stat().st_size // (DIMS * 4) if out.exists() else 0
    if done < n:
        done -= done % CHUNK
    if out.exists():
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
            print(f"{s + len(chunk)}/{n}  {rate:.1f} texts/s  {toks / el:.0f} tok/s  mean {toks / k:.1f} tok  "
                  f"eta {(n - s - len(chunk)) / rate / 60:.1f} min  load {os.getloadavg()[0]:.2f}", flush=True)
    print(f"done in {time.time() - t0:.0f} s", flush=True)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("model", nargs="?")
    p.add_argument("inp", nargs="?")
    p.add_argument("out", nargs="?")
    p.add_argument("--field", default="text")
    p.add_argument("--threads", type=int, default=1)
    p.add_argument("--shard")
    p.add_argument("--count", action="store_true")
    p.add_argument("--check")
    p.add_argument("--ref")
    p.add_argument("--merge", nargs=2, metavar=("OUT", "K"))
    args = p.parse_args()
    if args.merge:
        merge(args.merge[0], int(args.merge[1]))
    elif args.check:
        check(args)
    elif args.count:
        count(args)
    else:
        run(args)


if __name__ == "__main__":
    sys.exit(main())
