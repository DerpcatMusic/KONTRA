#!/usr/bin/env python3
"""Color CIE dE76 + SSIM + Per-Widget Blame Interactive UI Differential Oracle.

Replaces grayscale-only static block diffs with full-RGB perceptual color,
structural similarity, local widget shift estimation, per-widget bounding-box
blame, multi-state interactive transition diffs (Kontakt KSP & UVI Lua), and
canonical L3 UI Differential Receipt JSON output.

Single-frame usage:
    tools/oracle/ui_diff.py --ref REF.png --dut DUT.png \\
        [--widgets CONTROLS.jsonl|WIDGETS.json] [--scale 1.0] \\
        [--mask MASK.png] [--receipt OUT.json] [--diff-img OUT.png]

Interactive multi-state sequence usage:
    tools/oracle/ui_diff.py --sequence SEQ.json [--receipt OUT.json]
"""
from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path
from typing import Any

import numpy as np
from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))
import receipts  # noqa: E402

DEFAULT_UI_GATES: dict[str, float] = {
    "delta_e_threshold": 3.0,
    "max_pct_over_threshold": 1.0,  # <= 1.0% of pixels with dE76 > 3.0
    "max_mean_delta_e": 1.5,
    "max_p95_delta_e": 3.0,
    "min_ssim": 0.985,
    "max_widget_pct_over_threshold": 5.0,
    "max_widget_mean_delta_e": 3.0,
    "min_widget_ssim": 0.95,
    "max_widget_shift_px": 1.0,
}


def srgb_to_lab(rgb: np.ndarray) -> np.ndarray:
    """Convert HxWx3 uint8/float sRGB [0..255] array to CIE L*a*b* (D65 white point)."""
    arr = np.asarray(rgb, dtype=np.float32) / 255.0
    linear = np.where(arr <= 0.04045, arr / 12.92, ((arr + 0.055) / 1.055) ** 2.4)
    m = np.array(
        [
            [0.4124564, 0.2126729, 0.0193339],
            [0.3575761, 0.7151522, 0.1191920],
            [0.1804375, 0.0721750, 0.9503041],
        ],
        dtype=np.float32,
    )
    xyz = linear @ m
    xyz /= np.array([0.95047, 1.0, 1.08883], dtype=np.float32)
    t = 6.0 / 29.0
    f = np.where(xyz > t**3, np.cbrt(xyz), xyz / (3.0 * t * t) + 4.0 / 29.0)
    L = 116.0 * f[:, :, 1] - 16.0
    a = 500.0 * (f[:, :, 0] - f[:, :, 1])
    b = 200.0 * (f[:, :, 1] - f[:, :, 2])
    return np.stack([L, a, b], axis=2)


def delta_e76_map(ref_rgb: np.ndarray, dut_rgb: np.ndarray) -> np.ndarray:
    """Per-pixel CIE76 Euclidean color difference in Lab space (HxW float32)."""
    diff = srgb_to_lab(ref_rgb) - srgb_to_lab(dut_rgb)
    return np.sqrt(np.sum(diff * diff, axis=2))


def _gaussian_kernel_1d(ksize: int = 11, sigma: float = 1.5) -> np.ndarray:
    half = ksize // 2
    x = np.arange(-half, half + 1, dtype=np.float64)
    k = np.exp(-(x * x) / (2.0 * sigma * sigma))
    return k / k.sum()


def _separable_convolve2d(img: np.ndarray, k1d: np.ndarray) -> np.ndarray:
    """Pure-NumPy separable 2D reflect-padded convolution (zero scipy dependency)."""
    pad = len(k1d) // 2
    # Horizontal pass
    h_pad = np.pad(img, ((0, 0), (pad, pad)), mode="reflect")
    # Vectorized sliding sum along axis 1
    out_h = np.zeros_like(img, dtype=np.float64)
    for i, w in enumerate(k1d):
        out_h += w * h_pad[:, i : i + img.shape[1]]
    # Vertical pass
    v_pad = np.pad(out_h, ((pad, pad), (0, 0)), mode="reflect")
    out = np.zeros_like(img, dtype=np.float64)
    for i, w in enumerate(k1d):
        out += w * v_pad[i : i + img.shape[0], :]
    return out


def ssim_map_rgb(ref_rgb: np.ndarray, dut_rgb: np.ndarray, ksize: int = 11, sigma: float = 1.5) -> np.ndarray:
    """Wang et al. (2004) SSIM map averaged across R, G, B channels (HxW float64 in [-1, 1])."""
    r = np.asarray(ref_rgb, dtype=np.float64)
    d = np.asarray(dut_rgb, dtype=np.float64)
    h, w = r.shape[:2]
    eff_k = min(ksize, h if h % 2 == 1 else max(1, h - 1), w if w % 2 == 1 else max(1, w - 1))
    if eff_k < 3:
        # Degenerate tiny patch fallback: global SSIM
        c1 = (0.01 * 255.0) ** 2
        c2 = (0.03 * 255.0) ** 2
        vals = []
        for ch in range(3):
            x, y = r[:, :, ch], d[:, :, ch]
            mx, my = x.mean(), y.mean()
            vx, vy = x.var(), y.var()
            cov = ((x - mx) * (y - my)).mean()
            vals.append(((2 * mx * my + c1) * (2 * cov + c2)) / ((mx * mx + my * my + c1) * (vx + vy + c2)))
        return np.full((h, w), float(np.mean(vals)), dtype=np.float64)

    k1d = _gaussian_kernel_1d(eff_k, sigma)
    c1 = (0.01 * 255.0) ** 2
    c2 = (0.03 * 255.0) ** 2
    acc = np.zeros((h, w), dtype=np.float64)
    for ch in range(3):
        x = r[:, :, ch]
        y = d[:, :, ch]
        mu_x = _separable_convolve2d(x, k1d)
        mu_y = _separable_convolve2d(y, k1d)
        mu_x2 = mu_x * mu_x
        mu_y2 = mu_y * mu_y
        mu_xy = mu_x * mu_y
        sig_x2 = np.maximum(0.0, _separable_convolve2d(x * x, k1d) - mu_x2)
        sig_y2 = np.maximum(0.0, _separable_convolve2d(y * y, k1d) - mu_y2)
        sig_xy = _separable_convolve2d(x * y, k1d) - mu_xy
        num = (2.0 * mu_xy + c1) * (2.0 * sig_xy + c2)
        den = (mu_x2 + mu_y2 + c1) * (sig_x2 + sig_y2 + c2)
        acc += num / np.maximum(den, 1e-12)
    return acc / 3.0


def load_widgets(path: str | Path | list[Any] | None, scale: float = 1.0) -> list[dict[str, Any]]:
    """Load widget bounding boxes from JSON, ui-shots .jsonl, or Python list.

    Supports:
      - ui-shots JSONL: {"widget": 0, "name": "$btn", "kind": "button", "rect": [x, y, w, h]}
      - JSON objects:   {"id": 0, "name": "$btn", "kind": "button", "x": x, "y": y, "w": w, "h": h}
      - Tuples/lists:   [id, name, kind, x, y, w, h]
    """
    if path is None:
        return []
    raw_items: list[Any] = []
    if isinstance(path, (str, Path)):
        text = Path(path).read_text().strip()
        if not text:
            return []
        if text.startswith("[") or text.startswith("{"):
            try:
                parsed = json.loads(text)
                if isinstance(parsed, dict):
                    raw_items = parsed.get("widgets", [])
                elif isinstance(parsed, list):
                    raw_items = parsed
            except json.JSONDecodeError:
                # JSONL format (e.g., ui-shots *-controls.jsonl)
                for line in text.splitlines():
                    line = line.strip()
                    if line:
                        raw_items.append(json.loads(line))
        else:
            for line in text.splitlines():
                line = line.strip()
                if line:
                    raw_items.append(json.loads(line))
    else:
        raw_items = list(path)

    widgets: list[dict[str, Any]] = []
    for item in raw_items:
        if isinstance(item, dict):
            if "page" in item and "rect" not in item and "x" not in item:
                continue  # header line in ui-shots jsonl
            wid = item.get("id", item.get("widget", len(widgets)))
            name = str(item.get("name", f"widget_{wid}"))
            kind = str(item.get("kind", "unknown"))
            if "rect" in item:
                rx, ry, rw, rh = item["rect"]
            else:
                rx = item.get("x", 0)
                ry = item.get("y", 0)
                rw = item.get("w", item.get("width", 0))
                rh = item.get("h", item.get("height", 0))
            widgets.append(
                {
                    "id": wid,
                    "name": name,
                    "kind": kind,
                    "x": int(round(float(rx) * scale)),
                    "y": int(round(float(ry) * scale)),
                    "w": int(round(float(rw) * scale)),
                    "h": int(round(float(rh) * scale)),
                }
            )
        elif isinstance(item, (list, tuple)) and len(item) >= 7:
            wid, name, kind, rx, ry, rw, rh = item[:7]
            widgets.append(
                {
                    "id": wid,
                    "name": str(name),
                    "kind": str(kind),
                    "x": int(round(float(rx) * scale)),
                    "y": int(round(float(ry) * scale)),
                    "w": int(round(float(rw) * scale)),
                    "h": int(round(float(rh) * scale)),
                }
            )
    return widgets


def _estimate_local_shift(
    ref_lab: np.ndarray,
    dut_lab: np.ndarray,
    x: int,
    y: int,
    w: int,
    h: int,
    max_shift: int = 8,
) -> tuple[int, int, float, float]:
    """Find (dx, dy) in [-max_shift, max_shift] minimizing Lab error of DUT box against REF.

    Returns (dx, dy, zero_shift_mean_de, best_shift_mean_de).
    """
    H, W = ref_lab.shape[:2]
    x0 = max(0, x)
    y0 = max(0, y)
    x1 = min(W, x + w)
    y1 = min(H, y + h)
    bw, bh = x1 - x0, y1 - y0
    if bw <= 2 or bh <= 2:
        return 0, 0, 0.0, 0.0

    # Template from REF inside widget box; search in DUT around (x0, y0)
    tpl = ref_lab[y0:y1, x0:x1]
    zero_diff = np.sqrt(np.sum((dut_lab[y0:y1, x0:x1] - tpl) ** 2, axis=2))
    zero_de = float(zero_diff.mean())
    zero_max_de = float(zero_diff.max())
    best_de = zero_de
    best_dx, best_dy = 0, 0

    # Only run shift search when there is noticeable divergence (including small crisp sub-elements)
    if zero_de < 0.25 and zero_max_de <= 3.0:
        return 0, 0, zero_de, zero_de

    for dy in range(-max_shift, max_shift + 1):
        ny0 = y0 + dy
        ny1 = ny0 + bh
        if ny0 < 0 or ny1 > H:
            continue
        for dx in range(-max_shift, max_shift + 1):
            if dx == 0 and dy == 0:
                continue
            nx0 = x0 + dx
            nx1 = nx0 + bw
            if nx0 < 0 or nx1 > W:
                continue
            cand = dut_lab[ny0:ny1, nx0:nx1]
            de = float(np.sqrt(np.sum((cand - tpl) ** 2, axis=2)).mean())
            if de < best_de:
                best_de = de
                best_dx, best_dy = dx, dy
    return best_dx, best_dy, zero_de, best_de


def _classify_widget_divergence(
    ref_crop_rgb: np.ndarray,
    dut_crop_rgb: np.ndarray,
    mean_de: float,
    pct_over: float,
    local_ssim: float,
    dx: int,
    dy: int,
    zero_de: float,
    best_de: float,
    gates: dict[str, float],
) -> str:
    # 1. Pure position shift: enforce max_widget_shift_px even when a small sub-element shifts
    max_shift_gate = float(gates.get("max_widget_shift_px", 1.0))
    if max(abs(dx), abs(dy)) > max_shift_gate and zero_de >= 0.25 and best_de < zero_de * 0.45:
        return "widget_shifted"

    if (
        pct_over <= gates["max_widget_pct_over_threshold"]
        and mean_de <= gates["max_widget_mean_delta_e"]
        and local_ssim >= gates["min_widget_ssim"]
    ):
        return "ok"

    # 2. Blank / missing widget: ref has rich variance/detail while dut is nearly flat (or vice versa)
    ref_std = float(ref_crop_rgb.astype(np.float32).std())
    dut_std = float(dut_crop_rgb.astype(np.float32).std())
    if (ref_std > 10.0 and dut_std < ref_std * 0.25) or (dut_std > 10.0 and ref_std < dut_std * 0.25):
        return "blank_or_missing_widget"

    # 3. Color / hue / tint bug: grayscale luminance matches well (high luma corr / small luma diff)
    #    while full-RGB Lab dE76 is large!
    ref_luma = (0.299 * ref_crop_rgb[:, :, 0] + 0.587 * ref_crop_rgb[:, :, 1] + 0.114 * ref_crop_rgb[:, :, 2])
    dut_luma = (0.299 * dut_crop_rgb[:, :, 0] + 0.587 * dut_crop_rgb[:, :, 1] + 0.114 * dut_crop_rgb[:, :, 2])
    luma_mad = float(np.abs(ref_luma - dut_luma).mean())
    if mean_de > 2.5 and luma_mad < mean_de * 0.35:
        return "color_or_tint_mismatch"

    # 4. Clipped text or partial content drop
    return "content_or_text_mismatch"


def rank_widget_blame(
    ref_rgb: np.ndarray,
    dut_rgb: np.ndarray,
    de_map: np.ndarray,
    ssim_map: np.ndarray,
    mask: np.ndarray,
    widgets: list[dict[str, Any]],
    *,
    gates: dict[str, float],
    top_n: int = 10,
) -> list[dict[str, Any]]:
    """Compute per-widget perceptual/structural metrics and rank top-N offending widgets."""
    if not widgets:
        return []
    H, W = ref_rgb.shape[:2]
    ref_lab = srgb_to_lab(ref_rgb)
    dut_lab = srgb_to_lab(dut_rgb)
    thr = gates["delta_e_threshold"]

    ranked: list[dict[str, Any]] = []
    for w in widgets:
        x0 = max(0, int(w["x"]))
        y0 = max(0, int(w["y"]))
        x1 = min(W, int(w["x"] + w["w"]))
        y1 = min(H, int(w["y"] + w["h"]))
        if x1 <= x0 or y1 <= y0:
            continue
        w_mask = mask[y0:y1, x0:x1]
        n_px = int(w_mask.sum())
        if n_px == 0:
            continue
        w_de = de_map[y0:y1, x0:x1][w_mask]
        w_ssim = ssim_map[y0:y1, x0:x1][w_mask]
        mean_de = float(w_de.mean())
        p95_de = float(np.percentile(w_de, 95))
        max_de = float(w_de.max())
        over_px = int((w_de > thr).sum())
        pct_over = float(over_px * 100.0 / n_px)
        local_ssim = float(w_ssim.mean())

        dx, dy, zero_de, best_de = _estimate_local_shift(ref_lab, dut_lab, x0, y0, x1 - x0, y1 - y0)
        cause = _classify_widget_divergence(
            ref_rgb[y0:y1, x0:x1],
            dut_rgb[y0:y1, x0:x1],
            mean_de,
            pct_over,
            local_ssim,
            dx,
            dy,
            zero_de,
            best_de,
            gates,
        )
        # Blame score blends severity (dE + structural loss) and affected area
        blame_score = (over_px * max(mean_de, 1.0)) + ((1.0 - min(local_ssim, 1.0)) * n_px * 50.0)
        ranked.append(
            {
                "id": w["id"],
                "name": w["name"],
                "kind": w["kind"],
                "rect": [x0, y0, x1 - x0, y1 - y0],
                "pixels": n_px,
                "failing_pixels": over_px,
                "pct_over_threshold": round(pct_over, 3),
                "mean_delta_e76": round(mean_de, 3),
                "p95_delta_e76": round(p95_de, 3),
                "max_delta_e76": round(max_de, 3),
                "ssim": round(local_ssim, 5),
                "estimated_shift_px": [dx, dy],
                "likely_cause": cause,
                "failed": cause != "ok",
                "blame_score": round(blame_score, 2),
            }
        )
    ranked.sort(key=lambda r: (-r["blame_score"], -r["mean_delta_e76"], str(r["name"])))
    return ranked[:top_n]


def compare_ui_arrays(
    ref_rgb: np.ndarray,
    dut_rgb: np.ndarray,
    *,
    mask: np.ndarray | None = None,
    widgets: list[dict[str, Any]] | None = None,
    gates: dict[str, float] | None = None,
    top_n: int = 10,
    tile: int = 64,
) -> tuple[dict[str, Any], bool, list[str], np.ndarray]:
    """Compare two HxWx3 uint8 RGB frames and return (ui_metrics, passed, failures, de_map)."""
    ref_arr = np.asarray(ref_rgb, dtype=np.uint8)
    dut_arr = np.asarray(dut_rgb, dtype=np.uint8)
    if ref_arr.shape != dut_arr.shape or ref_arr.ndim != 3 or ref_arr.shape[2] != 3:
        raise ValueError(f"Expected identical HxWx3 RGB arrays, got {ref_arr.shape} vs {dut_arr.shape}")

    g = dict(DEFAULT_UI_GATES)
    if gates:
        g.update(gates)

    h, w = ref_arr.shape[:2]
    m = np.ones((h, w), dtype=bool) if mask is None else np.asarray(mask, dtype=bool)
    if m.shape != (h, w) or not m.any():
        raise ValueError("Invalid or empty comparison mask")

    de = delta_e76_map(ref_arr, dut_arr)
    # Prevent occluded/masked-out pixels (e.g. below visible_height) from bleeding across Gaussian SSIM borders.
    dut_for_ssim = np.where(m[:, :, None], dut_arr, ref_arr)
    sm = ssim_map_rgb(ref_arr, dut_for_ssim)

    de_vals = de[m]
    sm_vals = sm[m]
    thr = g["delta_e_threshold"]
    changed = (de > thr) & m
    pct_over_thr = float(changed.sum() * 100.0 / m.sum())
    pct_gt_3 = float(((de > 3.0) & m).sum() * 100.0 / m.sum())
    mean_de = float(de_vals.mean())
    p95_de = float(np.percentile(de_vals, 95))
    max_de = float(de_vals.max())
    mean_ssim = float(sm_vals.mean())

    # Tile-level summary (compatible with face-diff.py workflows when no widget JSON is available)
    tiles: list[dict[str, Any]] = []
    for y in range(0, h, tile):
        for x in range(0, w, tile):
            y2, x2 = min(y + tile, h), min(x + tile, w)
            inc = int(m[y:y2, x:x2].sum())
            if inc:
                cnt = int(changed[y:y2, x:x2].sum())
                tiles.append(
                    {
                        "rect": [x, y, x2, y2],
                        "pixels": cnt,
                        "percent": round(cnt * 100.0 / inc, 2),
                        "mean_delta_e76": round(float(de[y:y2, x:x2][m[y:y2, x:x2]].mean()), 2),
                    }
                )
    tiles.sort(key=lambda t: (-t["pixels"], -t["mean_delta_e76"]))

    widget_blame = rank_widget_blame(
        ref_arr, dut_arr, de, sm, m, widgets or [], gates=g, top_n=top_n
    )
    failing_widgets = [wb for wb in widget_blame if wb["failed"]]

    failures: list[str] = []
    if pct_over_thr > g["max_pct_over_threshold"]:
        failures.append(f"pct_delta_e_gt_{thr:g}={pct_over_thr:.3f}% exceeds {g['max_pct_over_threshold']}%")
    if mean_de > g["max_mean_delta_e"]:
        failures.append(f"mean_delta_e76={mean_de:.3f} exceeds {g['max_mean_delta_e']}")
    if p95_de > g["max_p95_delta_e"]:
        failures.append(f"p95_delta_e76={p95_de:.3f} exceeds {g['max_p95_delta_e']}")
    if mean_ssim < g["min_ssim"]:
        failures.append(f"ssim={mean_ssim:.5f} below {g['min_ssim']}")
    if failing_widgets:
        top = failing_widgets[0]
        failures.append(
            f"widget_blame: {len(failing_widgets)} failing widget(s); top='{top['name']}' "
            f"(id={top['id']}, cause={top['likely_cause']}, mean_dE={top['mean_delta_e76']}, "
            f"ssim={top['ssim']}, shift={top['estimated_shift_px']})"
        )

    metrics: dict[str, Any] = {
        "size": [w, h],
        "compared_pixels": int(m.sum()),
        "delta_e76_threshold": thr,
        "mean_delta_e76": round(mean_de, 4),
        "p95_delta_e76": round(p95_de, 4),
        "max_delta_e76": round(max_de, 4),
        "pct_delta_e_gt_3": round(pct_gt_3, 4),
        "pct_over_threshold": round(pct_over_thr, 4),
        "ssim": round(mean_ssim, 6),
        "top_tiles": tiles[:5],
        "widget_count": len(widgets or []),
        "failing_widget_count": len(failing_widgets),
        "widget_blame": widget_blame,
    }
    return metrics, len(failures) == 0, failures, de


def align_crop_in_reference(dut_rgb: np.ndarray, ref_rgb: np.ndarray) -> tuple[np.ndarray, tuple[int, int]]:
    """When reference screenshot is larger than DUT face (e.g. Kontakt/UVI host chrome around face),
    find the best-matching crop of dut_rgb inside ref_rgb using RGB Lab coarse-to-fine search."""
    dh, dw = dut_rgb.shape[:2]
    rh, rw = ref_rgb.shape[:2]
    if (rh, rw) == (dh, dw):
        return ref_rgb, (0, 0)
    if rh < dh or rw < dw:
        raise ValueError(f"Reference image ({rw}x{rh}) is smaller than DUT face ({dw}x{dh})")

    # Coarse search on 4x downsampled top strip (preserving RGB channels — never grayscale!)
    strip_h = min(120, dh)
    dut_s = dut_rgb[:strip_h:4, ::4].astype(np.float32)
    ref_s = ref_rgb[::4, ::4].astype(np.float32)
    sh, sw = dut_s.shape[:2]
    best_pos = (0, 0)
    best_err = 1e18
    max_y = min(ref_s.shape[0] - sh, max(0, (rh - dh) // 4))
    max_x = min(ref_s.shape[1] - sw, max(0, (rw - dw) // 4))
    for y in range(0, max_y + 1):
        for x in range(0, max_x + 1):
            err = float(np.abs(ref_s[y : y + sh, x : x + sw] - dut_s).mean())
            if err < best_err:
                best_err = err
                best_pos = (x * 4, y * 4)

    # Fine 1-pixel refinement around coarse match
    cx, cy = best_pos
    dut_f = dut_rgb[:strip_h].astype(np.float32)
    ref_f = ref_rgb.astype(np.float32)
    best_err = 1e18
    bx, by = cx, cy
    for y in range(max(0, cy - 6), min(rh - dh, cy + 6) + 1):
        for x in range(max(0, cx - 6), min(rw - dw, cx + 6) + 1):
            err = float(np.abs(ref_f[y : y + strip_h, x : x + dw] - dut_f).mean())
            if err < best_err:
                best_err = err
                bx, by = x, y
    return ref_rgb[by : by + dh, bx : bx + dw], (bx, by)


def save_blame_overlay(
    dut_rgb: np.ndarray,
    de_map: np.ndarray,
    widget_blame: list[dict[str, Any]],
    out_path: str | Path,
    threshold: float = 3.0,
) -> None:
    """Render side-by-side / annotated diagnostic overlay highlighting failing pixels & blamed widgets."""
    img = dut_rgb.copy()
    hot = de_map > threshold
    # Tint failing pixels magenta-red proportionally to dE
    alpha = np.clip((de_map - threshold) / 25.0, 0.25, 0.75)[..., None]
    tint = np.array([255.0, 32.0, 96.0], dtype=np.float32)
    blended = (img.astype(np.float32) * (1.0 - alpha) + tint * alpha).astype(np.uint8)
    img[hot] = blended[hot]

    pil_img = Image.fromarray(img)
    draw = ImageDraw.Draw(pil_img)
    for rank, wb in enumerate(widget_blame, 1):
        if not wb["failed"]:
            continue
        x, y, w, h = wb["rect"]
        color = (255, 40, 40) if rank == 1 else (255, 190, 0)
        draw.rectangle([x, y, x + w, y + h], outline=color, width=2)
    Path(out_path).parent.mkdir(parents=True, exist_ok=True)
    pil_img.save(out_path)


def compare_ui_files(
    ref_path: str | Path,
    dut_path: str | Path,
    *,
    widgets_path: str | Path | None = None,
    mask_path: str | Path | None = None,
    ref_idle2_path: str | Path | None = None,
    visible_height: int | None = None,
    scale: float = 1.0,
    auto_crop_ref: bool = False,
    diff_img_out: str | Path | None = None,
    gates: dict[str, float] | None = None,
    target_format: str = "kontakt",
    reference_binary: str | dict[str, Any] = "unknown",
    patch: str | dict[str, Any] = "unknown",
    symbols_exercised: list[str] | None = None,
    state_name: str = "initial",
) -> dict[str, Any]:
    """Compare one reference PNG vs DUT PNG and return a canonical L3 UI receipt."""
    ref_raw = np.asarray(Image.open(ref_path).convert("RGB"))
    dut_arr = np.asarray(Image.open(dut_path).convert("RGB"))

    crop_offset = (0, 0)
    if auto_crop_ref and ref_raw.shape != dut_arr.shape:
        ref_arr, crop_offset = align_crop_in_reference(dut_arr, ref_raw)
    else:
        ref_arr = ref_raw

    h, w = ref_arr.shape[:2]
    mask = np.ones((h, w), dtype=bool)
    if mask_path is not None:
        m_img = np.asarray(Image.open(mask_path).convert("L"))
        mask &= m_img != 0
    if ref_idle2_path is not None:
        ref2_raw = np.asarray(Image.open(ref_idle2_path).convert("RGB"))
        if crop_offset != (0, 0):
            cx, cy = crop_offset
            ref2_arr = ref2_raw[cy : cy + h, cx : cx + w]
        else:
            ref2_arr = ref2_raw
        # Mask out pixels that move between two idle frames (animated meters/playheads)
        dynamic = delta_e76_map(ref_arr, ref2_arr) > 2.0
        mask &= ~dynamic
    if visible_height is not None:
        mask[visible_height:] = False

    widgets = load_widgets(widgets_path, scale=scale)
    ui_metrics, passed, failures, de_map = compare_ui_arrays(
        ref_arr, dut_arr, mask=mask, widgets=widgets, gates=gates
    )
    ui_metrics["state"] = state_name
    ui_metrics["crop_offset"] = list(crop_offset)

    if diff_img_out is not None:
        thr = (gates or {}).get("delta_e_threshold", DEFAULT_UI_GATES["delta_e_threshold"])
        save_blame_overlay(dut_arr, de_map, ui_metrics["widget_blame"], diff_img_out, threshold=thr)

    sha_inputs: dict[str, str | None] = {
        "ref_png": receipts.sha256_file(ref_path),
        "dut_png": receipts.sha256_file(dut_path),
    }
    if widgets_path is not None:
        sha_inputs["widgets"] = receipts.sha256_file(widgets_path)

    return receipts.build_l3_receipt(
        target_format=target_format,
        reference_binary=reference_binary,
        patch=patch,
        symbols_exercised=symbols_exercised,
        audio_metrics=None,
        midi_metrics=None,
        ui_metrics=ui_metrics,
        passed=passed,
        mode="ui",
        failures=failures,
        sha256_inputs=sha_inputs,
        scenario=state_name,
    )


def compare_ui_sequence(
    steps: list[dict[str, Any]],
    *,
    target_format: str = "kontakt",
    reference_binary: str | dict[str, Any] = "unknown",
    patch: str | dict[str, Any] = "unknown",
    symbols_exercised: list[str] | None = None,
    scale: float = 1.0,
    auto_crop_ref: bool = False,
    gates: dict[str, float] | None = None,
) -> dict[str, Any]:
    """Compare an interactive multi-state UI sequence (initial + .drive click/drag/tab/menu steps).

    Each step dict:
      {"state": "initial"|"tab_fx"|..., "ref": path_or_ndarray, "dut": path_or_ndarray,
       "widgets": optional_path_or_list, "action": optional_desc}

    Verifies BOTH:
      1. Every state frame passes CIE dE76 + SSIM + per-widget blame gates.
      2. Every state transition k-1 -> k has matching before->after change masks
         (catches unresponsive buttons/tabs/knobs where ref changed but dut stayed static!).
    """
    if not steps:
        raise ValueError("UI sequence must have at least one step")

    step_reports: list[dict[str, Any]] = []
    all_failures: list[str] = []
    sha_inputs: dict[str, str | None] = {}
    prev_ref: np.ndarray | None = None
    prev_dut: np.ndarray | None = None

    for idx, step in enumerate(steps):
        state_name = str(step.get("state", f"step_{idx}"))
        ref_src = step["ref"]
        dut_src = step["dut"]
        if isinstance(ref_src, (str, Path)):
            ref_raw = np.asarray(Image.open(ref_src).convert("RGB"))
            sha_inputs[f"step_{idx}_{state_name}_ref"] = receipts.sha256_file(ref_src)
        else:
            ref_raw = np.asarray(ref_src, dtype=np.uint8)
        if isinstance(dut_src, (str, Path)):
            dut_arr = np.asarray(Image.open(dut_src).convert("RGB"))
            sha_inputs[f"step_{idx}_{state_name}_dut"] = receipts.sha256_file(dut_src)
        else:
            dut_arr = np.asarray(dut_src, dtype=np.uint8)

        if auto_crop_ref and ref_raw.shape != dut_arr.shape:
            ref_arr, _ = align_crop_in_reference(dut_arr, ref_raw)
        else:
            ref_arr = ref_raw

        widgets = load_widgets(step.get("widgets"), scale=scale)
        m, passed, fails, _de = compare_ui_arrays(ref_arr, dut_arr, widgets=widgets, gates=gates)

        transition_metrics: dict[str, Any] | None = None
        if prev_ref is not None and prev_dut is not None and prev_ref.shape == ref_arr.shape:
            ref_delta = delta_e76_map(prev_ref, ref_arr) > 3.0
            dut_delta = delta_e76_map(prev_dut, dut_arr) > 3.0
            union = int((ref_delta | dut_delta).sum())
            inter = int((ref_delta & dut_delta).sum())
            iou = float(inter / union) if union > 0 else 1.0
            ref_changed_px = int(ref_delta.sum())
            dut_changed_px = int(dut_delta.sum())
            transition_metrics = {
                "action": step.get("action"),
                "ref_changed_pixels": ref_changed_px,
                "dut_changed_pixels": dut_changed_px,
                "transition_mask_iou": round(iou, 4),
            }
            if ref_changed_px > 20 and iou < 0.75:
                msg = (
                    f"state '{state_name}': interactive transition mismatch "
                    f"(ref_changed={ref_changed_px}px, dut_changed={dut_changed_px}px, iou={iou:.3f})"
                )
                fails.append(msg)
                passed = False

        for f in fails:
            all_failures.append(f"[{state_name}] {f}")

        step_reports.append(
            {
                "state": state_name,
                "action": step.get("action"),
                "passed": passed,
                "failures": fails,
                "metrics": m,
                "transition": transition_metrics,
            }
        )
        prev_ref, prev_dut = ref_arr, dut_arr

    worst_mean_de = max(s["metrics"]["mean_delta_e76"] for s in step_reports)
    worst_p95_de = max(s["metrics"]["p95_delta_e76"] for s in step_reports)
    worst_pct = max(s["metrics"]["pct_delta_e_gt_3"] for s in step_reports)
    min_ssim = min(s["metrics"]["ssim"] for s in step_reports)

    ui_metrics = {
        "sequence_length": len(step_reports),
        "states_passed": sum(1 for s in step_reports if s["passed"]),
        "worst_mean_delta_e76": worst_mean_de,
        "worst_p95_delta_e76": worst_p95_de,
        "worst_pct_delta_e_gt_3": worst_pct,
        "min_ssim": min_ssim,
        "steps": step_reports,
    }
    return receipts.build_l3_receipt(
        target_format=target_format,
        reference_binary=reference_binary,
        patch=patch,
        symbols_exercised=symbols_exercised,
        audio_metrics=None,
        midi_metrics=None,
        ui_metrics=ui_metrics,
        passed=len(all_failures) == 0,
        mode="ui_sequence",
        failures=all_failures,
        sha256_inputs=sha_inputs,
        scenario=f"{len(step_reports)}_state_interactive",
    )


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ref", type=Path, help="Reference screenshot PNG")
    ap.add_argument("--dut", type=Path, help="DUT (KONTRA) screenshot PNG")
    ap.add_argument("--widgets", type=Path, help="Widget bounding-box JSON or ui-shots .jsonl")
    ap.add_argument("--mask", type=Path, help="Optional binary mask PNG (nonzero pixels compared)")
    ap.add_argument("--ref-idle2", type=Path, help="Optional second idle ref PNG to auto-mask animated meters")
    ap.add_argument("--sequence", type=Path, help="Interactive multi-state sequence JSON manifest")
    ap.add_argument("--scale", type=float, default=1.0, help="Device/UI scale multiplier for widget rects")
    ap.add_argument("--visible-height", type=int, default=None)
    ap.add_argument("--auto-crop-ref", action="store_true", help="Locate DUT face inside larger host screenshot")
    ap.add_argument("--threshold", type=float, default=3.0, help="CIE dE76 threshold (default 3.0)")
    ap.add_argument("--diff-img", type=Path, help="Optional annotated blame overlay PNG output")
    ap.add_argument("--format", dest="target_format", default="kontakt", help="kontakt|uvi|sd3")
    ap.add_argument("--ref-bin", default="unknown", help="Reference binary name or path")
    ap.add_argument("--patch", default="unknown", help="Patch name or path")
    ap.add_argument("--symbols", default="", help="Comma-separated UI symbols exercised")
    ap.add_argument("--state", default="initial", help="State name for single-frame comparison")
    ap.add_argument("--receipt", type=Path, help="Output L3 UI differential receipt JSON")
    args = ap.parse_args(argv)

    symbols = [s.strip() for s in args.symbols.split(",") if s.strip()]
    gates = {"delta_e_threshold": args.threshold}

    if args.sequence:
        seq_data = json.loads(args.sequence.read_text())
        steps = seq_data["steps"] if isinstance(seq_data, dict) else seq_data
        receipt = compare_ui_sequence(
            steps,
            target_format=args.target_format,
            reference_binary=args.ref_bin,
            patch=args.patch,
            symbols_exercised=symbols,
            scale=args.scale,
            auto_crop_ref=args.auto_crop_ref,
            gates=gates,
        )
    elif args.ref and args.dut:
        receipt = compare_ui_files(
            args.ref,
            args.dut,
            widgets_path=args.widgets,
            mask_path=args.mask,
            ref_idle2_path=args.ref_idle2,
            visible_height=args.visible_height,
            scale=args.scale,
            auto_crop_ref=args.auto_crop_ref,
            diff_img_out=args.diff_img,
            gates=gates,
            target_format=args.target_format,
            reference_binary=args.ref_bin,
            patch=args.patch,
            symbols_exercised=symbols,
            state_name=args.state,
        )
    else:
        ap.error("Provide either (--ref REF.png --dut DUT.png) or --sequence SEQ.json")
        return 2

    if args.receipt:
        receipts.write_l3_receipt(args.receipt, receipt)
    print(json.dumps(receipt, indent=2))
    return 0 if receipt["verdict"]["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
