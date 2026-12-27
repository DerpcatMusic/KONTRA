#!/usr/bin/env python3
"""Compare aligned script-face screenshots using full-color CIE dE76, SSIM, and per-widget blame.

Backwards-compatible with the original face-diff.py CLI while exposing:
  - CIE dE76 mean, p95, max, % > 3.0, and % > --threshold
  - RGB structural similarity (SSIM)
  - Per-widget bounding-box blame (--widgets CONTROLS.jsonl|WIDGETS.json)
  - Optional L3 UI differential receipt JSON (--receipt OUT.json)
  - Optional annotated blame overlay PNG (--diff-img OUT.png)
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

import numpy as np
from PIL import Image

HERE = Path(__file__).resolve().parent
ORACLE_DIR = HERE.parent / "oracle"
if str(ORACLE_DIR) not in sys.path:
    sys.path.insert(0, str(ORACLE_DIR))

import receipts  # noqa: E402
import ui_diff  # noqa: E402


def lab(rgb: np.ndarray) -> np.ndarray:
    """sRGB to CIE Lab, D65 white point (delegates to oracle.ui_diff.srgb_to_lab)."""
    return ui_diff.srgb_to_lab(rgb)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("actual", type=Path)
    parser.add_argument("--mask", type=Path, help="nonzero pixels are compared")
    parser.add_argument("--visible-height", type=int, help="exclude occluded bottom rows")
    parser.add_argument("--threshold", type=float, default=3.0, help="CIE dE76 threshold (default 3.0)")
    parser.add_argument("--tile", type=int, default=64, help="region size in pixels")
    parser.add_argument("--widgets", type=Path, help="widget layout JSON or ui-shots .jsonl")
    parser.add_argument("--scale", type=float, default=1.0, help="scale factor for widget rects")
    parser.add_argument("--auto-crop-ref", action="store_true", help="auto-crop DUT face inside larger ref")
    parser.add_argument("--diff-img", type=Path, help="write annotated blame overlay PNG")
    parser.add_argument("--receipt", type=Path, help="write canonical L3 UI differential receipt JSON")
    parser.add_argument("--format", dest="target_format", default="kontakt")
    parser.add_argument("--ref-bin", default="unknown")
    parser.add_argument("--patch", default="unknown")
    parser.add_argument("--symbols", default="")
    args = parser.parse_args(argv)

    ref_raw = np.asarray(Image.open(args.reference).convert("RGB"))
    actual = np.asarray(Image.open(args.actual).convert("RGB"))
    if args.auto_crop_ref and ref_raw.shape != actual.shape:
        reference, crop_offset = ui_diff.align_crop_in_reference(actual, ref_raw)
    else:
        reference, crop_offset = ref_raw, (0, 0)
        if reference.shape != actual.shape:
            parser.error("reference and actual must have the same dimensions (or pass --auto-crop-ref)")

    height, width = reference.shape[:2]
    mask = np.ones((height, width), dtype=bool)
    if args.mask:
        mask_image = np.asarray(Image.open(args.mask).convert("L"))
        if mask_image.shape != mask.shape:
            parser.error("mask must have the same dimensions as the images")
        mask &= mask_image != 0
    if args.visible_height is not None:
        if not 0 < args.visible_height <= height:
            parser.error("visible-height must be inside the image")
        mask[args.visible_height :] = False
    if not mask.any() or args.tile <= 0:
        parser.error("mask must include pixels and tile must be positive")

    widgets = ui_diff.load_widgets(args.widgets, scale=args.scale)
    gates = {"delta_e_threshold": args.threshold}
    metrics, passed, failures, de_map = ui_diff.compare_ui_arrays(
        reference, actual, mask=mask, widgets=widgets, gates=gates, tile=args.tile
    )
    if args.diff_img:
        ui_diff.save_blame_overlay(actual, de_map, metrics["widget_blame"], args.diff_img, threshold=args.threshold)

    if args.receipt:
        symbols = [s.strip() for s in args.symbols.split(",") if s.strip()]
        rec = receipts.build_l3_receipt(
            target_format=args.target_format,
            reference_binary=args.ref_bin,
            patch=args.patch,
            symbols_exercised=symbols,
            ui_metrics={**metrics, "crop_offset": list(crop_offset)},
            passed=passed,
            mode="ui",
            failures=failures,
            sha256_inputs={
                "ref_png": receipts.sha256_file(args.reference),
                "dut_png": receipts.sha256_file(args.actual),
                "widgets": receipts.sha256_file(args.widgets) if args.widgets else None,
            },
        )
        receipts.write_l3_receipt(args.receipt, rec)

    # Backwards-compatible summary enriched with SSIM, full dE76 stats, and widget blame
    out = {
        "size": metrics["size"],
        "compared_pixels": metrics["compared_pixels"],
        "crop_offset": list(crop_offset),
        "threshold": args.threshold,
        "delta_e76_over_threshold_percent": round(metrics["pct_over_threshold"], 2),
        "pct_delta_e_gt_3": metrics["pct_delta_e_gt_3"],
        "mean_delta_e76": metrics["mean_delta_e76"],
        "p95_delta_e76": metrics["p95_delta_e76"],
        "max_delta_e76": metrics["max_delta_e76"],
        "ssim": metrics["ssim"],
        "passed": passed,
        "failures": failures,
        "top_regions": metrics["top_tiles"][:3],
        "widget_blame": metrics["widget_blame"],
    }
    print(json.dumps(out, indent=2))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
