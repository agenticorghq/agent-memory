#!/usr/bin/env python3
"""Packs a deep verifier for the server: the layers and the classifier, without the word vectors, which are the embedder's.

    deep.py <verifier> <out> --embedder <dir> [--supports -0.5] [--check]

`--supports` moves the bias of "supports": lower means that it takes fewer memories for an answer. `--check` prints what PyTorch
makes of a few pairs, for `crates/agent-memory-embed/tests/deep.rs`.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

import torch
from safetensors.torch import load_file, save_file
from tokenizers import Tokenizer

from thinned import load, words

OWN = ("id2label", "label2id", "intermediate_size", "num_attention_heads", "attention_head_size")
PAIRS = [
    ("Where are the spare keys kept?", "The spare keys are in the blue tin on the shelf."),
    ("Where are the spare keys kept?", "Marta asked twice this week where the spare keys are kept."),
    ("¿Cuándo vence el contrato del almacén?", "The warehouse contract runs out on 31 March 2027."),
    ("Quem cuida do jardim aos sábados?", "O jardim é regado todos os sábados às oito."),
    ("What did the plumber charge for the boiler?", "The plumber came on Tuesday, replaced the valve of the boiler and left at noon. " * 9),
    ("release branch owner", "Dana owns the release branch until the end of the sprint."),
]


@torch.no_grad()
def check(verifier: Path, embedder: Path, supports: float):
    """Scores with the layers rounded to BF16 and the embedder's word vectors, as in the server."""
    model = load(verifier, attn_implementation="eager").float().eval()
    words(model).data = load_file(str(embedder / "model.safetensors"))["embeddings.tok_embeddings.weight"].float()
    model.classifier.bias[1] += supports
    for name, p in model.named_parameters():
        if ".layers." in name and p.dim() == 2:
            p.data = p.data.bfloat16().float()
    tok = Tokenizer.from_file(str(embedder / "tokenizer.json"))
    tok.no_padding()
    tok.no_truncation()
    for question, memory in PAIRS:
        a, b = tok.encode(question).ids, tok.encode(memory).ids
        while len(a) + len(b) > 160:
            (a if len(a) > len(b) else b).pop(-2)
        scores = model(input_ids=torch.tensor([a + b])).logits.softmax(-1)[0]
        print("[" + ", ".join(f"{s:.6f}" for s in scores.tolist()) + "],", "//", question, "|", memory[:60])


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("verifier", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--embedder", type=Path, required=True)
    ap.add_argument("--supports", type=float, default=0.0)
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args()
    state = load_file(str(args.verifier / "model.safetensors"))
    state["classifier.bias"][1] += args.supports
    state = {k.removeprefix("model."): v for k, v in state.items() if "tok_embeddings" not in k}
    halved = lambda k, v: v.bfloat16() if v.dim() == 2 and k.startswith("layers") else v.float()
    args.out.mkdir(parents=True, exist_ok=True)
    save_file({k: halved(k, v).contiguous() for k, v in state.items()}, str(args.out / "model.safetensors"))
    own = json.loads((args.verifier / "config.json").read_text())
    config = json.loads((args.embedder / "config.json").read_text()) | {k: own[k] for k in OWN if k in own}
    (args.out / "config.json").write_text(json.dumps(config, indent=2) + "\n")
    print(args.out, sum(f.stat().st_size for f in args.out.iterdir()) // 10**6, "MB")
    if args.check:
        check(args.verifier, args.embedder, args.supports)


if __name__ == "__main__":
    main()
