"""Reference embeddings for inputs.json.

- sentence-transformers (PyTorch, CPU, float32), max_seq_length 512: the reference.
- onnxruntime (Python) on onnx/model.onnx and onnx/model_quint8_avx2.onnx, with CLS pooling + L2
  normalisation done here, for comparison.
- token ids from the HF fast tokenizer (truncation 512), to check the Rust tokenizer.

Writes out/ref_ids.json, out/ref_st_f32.f32, out/ref_ortpy_f32.f32, out/ref_ortpy_q8.f32
(row-major float32, N x 384).

Run: .venv/bin/python -I py/reference.py models/granite [inputs.json 512 tag]
(the optional arguments write out/ref_<tag>_* instead, e.g. for the long-input check)
"""
import json
import pathlib
import sys

import numpy as np
import torch
from sentence_transformers import SentenceTransformer

ROOT = pathlib.Path(__file__).resolve().parent.parent
MODEL = pathlib.Path(sys.argv[1]).resolve()
OUT = ROOT / "out"
OUT.mkdir(exist_ok=True)
INPUTS = ROOT / (sys.argv[2] if len(sys.argv) > 2 else "inputs.json")
MAX_TOKENS = int(sys.argv[3]) if len(sys.argv) > 3 else 512
TAG = f"ref_{sys.argv[4]}_" if len(sys.argv) > 4 else "ref_"

torch.set_num_threads(4)
texts = [x["text"] for x in json.loads(INPUTS.read_text(encoding="utf-8"))]

st = SentenceTransformer(str(MODEL), device="cpu", model_kwargs={"dtype": torch.float32})
st.max_seq_length = MAX_TOKENS
hf = st[0].auto_model
print("modules:", [type(m).__name__ for m in st])
print("dtype:", next(hf.parameters()).dtype, "attn:", hf.config._attn_implementation)
print("activation:", hf.config.hidden_activation, "local_attention:", hf.config.local_attention)
print("rope:", getattr(hf.config, "rope_parameters", None))

tok = st.tokenizer
enc = tok(texts, truncation=True, max_length=MAX_TOKENS)
ids = enc["input_ids"]
(OUT / f"{TAG}ids.json").write_text(json.dumps(ids))
print("token lengths: min", min(map(len, ids)), "max", max(map(len, ids)))

with torch.inference_mode():
    ref = st.encode(texts, batch_size=1, convert_to_numpy=True, normalize_embeddings=False)
ref = ref.astype(np.float32)
print("ref norms (should be 1):", float(np.linalg.norm(ref, axis=1).min()),
      float(np.linalg.norm(ref, axis=1).max()))
ref.tofile(OUT / f"{TAG}st_f32.f32")

# Batched reference (padding path) vs unbatched: shows padding does not change results.
with torch.inference_mode():
    refb = st.encode(texts, batch_size=32, convert_to_numpy=True).astype(np.float32)
cb = (ref * refb).sum(1)
print(f"st batch32 vs batch1 cosine: min {cb.min():.7f} mean {cb.mean():.7f}")

import onnxruntime as ort  # noqa: E402

for name, fname in [("f32", "model.onnx"), ("q8", "model_quint8_avx2.onnx")]:
    so = ort.SessionOptions()
    so.intra_op_num_threads = 4
    sess = ort.InferenceSession(str(MODEL / "onnx" / fname), so, providers=["CPUExecutionProvider"])
    rows = []
    for x in ids:
        a = np.array([x], dtype=np.int64)
        h = sess.run(None, {"input_ids": a, "attention_mask": np.ones_like(a)})[0]
        v = h[0, 0]
        rows.append(v / np.linalg.norm(v))
    e = np.stack(rows).astype(np.float32)
    e.tofile(OUT / f"{TAG}ortpy_{name}.f32")
    c = (ref * e).sum(1)
    print(f"onnxruntime-py {name} vs st: min {c.min():.6f} mean {c.mean():.6f} argmin {int(c.argmin())}")
