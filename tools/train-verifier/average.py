"""The mean of the weights of several checkpoints that were trained from the same one.

    python average.py <out dir> <checkpoint dir> <checkpoint dir>... [--supports -0.6]

Runs that differ in their seed or examples make different mistakes. The mean makes fewer of them than each run and
costs nothing more to use. `--supports` is added to the score of that class: below zero, the verifier answers less.
"""

import argparse
import json
import shutil
from pathlib import Path

from safetensors.torch import load_file, save_file


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("out", type=Path)
    ap.add_argument("sources", type=Path, nargs="+")
    ap.add_argument("--supports", type=float, default=0.0)
    args = ap.parse_args()
    states = [load_file(str(d / "model.safetensors")) for d in args.sources]
    mean = {k: (sum(s[k].float() for s in states) / len(states)).to(v.dtype).contiguous() for k, v in states[0].items()}
    labels = json.loads((args.sources[0] / "config.json").read_text())["id2label"]
    supports = next(int(i) for i, name in labels.items() if name == "supports")
    last = next(k for k in ("classifier.out_proj.bias", "classifier.bias") if k in mean)
    mean[last][supports] += args.supports
    args.out.mkdir(parents=True)
    save_file(mean, str(args.out / "model.safetensors"))
    for name in ("config.json", "tokenizer.json"):
        shutil.copy(args.sources[0] / name, args.out)


if __name__ == "__main__":
    main()
