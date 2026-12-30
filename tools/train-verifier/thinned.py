"""Loads a verifier that `distill.py` made thinner. `transformers` takes the width of an attention head from the number of
heads, so it can't load a model with fewer of them."""

from pathlib import Path

import torch
from safetensors.torch import load_file
from transformers import AutoConfig, AutoModelForSequenceClassification


def load(path, **options):
    config = AutoConfig.from_pretrained(path)
    size = getattr(config, "attention_head_size", None)
    options = {"dtype": torch.float32} | options  # The configuration may name a 16-bit type, to which loading would round every weight.
    if not size or size * config.num_attention_heads == config.hidden_size:
        return AutoModelForSequenceClassification.from_pretrained(path, **options).float().eval()
    heads, config.num_attention_heads = config.num_attention_heads, config.hidden_size // size
    model = AutoModelForSequenceClassification.from_config(config, **options)
    wide, kept = config.hidden_size, heads * size
    for block in getattr(model.base_model, "layers", ()):  # ModernBERT
        block.attn.Wqkv, block.attn.Wo = torch.nn.Linear(wide, 3 * kept, bias=False), torch.nn.Linear(kept, wide, bias=False)
    for block in model.base_model.encoder.layer if hasattr(model.base_model, "encoder") else ():
        own = block.attention.self
        own.query, own.key, own.value = (torch.nn.Linear(wide, kept) for _ in range(3))
        block.attention.output.dense = torch.nn.Linear(kept, wide)
        own.num_attention_heads, own.all_head_size = heads, kept
    config.num_attention_heads = heads
    lost = model.load_state_dict(load_file(str(Path(path) / "model.safetensors")), strict=False)
    if lost.unexpected_keys or any("position_ids" not in k for k in lost.missing_keys):
        raise ValueError(f"{path}: {lost}")
    return model.float().eval()


def words(model):
    """The word vectors, which stay as they are while a multilingual model learns."""
    e = model.base_model.embeddings
    return (e.word_embeddings if hasattr(e, "word_embeddings") else e.tok_embeddings).weight
