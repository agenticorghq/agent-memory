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
        self.assertEqual(set(checks.keys()), {"dev", "mentions", "reworded", "phrases"})
        for name, rows in checks.items():
            self.assertGreater(len(rows), 0, f"dev check {name!r} should be non-empty")
            labels = {y for _, _, y in rows}
            self.assertEqual(labels, {0, 1}, f"dev check {name!r} must contain both labels")

    def test_dated_event_when_pairs_balanced_and_multilingual(self) -> None:
        import random

        rows = second_stage.dated_event_when_pairs(["en", "es", "pt"], copies=4, rng=random.Random(11))
        self.assertGreater(len(rows), 400)
        pos = [r for r in rows if r[2] == 1]
        neg = [r for r in rows if r[2] == 0]
        self.assertEqual(len(pos), len(neg))
        self.assertTrue(all(m.startswith("[Event ") for _, m, _ in pos))
        self.assertTrue(any(not m.startswith("[Event ") for _, m, _ in neg))
        self.assertTrue(any(m.startswith("[Event ") for _, m, _ in neg))

    def test_balance_sample_weights_preserves_prior_and_mean(self) -> None:
        rows = [("q", "m", 1)] * 30 + [("q", "m", 0)] * 70
        raw_w = [1.0] * 30 + [3.0] * 25 + [1.0] * 45
        balanced = second_stage.balance_sample_weights(rows, raw_w, pos_weight_scale=1.0)
        pos_sum = sum(w for (_, _, y), w in zip(rows, balanced) if y == 1)
        neg_sum = sum(w for (_, _, y), w in zip(rows, balanced) if y == 0)
        self.assertAlmostEqual(pos_sum, neg_sum, places=6)
        self.assertAlmostEqual((pos_sum + neg_sum) / len(rows), 1.0, places=6)
        # Hard negatives remain 3x relative to easy negatives within the negative class.
        self.assertAlmostEqual(balanced[30] / balanced[60], 3.0, places=6)

    def test_training_pairs_include_temporal_and_phrase_coverage(self) -> None:
        rows = second_stage.build_training_pairs(["en", "es", "pt"], copies=1.0, with_open_data=False, seed=42)
        when_dated_pos = sum(1 for q, m, y in rows if y == 1 and task.WHEN.match(q) and m.startswith("[Event "))
        self.assertGreater(when_dated_pos, 500, "temporal WHEN + [Event ...] positive coverage must be substantial")

    def test_reworded_and_across_extra_boost_pair_count(self) -> None:
        base_rows = second_stage.build_training_pairs(
            ["en", "es", "pt"], copies=1.0, with_open_data=False, seed=42, reworded_extra=0.0, across_extra=0.0
        )
        boosted_rows = second_stage.build_training_pairs(
            ["en", "es", "pt"], copies=1.0, with_open_data=False, seed=42, reworded_extra=1.0, across_extra=0.5
        )
        self.assertGreater(len(boosted_rows) - len(base_rows), 5_000)

    def test_dev_selection_score_ranks_errors_and_penalizes_fn_slightly_more(self) -> None:
        perfect_dev = {
            "dev": {"wrong_answers": 0, "unanswerable_total": 100, "wrongly_declined": 0, "answerable_total": 100}
        }
        perfect_banks = {
            "en": {"answered": 0, "absent": 100, "declined": 0, "answerable": 100}
        }
        self.assertEqual(second_stage.dev_selection_score(perfect_dev, perfect_banks), 0.0)

        fp_only_dev = {
            "dev": {"wrong_answers": 10, "unanswerable_total": 100, "wrongly_declined": 0, "answerable_total": 100}
        }
        fn_only_dev = {
            "dev": {"wrong_answers": 0, "unanswerable_total": 100, "wrongly_declined": 10, "answerable_total": 100}
        }
        fp_score = second_stage.dev_selection_score(fp_only_dev, perfect_banks)
        fn_score = second_stage.dev_selection_score(fn_only_dev, perfect_banks)
        self.assertGreater(fp_score, 0.0)
        self.assertGreater(fn_score, fp_score)

    def test_stage1_stage2_dev_diagnostics_detects_cascade_veto_and_fusion_gain(self) -> None:
        dev_checks = {
            "dev": [
                ("q_pos_clear", "m1", 1),
                ("q_pos_borderline", "m2", 1),
                ("q_neg_s1_fp", "m3", 0),
                ("q_neg_clear", "m4", 0),
            ]
        }
        # One tiny bank with 2 memories and 2 questions (1 answerable by mem 0, 1 absent).
        bank_sets = {
            "en": [
                (["m_a", "m_b"], [("q_ans", {0}), ("q_abs", set())]),
            ]
        }
        # Stage 1: answers both positives confidently, but makes 1 FP on q_neg_s1_fp and 1 FP on bank q_abs.
        s1_dev = {"dev": [0.95, 0.92, 0.70, 0.10]}
        s1_bank = {"en": [0.90, 0.05, 0.65, 0.10]}
        # Stage 2: catches both Stage-1 FPs cleanly (0.10, 0.15), but is slightly below 0.50 (0.42) on q_pos_borderline.
        s2_dev = {"dev": [0.90, 0.42, 0.10, 0.05]}
        s2_bank = {"en": [0.42, 0.05, 0.15, 0.05]}

        diag = second_stage.evaluate_stage1_stage2_dev_diagnostics(
            dev_checks, bank_sets, s1_dev, s2_dev, s1_bank, s2_bank
        )
        modes = diag["modes"]
        # Stage 1 alone has 1 dev FP + 1 bank FP, 0 FN.
        self.assertEqual(modes["stage1_only"]["dev"]["dev"]["wrong_answers"], 1)
        self.assertEqual(modes["stage1_only"]["dev"]["dev"]["wrongly_declined"], 0)
        self.assertEqual(modes["stage1_only"]["dev_banks"]["en"]["answered"], 1)
        self.assertEqual(modes["stage1_only"]["dev_banks"]["en"]["declined"], 0)
        # Hard 0.50 cascade removes both FPs, but introduces 1 dev FN + 1 bank FN.
        self.assertEqual(modes["cascade_hard_050"]["dev"]["dev"]["wrong_answers"], 0)
        self.assertEqual(modes["cascade_hard_050"]["dev"]["dev"]["wrongly_declined"], 1)
        self.assertEqual(modes["cascade_hard_050"]["dev_banks"]["en"]["answered"], 0)
        self.assertEqual(modes["cascade_hard_050"]["dev_banks"]["en"]["declined"], 1)
        # Asymmetric veto (0.30) and gated log-odds fusion (w=0.50) get 0 FP AND 0 FN!
        self.assertEqual(modes["cascade_veto_030"]["dev_score"], 0.0)
        self.assertEqual(modes["fused_gated_w050"]["dev_score"], 0.0)
        self.assertEqual(diag["best_gated_score"], 0.0)
        self.assertLess(diag["best_gated_score"], modes["cascade_hard_050"]["dev_score"])

    def test_second_stage_has_zero_blind_set_references_in_code(self) -> None:
        import ast

        src = (HERE / "second_stage.py").read_text()
        tree = ast.parse(src)
        doc_ids: set[int] = set()
        for node in ast.walk(tree):
            if isinstance(node, (ast.Module, ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                if (
                    node.body
                    and isinstance(node.body[0], ast.Expr)
                    and isinstance(node.body[0].value, ast.Constant)
                    and isinstance(node.body[0].value.value, str)
                ):
                    doc_ids.add(id(node.body[0].value))
        for node in ast.walk(tree):
            if isinstance(node, ast.Constant) and isinstance(node.value, str) and id(node) not in doc_ids:
                lower = node.value.lower()
                self.assertNotIn("v22-blind", lower, f"blind set path found in executable code: {node.value!r}")
                self.assertNotIn("m19-independent", lower, f"blind set path found in executable code: {node.value!r}")


if __name__ == "__main__":
    unittest.main()
