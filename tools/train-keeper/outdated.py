"""Trains the adapter of `crates/agent-memory-embed/src/outdated.rs`: does an older memory still hold?

    python outdated.py <curator directory> ../../crates/agent-memory-embed/src/outdated_curator_0_5b_v3.bin

Needs numpy, torch, transformers and gguf, and about an hour on four cores. With `check` as a third argument it
leaves out one subject in five and reports on those instead of writing a file. No evaluation set of this
repository is read here.
"""

import math
import pathlib
import random
import sys
import time

import numpy as np
import torch
import torch.nn.functional as F
from gguf import GGUFReader
from gguf.quants import dequantize
from transformers import PreTrainedTokenizerFast, Qwen2Config, Qwen2ForCausalLM

from pairs import pairs

# As in `outdated.rs`.
FIRST, LAYERS, RANK = 8, 8, 8
# The mean of several runs from the same start is surer of what is right, and less sure of what is wrong.
RUNS, EPOCHS, BATCH, RATE = 3, 2, 32, 1e-3
FOLDS = 5
# How sure the engine must be to close a memory.
SURE = 0.9


def load(folder):
    """The curator's model, up to the last layer with an adapter, and its tokenizer."""
    reader = GGUFReader(folder / "model.gguf")
    field = lambda name: reader.fields[f"qwen2.{name}"].contents()
    weights = {t.name: torch.from_numpy(np.array(dequantize(t.data, t.tensor_type), dtype="f4")) for t in reader.tensors}
    config = Qwen2Config(
        vocab_size=weights["model.embed_tokens.weight"].shape[0],
        hidden_size=field("embedding_length"),
        intermediate_size=field("feed_forward_length"),
        num_hidden_layers=field("block_count"),
        num_attention_heads=field("attention.head_count"),
        num_key_value_heads=field("attention.head_count_kv"),
        rms_norm_eps=field("attention.layer_norm_rms_epsilon"),
        rope_parameters={"rope_type": "default", "rope_theta": field("rope.freq_base")},
        tie_word_embeddings=True,
    )
    model = Qwen2ForCausalLM(config)
    missing, unknown = model.load_state_dict(weights, strict=False)
    assert set(missing) <= {"lm_head.weight"} and not unknown, (missing, unknown)
    model = model.model.eval().requires_grad_(False)
    model.layers = model.layers[: FIRST + LAYERS]
    return model, PreTrainedTokenizerFast(tokenizer_file=str(folder / "tokenizer.json"))


class Adapted(torch.nn.Module):
    """A linear layer plus the product of two thin matrices, which is zero at first."""

    def __init__(self, own):
        super().__init__()
        self.own = own
        self.a = torch.nn.Parameter(torch.randn(own.in_features, RANK) / math.sqrt(own.in_features))
        self.b = torch.nn.Parameter(torch.zeros(RANK, own.out_features))

    def forward(self, x):
        return self.own(x) + 2 * (x @ self.a @ self.b)


class Reader:
    """Reads pairs up to the first adapter once and keeps the states, then goes on from there."""

    def __init__(self, folder, texts):
        self.model, tokenizer = load(folder)
        ids = lambda text: tokenizer(text, add_special_tokens=False)["input_ids"]
        self.older = [ids(f"An older note says: {older}\nLater somebody said:") for _, older in texts]
        self.tokens = [o + ids(f" {said}") for o, (said, _) in zip(self.older, texts)]
        layers, norm = self.model.layers, self.model.norm
        self.model.layers, self.model.norm = layers[:FIRST], torch.nn.Identity()
        self.states = [None] * len(texts)
        with torch.inference_mode():
            for batch in self.batches(range(len(texts))):
                x = torch.zeros(len(batch), max(len(self.tokens[i]) for i in batch), dtype=torch.long)
                for row, i in zip(x, batch):
                    row[: len(self.tokens[i])] = torch.tensor(self.tokens[i])
                h = self.model(input_ids=x, use_cache=False).last_hidden_state
                for row, i in zip(h, batch):
                    self.states[i] = row[: len(self.tokens[i])].half().clone()
        self.model.norm = norm
        self.adapted = layers[FIRST:]
        for layer in self.adapted:
            layer.self_attn.q_proj = Adapted(layer.self_attn.q_proj)
            layer.self_attn.v_proj = Adapted(layer.self_attn.v_proj)

    def batches(self, pairs):
        """`pairs`, those of about the same length together."""
        order = sorted(pairs, key=lambda i: len(self.tokens[i]))
        return [order[k : k + BATCH] for k in range(0, len(order), BATCH)]

    def parameters(self):
        return [p for layer in self.adapted for p in layer.parameters() if p.requires_grad]

    def read(self, batch):
        """Per pair: the mean over the words that were said later, and the last of them."""
        longest = max(len(self.states[i]) for i in batch)
        h = torch.zeros(len(batch), longest, self.model.config.hidden_size)
        for row, i in zip(h, batch):
            row[: len(self.states[i])] = self.states[i].float()
        at = torch.arange(longest)[None]
        later = torch.full((longest, longest), torch.finfo(h.dtype).min).triu(1)[None, None]
        turn = self.model.rotary_emb(h, at)
        for layer in self.adapted:
            h = layer(h, attention_mask=later, position_embeddings=turn, position_ids=at)
            h = h[0] if isinstance(h, tuple) else h
        said = [row[len(self.older[i]) : len(self.states[i])] for row, i in zip(h, batch)]
        return torch.stack([torch.cat([s.mean(0), s[-1]]) for s in said])

    def read_all(self, pairs):
        out = torch.zeros(len(self.states), 2 * self.model.config.hidden_size)
        with torch.no_grad():
            for batch in self.batches(pairs):
                out[batch] = self.read(batch)
        return out[list(pairs)]


def weigh(x, y):
    """The weights and the bias that tell the unchanged model's states apart best, to start from."""
    w = torch.zeros(x.shape[1] + 1, requires_grad=True)
    optimizer = torch.optim.LBFGS([w], max_iter=60, line_search_fn="strong_wolfe")

    def loss():
        optimizer.zero_grad()
        out = F.binary_cross_entropy_with_logits(x @ w[:-1] + w[-1], y) + 50 / len(y) * (w[:-1] ** 2).sum()
        out.backward()
        return out

    optimizer.step(loss)
    return w.detach()


def main():
    folder, target = pathlib.Path(sys.argv[1]), sys.argv[2]
    torch.manual_seed(0)
    started = time.time()
    rows = pairs()
    y = torch.tensor([float(r[0]) for r in rows])
    subjects = sorted({r[1] for r in rows})
    left_out = set(random.Random(0).sample(subjects, len(subjects) // FOLDS)) if "check" in sys.argv[3:] else set()
    train = [i for i, r in enumerate(rows) if r[1] not in left_out]
    rest = [i for i, r in enumerate(rows) if r[1] in left_out]
    reader = Reader(folder, [r[2:] for r in rows])
    x = reader.read_all(train)
    mean, spread = x.mean(0), x.std(0) + 1e-6
    w = torch.nn.Parameter(weigh((x - mean) / spread, y[train]))
    print(f"{len(train)} pairs read, {time.time() - started:.0f} s", flush=True)

    def report(name):
        if rest:
            sure = ((reader.read_all(rest) - mean) / spread @ w[:-1] + w[-1]).sigmoid() >= SURE
            true = y[rest] == 1
            print(f"{name}: finds {sure[true].float().mean():.3f} of what ended, closes {sure[~true].float().mean():.4f} of the rest")

    def put(values):
        with torch.no_grad():
            for p, value in zip(trained, values):
                p.copy_(value)

    report("before")
    trained = [*reader.parameters(), w]
    start, runs = [p.detach().clone() for p in trained], []
    for run in range(RUNS):
        put(start)
        order = train[:]
        dice = random.Random(run)
        optimizer = torch.optim.AdamW([{"params": trained[:-1], "weight_decay": 0.01}, {"params": [w], "weight_decay": 0.0}])
        steps, step = EPOCHS * math.ceil(len(train) / BATCH), 0
        for epoch in range(EPOCHS):
            dice.shuffle(order)
            batches = [b for k in range(0, len(order), 16 * BATCH) for b in reader.batches(order[k : k + 16 * BATCH])]
            dice.shuffle(batches)
            total = 0.0
            for batch in batches:
                now = min(1, (step + 1) / 30) * (1 + math.cos(math.pi * step / steps)) / 2
                optimizer.param_groups[0]["lr"], optimizer.param_groups[1]["lr"] = RATE * now, RATE * now / 10
                z = F.dropout((reader.read(batch) - mean) / spread, 0.1)
                loss = F.binary_cross_entropy_with_logits(z @ w[:-1] + w[-1], y[batch])
                optimizer.zero_grad()
                (loss + 50 / len(train) * (w[:-1] ** 2).sum()).backward()
                torch.nn.utils.clip_grad_norm_(trained, 1.0)
                optimizer.step()
                step += 1
                total += loss.item()
            print(f"run {run + 1}, epoch {epoch + 1}: loss {total / len(batches):.3f}, {time.time() - started:.0f} s", flush=True)
        runs.append([p.detach().clone() for p in trained])
        put([torch.stack(values).mean(0) for values in zip(*runs)])
        report(f"the mean of {run + 1}")
        if not left_out:
            write(target, reader, w.detach(), mean, spread)


def write(target, reader, w, mean, spread):
    out = []
    for layer in reader.adapted:
        for thin in (layer.self_attn.q_proj, layer.self_attn.v_proj):
            out += [thin.a.detach(), 2 * thin.b.detach()]
    weights = w[:-1] / spread
    out += [weights, w[-1:] - mean @ weights]
    np.concatenate([np.asarray(t, dtype="<f2").ravel() for t in out]).tofile(target)


if __name__ == "__main__":
    main()
