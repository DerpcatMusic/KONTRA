#!/usr/bin/env python3
"""Adversarial mutation tests for tools/oracle/ui_diff.py and tools/ui-shots/face-diff.py.

Proves the UI oracle FAILS and blames the EXACT offending widget ID on:
  (a) isoluminant color hue/tint bug (like UVI textColourOn wrong slot, which grayscale misses!)
  (b) 4 px widget shift (and estimates the shift vector!)
  (c) blank/missing widget (like dead UVI WaveView)
  (d) clipped text inside a label/menu widget
  (e) frozen interactive state transition (click tab changes ref, dut stays unchanged)
And PASSES on identical / sub-threshold frames while emitting valid L3 UI receipts.
"""
from __future__ import annotations

import json
import math
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import receipts  # noqa: E402
import ui_diff  # noqa: E402


def make_synthetic_ui(
    *,
    btn_color: tuple[int, int, int] = (46, 168, 224),  # luma ~ 138.0
    knob_shift: tuple[int, int] = (0, 0),
    draw_waveview: bool = True,
    clip_label_text: bool = False,
    active_tab: int = 0,
) -> tuple[np.ndarray, list[dict]]:
    """Render a deterministic 320x200 synthetic plugin face with 4 distinct widgets."""
    W, H = 320, 200
    img = Image.new("RGB", (W, H), (28, 30, 36))
    draw = ImageDraw.Draw(img)

    # Background subtle grid/bezel
    draw.rectangle([4, 4, W - 5, H - 5], outline=(52, 56, 66), width=1)

    widgets = [
        {"id": 10, "name": "toggle_on_btn", "kind": "button", "x": 16, "y": 16, "w": 84, "h": 34},
        {"id": 20, "name": "cutoff_knob", "kind": "knob", "x": 124, "y": 16, "w": 56, "h": 56},
        {"id": 30, "name": "main_waveview", "kind": "waveview", "x": 16, "y": 86, "w": 288, "h": 64},
        {"id": 40, "name": "preset_label", "kind": "label", "x": 196, "y": 16, "w": 108, "h": 34},
    ]

    # Widget 10: Latched ON button with colored caption / indicator
    bx, by, bw, bh = 16, 16, 84, 34
    draw.rectangle([bx, by, bx + bw - 1, by + bh - 1], fill=(42, 46, 54), outline=(80, 84, 96))
    # Colored active bar + glyph stripes in btn_color
    draw.rectangle([bx + 8, by + 8, bx + bw - 9, by + bh - 9], fill=btn_color)

    # Widget 20: Cutoff knob (shifted by knob_shift)
    kx, ky, kw, kh = 124 + knob_shift[0], 16 + knob_shift[1], 56, 56
    draw.ellipse([kx + 4, ky + 4, kx + kw - 5, ky + kh - 5], fill=(64, 68, 78), outline=(180, 188, 204), width=2)
    draw.line([kx + kw // 2, ky + kh // 2, kx + kw // 2 + 12, ky + 10], fill=(250, 160, 40), width=3)

    # Widget 30: WaveView (rich waveform trace unless blanked!)
    wx, wy, ww, wh = 16, 86, 288, 64
    draw.rectangle([wx, wy, wx + ww - 1, wy + wh - 1], fill=(18, 22, 28), outline=(60, 68, 82))
    if draw_waveview:
        mid_y = wy + wh // 2
        draw.line([wx + 2, mid_y, wx + ww - 3, mid_y], fill=(70, 80, 95), width=1)
        for px in range(4, ww - 4):
            amp = int(24 * math.sin(px * 0.14) * math.cos(px * 0.025))
            draw.line([wx + px, mid_y - abs(amp), wx + px, mid_y + abs(amp)], fill=(90, 210, 170), width=1)

    # Widget 40: Label with high-contrast text (clipped on right half if clip_label_text=True)
    lx, ly, lw, lh = 196, 16, 108, 34
    draw.rectangle([lx, ly, lx + lw - 1, ly + lh - 1], fill=(34, 38, 46), outline=(72, 76, 88))
    text_str = "001. GRANDIOSITY" if not clip_label_text else "001. GRA"
    draw.text((lx + 8, ly + 11), text_str, fill=(235, 238, 245))

    # Bottom tab indicator (changes when active_tab != 0)
    if active_tab == 0:
        draw.rectangle([16, 162, 110, 186], fill=(72, 130, 220))
        draw.rectangle([120, 162, 214, 186], fill=(44, 48, 56))
    else:
        draw.rectangle([16, 162, 110, 186], fill=(44, 48, 56))
        draw.rectangle([120, 162, 214, 186], fill=(72, 130, 220))

    return np.asarray(img, dtype=np.uint8), widgets


class TestUiOracle(unittest.TestCase):
    def test_passes_identical_frames(self) -> None:
        ref, widgets = make_synthetic_ui()
        metrics, passed, failures, _de = ui_diff.compare_ui_arrays(ref, ref.copy(), widgets=widgets)
        self.assertTrue(passed, f"Identical frames must pass, got {failures}")
        self.assertAlmostEqual(metrics["mean_delta_e76"], 0.0, places=4)
        self.assertAlmostEqual(metrics["pct_delta_e_gt_3"], 0.0, places=4)
        self.assertAlmostEqual(metrics["ssim"], 1.0, places=5)
        self.assertEqual(metrics["failing_widget_count"], 0)

    def test_fails_isoluminant_color_bug_that_grayscale_misses(self) -> None:
        """(a) Color hue/tint bug (textColourOn wrong slot) with MATCHING grayscale luminance!"""
        # Cyan-blue (46, 168, 224) -> luma = 0.299*46 + 0.587*168 + 0.114*224 = 137.91
        # Warm orange (248, 108, 4) -> luma = 0.299*248 + 0.587*108 + 0.114*4 = 138.00
        ref, widgets = make_synthetic_ui(btn_color=(46, 168, 224))
        dut, _ = make_synthetic_ui(btn_color=(248, 108, 4))

        # Sanity proof: grayscale difference is near-ZERO (grayscale align.py is completely blind!)
        ref_gray = np.asarray(Image.fromarray(ref).convert("L"), dtype=np.float32)
        dut_gray = np.asarray(Image.fromarray(dut).convert("L"), dtype=np.float32)
        self.assertLess(float(np.abs(ref_gray - dut_gray).mean()), 0.2)

        metrics, passed, failures, _de = ui_diff.compare_ui_arrays(ref, dut, widgets=widgets)
        self.assertFalse(passed, "Isoluminant color bug MUST FAIL CIE dE76 oracle!")
        self.assertGreater(metrics["max_delta_e76"], 50.0)
        self.assertGreater(metrics["failing_widget_count"], 0)
        top = metrics["widget_blame"][0]
        self.assertEqual(top["id"], 10)
        self.assertEqual(top["name"], "toggle_on_btn")
        self.assertEqual(top["likely_cause"], "color_or_tint_mismatch")

    def test_fails_4px_widget_shift_and_blames_exact_widget(self) -> None:
        """(b) 4px widget shift fails and blames cutoff_knob with shift vector."""
        ref, widgets = make_synthetic_ui(knob_shift=(0, 0))
        dut, _ = make_synthetic_ui(knob_shift=(4, 0))
        metrics, passed, failures, _de = ui_diff.compare_ui_arrays(ref, dut, widgets=widgets)
        self.assertFalse(passed, "4px widget shift MUST fail!")
        top = metrics["widget_blame"][0]
        self.assertEqual(top["id"], 20)
        self.assertEqual(top["name"], "cutoff_knob")
        self.assertEqual(top["likely_cause"], "widget_shifted")
        self.assertEqual(top["estimated_shift_px"], [4, 0])

    def test_fails_blank_missing_waveview_and_blames_exact_widget(self) -> None:
        """(c) Blank/missing WaveView fails and blames main_waveview as blank_or_missing_widget."""
        ref, widgets = make_synthetic_ui(draw_waveview=True)
        dut, _ = make_synthetic_ui(draw_waveview=False)
        metrics, passed, failures, _de = ui_diff.compare_ui_arrays(ref, dut, widgets=widgets)
        self.assertFalse(passed, "Missing WaveView MUST fail!")
        top = metrics["widget_blame"][0]
        self.assertEqual(top["id"], 30)
        self.assertEqual(top["name"], "main_waveview")
        self.assertEqual(top["likely_cause"], "blank_or_missing_widget")

    def test_fails_clipped_text_and_blames_exact_label(self) -> None:
        """(d) Clipped text inside label widget fails and blames preset_label."""
        ref, widgets = make_synthetic_ui(clip_label_text=False)
        dut, _ = make_synthetic_ui(clip_label_text=True)
        metrics, passed, failures, _de = ui_diff.compare_ui_arrays(ref, dut, widgets=widgets)
        self.assertFalse(passed, "Clipped text MUST fail!")
        top = metrics["widget_blame"][0]
        self.assertEqual(top["id"], 40)
        self.assertEqual(top["name"], "preset_label")
        self.assertTrue(top["failed"])

    def test_multi_state_interactive_sequence_catches_dead_tab_click(self) -> None:
        """(e) Initial frame matches, but clicking a tab updates ref while dut stays frozen."""
        ref0, widgets = make_synthetic_ui(active_tab=0)
        ref1, _ = make_synthetic_ui(active_tab=1)

        # Matching interactive sequence PASSES
        ok_rec = ui_diff.compare_ui_sequence(
            [
                {"state": "initial", "ref": ref0, "dut": ref0.copy(), "widgets": widgets},
                {"state": "after_tab_click", "action": "click tab 1", "ref": ref1, "dut": ref1.copy(), "widgets": widgets},
            ],
            target_format="uvi",
            reference_binary="UVIWorkstation.vst3",
            patch="AugmentedOrchestra.uvip",
            symbols_exercised=["textColourOn", "TabButton"],
        )
        receipts.validate_l3_receipt(ok_rec)
        self.assertTrue(ok_rec["verdict"]["passed"])
        self.assertEqual(ok_rec["verdict"]["tier"], "L3")
        self.assertEqual(ok_rec["ui_metrics"]["steps"][1]["transition"]["transition_mask_iou"], 1.0)

        # Frozen DUT (ignores click) FAILS
        bad_rec = ui_diff.compare_ui_sequence(
            [
                {"state": "initial", "ref": ref0, "dut": ref0.copy(), "widgets": widgets},
                {"state": "after_tab_click", "action": "click tab 1", "ref": ref1, "dut": ref0.copy(), "widgets": widgets},
            ],
            target_format="uvi",
            reference_binary="UVIWorkstation.vst3",
            patch="AugmentedOrchestra.uvip",
        )
        receipts.validate_l3_receipt(bad_rec)
        self.assertFalse(bad_rec["verdict"]["passed"])
        self.assertTrue(any("interactive transition mismatch" in f for f in bad_rec["verdict"]["failures"]))

    def test_cli_ui_shots_jsonl_and_l3_receipt(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            d = Path(td)
            ref, widgets = make_synthetic_ui()
            dut_bad, _ = make_synthetic_ui(draw_waveview=False)
            ref_p = d / "ref.png"
            dut_p = d / "dut.png"
            w_jsonl = d / "controls.jsonl"
            rec_p = d / "ui.receipt.json"
            diff_p = d / "diff.png"

            Image.fromarray(ref).save(ref_p)
            Image.fromarray(dut_bad).save(dut_p)
            lines = ['{"page":[320,200]}']
            for w in widgets:
                lines.append(json.dumps({"widget": w["id"], "name": w["name"], "kind": w["kind"], "rect": [w["x"], w["y"], w["w"], w["h"]]}))
            w_jsonl.write_text("\n".join(lines) + "\n")

            p = subprocess.run(
                [
                    sys.executable,
                    str(HERE / "ui_diff.py"),
                    "--ref", str(ref_p),
                    "--dut", str(dut_p),
                    "--widgets", str(w_jsonl),
                    "--format", "uvi",
                    "--ref-bin", "UVIWorkstation.vst3",
                    "--patch", "demo.uvip",
                    "--symbols", "WaveView",
                    "--diff-img", str(diff_p),
                    "--receipt", str(rec_p),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(p.returncode, 1)
            rec = json.loads(rec_p.read_text())
            receipts.validate_l3_receipt(rec)
            self.assertFalse(rec["verdict"]["passed"])
            self.assertEqual(rec["ui_metrics"]["widget_blame"][0]["name"], "main_waveview")
            self.assertTrue(diff_p.is_file())

            # Also verify face-diff.py CLI works and returns upgraded metrics
            p2 = subprocess.run(
                [
                    sys.executable,
                    str(HERE.parent / "ui-shots" / "face-diff.py"),
                    str(ref_p),
                    str(ref_p),
                    "--widgets", str(w_jsonl),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(p2.returncode, 0, p2.stderr)
            fd = json.loads(p2.stdout)
            self.assertAlmostEqual(fd["ssim"], 1.0, places=5)
            self.assertTrue(fd["passed"])

    def test_enforces_max_widget_shift_px_on_small_sub_element(self) -> None:
        """A small crisp indicator shifted 2px inside a larger widget box MUST fail as widget_shifted."""
        bg = np.full((160, 200, 3), 30, dtype=np.uint8)
        ref = bg.copy()
        ref[40:52, 40:52] = [140, 140, 145]
        dut = bg.copy()
        dut[40:52, 42:54] = [140, 140, 145]  # +2px right shift (> max_widget_shift_px=1.0)
        widgets = [{"id": 7, "name": "$tiny_led", "kind": "label", "x": 20, "y": 20, "w": 60, "h": 60}]
        metrics, passed, _failures, _de = ui_diff.compare_ui_arrays(ref, dut, widgets=widgets)
        self.assertFalse(passed, "2px shift of small sub-element inside widget MUST fail")
        top = metrics["widget_blame"][0]
        self.assertEqual(top["name"], "$tiny_led")
        self.assertEqual(top["estimated_shift_px"], [2, 0])
        self.assertEqual(top["likely_cause"], "widget_shifted")


if __name__ == "__main__":
    unittest.main()
