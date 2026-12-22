"""The mean of the weights of several checkpoints that were trained from the same one.

    python average.py <out dir> <checkpoint dir> <checkpoint dir>...

Runs that differ in their seed or examples make different mistakes. The mean makes fewer of them than each run and
costs nothing more to use.
"""

import shutil
import sys
from pathlib import Path

from safetensors.torch import load_file, save_file


def main():
    out, *sources = map(Path, sys.argv[1:])
    states = [load_file(str(d / "model.safetensors")) for d in sources]
    mean = {k: (sum(s[k].float() for s in states) / len(states)).to(v.dtype).contiguous() for k, v in states[0].items()}
    out.mkdir(parents=True)
    save_file(mean, str(out / "model.safetensors"))
    for name in ("config.json", "tokenizer.json"):
        shutil.copy(sources[0] / name, out)


if __name__ == "__main__":
    main()
