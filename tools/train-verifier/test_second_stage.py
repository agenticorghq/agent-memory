#!/usr/bin/env python3
"""Unit tests for `tools/train-verifier/second_stage.py` data loading and `across.txt` parsing.

Runs with stdlib `unittest` even on CPU-only hosts without `torch` / `numpy` installed:
    python3 -m unittest discover -s tools/train-verifier -p 'test_*.py' -v
"""

from __future__ import annotations

import sys
import types
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))


def _ensure_ml_stubs() -> None:
    """Installs minimal stubs for `torch` and `numpy` only when absent, so data-loading tests
    execute against the real curated files on CPU-only hosts."""
    if "numpy" not in sys.modules:
        try:
            import numpy  # noqa: F401
        except ImportError:
            sys.modules["numpy"] = types.ModuleType("numpy")

    if "torch" not in sys.modules:
        try:
            import torch  # noqa: F401
        except ImportError:
            torch_mod = types.ModuleType("torch")
            torch_mod.no_grad = lambda: (lambda fn: fn)
            torch_mod.Tensor = object
            torch_mod.device = object
            torch_mod.dtype = object
            nn_mod = types.ModuleType("torch.nn")
            nn_mod.Module = object
            nn_mod.Linear = object
            nn_mod.Parameter = object
            nn_mod.Dropout = object
            nn_func_mod = types.ModuleType("torch.nn.functional")
            torch_mod.nn = nn_mod
            sys.modules["torch"] = torch_mod
            sys.modules["torch.nn"] = nn_mod
            sys.modules["torch.nn.functional"] = nn_func_mod

    # `public_data.py` imports `pyarrow.parquet` for HuggingFace parquet downloads.
    if "pyarrow" not in sys.modules:
        try:
            import pyarrow.parquet  # noqa: F401
        except ImportError:
            pa_mod = types.ModuleType("pyarrow")
            pq_mod = types.ModuleType("pyarrow.parquet")
            pa_mod.parquet = pq_mod
            sys.modules["pyarrow"] = pa_mod
            sys.modules["pyarrow.parquet"] = pq_mod

    # `contrast.py` imports `transformers` and `safetensors.torch` at module top level.
    if "transformers" not in sys.modules:
        try:
            import transformers  # noqa: F401
        except ImportError:
            tf_mod = types.ModuleType("transformers")
            tf_mod.AutoConfig = object
            tf_mod.AutoModelForSequenceClassification = object
            tf_mod.AutoTokenizer = object
            tf_mod.get_cosine_schedule_with_warmup = object
            sys.modules["transformers"] = tf_mod

    if "safetensors" not in sys.modules:
        try:
            import safetensors.torch  # noqa: F401
        except ImportError:
            st_mod = types.ModuleType("safetensors")
            st_torch_mod = types.ModuleType("safetensors.torch")
            st_torch_mod.load_file = object
            st_torch_mod.save_file = object
            st_mod.torch = st_torch_mod
            sys.modules["safetensors"] = st_mod
            sys.modules["safetensors.torch"] = st_torch_mod

    # `answerability.py` imports `train as base`, which imports `datasets` / `transformers` if present.
    if "train" not in sys.modules:
        try:
            import train  # noqa: F401
        except ImportError:
            sys.modules["train"] = types.ModuleType("train")


_ensure_ml_stubs()

import answerability as task  # noqa: E402
import second_stage  # noqa: E402


class TestSecondStageDataLoading(unittest.TestCase):
    def test_across_txt_parses_via_translated(self) -> None:
        langs = ["en", "es", "pt"]
        items = [item for lang in langs for item in task.read_items(task.HERE / f"{lang}.txt")]
        groups = task.translated(items)

        self.assertGreater(len(groups), 0)
        total = sum(len(group) for group in groups.values())
        self.assertGreaterEqual(total, 800)
        for (src_lang, dst_lang), group in groups.items():
            self.assertIn(src_lang, langs)
            self.assertIn(dst_lang, langs)
            self.assertNotEqual(src_lang, dst_lang)
            for lang, text, yes, no in group:
                self.assertEqual(lang, src_lang)
                self.assertTrue(text.strip())
                self.assertTrue(yes)
                self.assertTrue(no)

    def test_across_txt_subset_langs_skips_unloaded_languages(self) -> None:
        langs = ["en", "es"]
        items = [item for lang in langs for item in task.read_items(task.HERE / f"{lang}.txt")]
        groups = task.translated(items)

        self.assertIn(("en", "es"), groups)
        self.assertIn(("es", "en"), groups)
        for src_lang, dst_lang in groups:
            self.assertIn(src_lang, langs)
            self.assertIn(dst_lang, langs)

    def test_build_training_pairs_multilingual_real_files(self) -> None:
        rows = second_stage.build_training_pairs(["en", "es", "pt"], copies=1.0, with_open_data=False, seed=42)
        self.assertGreater(len(rows), 10_000)
        positives = sum(1 for _, _, y in rows if y == 1)
        negatives = sum(1 for _, _, y in rows if y == 0)
        self.assertEqual(positives + negatives, len(rows))
        self.assertGreater(positives, 2_000)
        self.assertGreater(negatives, 2_000)
        for q, m, y in rows[:200]:
            self.assertIsInstance(q, str)
            self.assertIsInstance(m, str)
            self.assertTrue(q.strip())
            self.assertTrue(m.strip())
            self.assertIn(y, (0, 1))

    def test_build_training_pairs_single_and_subset_langs(self) -> None:
        en_only = second_stage.build_training_pairs(["en"], copies=1.0, with_open_data=False, seed=7)
        en_es = second_stage.build_training_pairs(["en", "es"], copies=1.0, with_open_data=False, seed=7)
        self.assertGreater(len(en_only), 1_000)
        self.assertGreater(len(en_es), len(en_only))

    def test_build_dev_checks_real_files(self) -> None:
        checks = second_stage.build_dev_checks(["en", "es", "pt"])
        self.assertEqual(set(checks.keys()), {"dev", "mentions", "reworded"})
        for name, rows in checks.items():
            self.assertGreater(len(rows), 0, f"dev check {name!r} should be non-empty")
            labels = {y for _, _, y in rows}
            self.assertEqual(labels, {0, 1}, f"dev check {name!r} must contain both labels")


if __name__ == "__main__":
    unittest.main()
