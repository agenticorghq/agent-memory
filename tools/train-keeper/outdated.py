"""Trains the adapter of `crates/agent-memory-embed/src/outdated.rs`: does an older memory still hold?

    python outdated.py <curator directory> ../../crates/agent-memory-embed/src/outdated_curator_0_5b_v3.bin [<adapter to go on from>]

With a third argument it goes on from an adapter of the same curator: for new examples. A new curator starts without.
Needs numpy, torch, transformers and gguf, and half an hour to two hours on four cores. It reports how it does on
`unseen.txt`, `again-unseen.txt`, `events-unseen.txt` and `todos-unseen.txt`.
No evaluation set of this repository is read here.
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

from pairs import pairs, unseen, unseen_again, unseen_events, unseen_plain, unseen_tasks

# As in `outdated.rs`.
FIRST, LAYERS, RANK = 8, 8, 8
BEFORE, BETWEEN, QUESTION = "An older note says: ", "\nLater somebody said: ", "\nIs the older note still true? Answer:"
EPOCHS, BATCH, RATE, DROPOUT = 4, 32, 1e-3, 0.1
# To go on from an adapter. With the rate above it would forget what it knows.
MORE_EPOCHS, MORE_RATE = 4, 3e-4
# How sure the engine must be to close a memory.
SURE = 0.9
# How sure if the verifier is sure that the two disagree.
LIKELY = 0.5
# It learns towards 0.05 and 0.95, or it would be sure of everything. `STRETCH` puts `SURE` back where it belongs.
UNSURE = 0.05
STRETCH = np.log(SURE / (1 - SURE)) / np.log((SURE * (1 - 2 * UNSURE) + UNSURE) / (1 - SURE * (1 - 2 * UNSURE) - UNSURE))
# Several times faster on a CPU that has the instructions for it.
faster = torch.autocast("cpu", torch.bfloat16, enabled=torch.ops.mkldnn._is_mkldnn_bf16_supported())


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
        return self.own(x) + 2 * (F.dropout(x, DROPOUT, torch.is_grad_enabled()) @ self.a @ self.b)


class Reader:
    """Reads pairs up to the first adapter once and keeps the states, then goes on from there."""

    def __init__(self, folder, texts):
        self.model, tokenizer = load(folder)
        ids = lambda text: tokenizer(text, add_special_tokens=False)["input_ids"]
        self.tokens = [ids(BEFORE + older + BETWEEN + said + QUESTION) for said, older in texts]
        layers, norm = self.model.layers, self.model.norm
        self.model.layers, self.model.norm = layers[:FIRST], torch.nn.Identity()
        self.states = [None] * len(texts)
        with torch.inference_mode(), faster:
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
        """The state after the question, for each pair."""
        longest = max(len(self.states[i]) for i in batch)
        h = torch.zeros(len(batch), longest, self.model.config.hidden_size)
        for row, i in zip(h, batch):
            row[: len(self.states[i])] = self.states[i].float()
        at = torch.arange(longest)[None]
        later = torch.full((longest, longest), torch.finfo(h.dtype).min).triu(1)[None, None]
        turn = self.model.rotary_emb(h, at)
        with faster:
            for layer in self.adapted:
                h = layer(h, attention_mask=later, position_embeddings=turn, position_ids=at)
                h = h[0] if isinstance(h, tuple) else h
        return h.float()[torch.arange(len(batch)), [len(self.states[i]) - 1 for i in batch]]

    def read_all(self, pairs):
        out = torch.zeros(len(self.states), self.model.config.hidden_size)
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
    rows = [(ended, said, older) for ended, _, said, older in pairs()]
    train, rest = list(range(len(rows))), {}
    for kind, more in (("facts", unseen()), ("second changes", unseen_again()), ("events", unseen_events()), ("plain", unseen_plain()), ("tasks", unseen_tasks())):
        rest[kind] = range(len(rows), len(rows) + len(more))
        rows += more
    y = torch.tensor([float(r[0]) for r in rows])
    reader = Reader(folder, [r[1:] for r in rows])
    known = go_on(sys.argv[3], reader) if len(sys.argv) > 3 else None
    epochs, rate = (EPOCHS, RATE) if known is None else (MORE_EPOCHS, MORE_RATE)
    x = reader.read_all(train)
    mean, spread = x.mean(0), x.std(0) + 1e-6
    if known is None:
        w = torch.nn.Parameter(weigh((x - mean) / spread, y[train]))
    else:
        w = torch.nn.Parameter(torch.cat([known[:-1] * spread, known[-1:] + mean @ known[:-1]]) / STRETCH)
    print(f"{len(train)} pairs read, {time.time() - started:.0f} s", flush=True)

    def report(name):
        for kind, part in rest.items():
            # Of two plain statements it need not be sure alone.
            ended = y[part] > 0
            sure = (((reader.read_all(part) - mean) / spread @ w[:-1] + w[-1]) * STRETCH).sigmoid() >= (LIKELY if kind == "plain" else SURE)
            found, wrong = sure[ended].float().mean(), sure[~ended].float().mean()
            print(f"{name}, {kind}: finds {found:.3f} of what ended, closes {wrong:.4f} of the rest", flush=True)

    report("before")
    thin = reader.parameters()
    optimizer = torch.optim.AdamW([{"params": thin, "weight_decay": 0.05}, {"params": [w], "weight_decay": 0.0}])
    steps, step = epochs * math.ceil(len(train) / BATCH), 0
    dice = random.Random(0)
    for epoch in range(epochs):
        dice.shuffle(train)
        batches = [b for k in range(0, len(train), 16 * BATCH) for b in reader.batches(train[k : k + 16 * BATCH])]
        dice.shuffle(batches)
        total = 0.0
        for batch in batches:
            now = min(1, (step + 1) / 30) * (1 + math.cos(math.pi * step / steps)) / 2
            optimizer.param_groups[0]["lr"], optimizer.param_groups[1]["lr"] = rate * now, rate * now / 10
            z = F.dropout((reader.read(batch) - mean) / spread, DROPOUT)
            aim = y[batch] * (1 - 2 * UNSURE) + UNSURE
            loss = F.binary_cross_entropy_with_logits(z @ w[:-1] + w[-1], aim)
            optimizer.zero_grad()
            (loss + 50 / len(train) * (w[:-1] ** 2).sum()).backward()
            torch.nn.utils.clip_grad_norm_([*thin, w], 1.0)
            optimizer.step()
            step += 1
            total += loss.item()
        print(f"epoch {epoch + 1}: loss {total / len(batches):.3f}, {time.time() - started:.0f} s", flush=True)
        report(f"epoch {epoch + 1}")
        write(target, reader, w.detach() * STRETCH, mean, spread)


def go_on(source, reader):
    """Gives `reader` the adapter that `write` left in `source`. Returns the weights and the bias."""
    values, at = torch.from_numpy(np.fromfile(source, dtype="<f2").astype("f4")), 0
    for layer in reader.adapted:
        for thin in (layer.self_attn.q_proj, layer.self_attn.v_proj):
            for own, times in ((thin.a, 1), (thin.b, 2)):
                own.data = values[at : at + own.numel()].reshape(own.shape) / times
                at += own.numel()
    assert len(values) == at + reader.model.config.hidden_size + 1, "an adapter of another model"
    return values[at:]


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
