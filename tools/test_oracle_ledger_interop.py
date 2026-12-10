#!/usr/bin/env python3
"""End-to-end cross-lane interop tests: tools/oracle (l3.v1 receipts) <-> tools/parity_ledger (ledger.py).

Verifies that:
  1. Real `l3.v1` audio receipts from `compare.compare_pair()` promote exercised wired symbols to L3
     while disqualified L0 symbols stay L0.
  2. Real `l3.v1` UI receipts from `ui_diff.compare_ui_files()` and `ui_diff.compare_ui_sequence()`
     promote exercised wired symbols to L3.
  3. `ledger.py` strictly REJECTS receipts with:
     (a) failing verdict (`verdict.passed == False` or raw string `"fail"` / `"pass"`)
     (b) tampered `sha256_inputs` (bad hex OR valid-looking modified 64-hex hash caught by `integrity_sha256`)
     (c) wrong / stale / `"unknown"` `commit_sha`
     (d) missing BOTH `audio_metrics` and `ui_metrics` (or silent audio metrics)
     (e) missing or tampered `integrity_sha256`
     (f) unsupported `receipt_version`
"""

from __future__ import annotations

import copy
import json
import pathlib
import sys
import tempfile
import unittest

import numpy as np
from PIL import Image, ImageDraw

TOOLS_DIR = pathlib.Path(__file__).resolve().parent
KONTRA_ROOT = TOOLS_DIR.parent
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))
if str(TOOLS_DIR / "oracle") not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR / "oracle"))

from oracle import compare, receipts, ui_diff  # noqa: E402
from parity_ledger import ledger  # noqa: E402


def _make_stereo_wav_pair(root: pathlib.Path, *, invert_dut_left: bool = False) -> tuple[pathlib.Path, pathlib.Path]:
    sr = compare.RATE
    t = np.arange(sr // 2, dtype=np.float64) / sr
    env = np.where(t >= 0.02, np.exp(-(t - 0.02) * 4.0), 0.0)
    sig_l = 0.45 * np.sin(2.0 * np.pi * 440.0 * t) * env
    sig_r = 0.35 * np.sin(2.0 * np.pi * 660.0 * t) * env
    ref = np.vstack([sig_l, sig_r])
    dut = np.vstack([-sig_l if invert_dut_left else sig_l, sig_r])
    ref_p = root / "ref.wav"
    dut_p = root / "dut.wav"
    compare.write_wav_f32(ref_p, ref, sr)
    compare.write_wav_f32(dut_p, dut, sr)
    return ref_p, dut_p


def _make_ui_png_pair(root: pathlib.Path, *, color_mismatch: bool = False) -> tuple[pathlib.Path, pathlib.Path]:
    def render(color: tuple[int, int, int]) -> Image.Image:
        img = Image.new("RGB", (120, 80), (30, 32, 36))
        dr = ImageDraw.Draw(img)
        dr.rectangle([20, 20, 100, 60], fill=color, outline=(200, 200, 210), width=2)
        return img

    ref_p = root / "ref.png"
    dut_p = root / "dut.png"
    render((40, 150, 60)).save(ref_p)
    render((230, 45, 102) if color_mismatch else (40, 150, 60)).save(dut_p)
    return ref_p, dut_p


class TestOracleLedgerInterop(unittest.TestCase):
    def test_valid_audio_and_ui_l3_receipts_promote_to_l3(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            rdir = root / "receipts"
            rdir.mkdir()

            # 1. Real compare_pair() audio receipt
            ref_wav, dut_wav = _make_stereo_wav_pair(root)
            audio_rec = compare.compare_pair(
                ref_wav,
                dut_wav,
                mode="linear",
                target_format="kontakt",
                reference_binary="Kontakt 8.vst3",
                patch="micro_volume.nki",
                symbols_exercised=[
                    "kontakt.par.ENGINE_PAR_VOLUME",
                    "kontakt.par.ENGINE_PAR_POST_FX_SLOT",  # HeldOnly -> MUST stay L0!
                ],
            )
            self.assertTrue(audio_rec["verdict"]["passed"])
            receipts.write_l3_receipt(rdir / "audio_ok.json", audio_rec)

            # 2. Real compare_ui_files() UI receipt
            ref_png, dut_png = _make_ui_png_pair(root)
            ui_rec = ui_diff.compare_ui_files(
                ref_png,
                dut_png,
                target_format="kontakt",
                reference_binary="Kontakt 8.vst3",
                patch="micro_ui.nki",
                symbols_exercised=["kontakt.ui.ui_knob"],
            )
            self.assertTrue(ui_rec["verdict"]["passed"])
            receipts.write_l3_receipt(rdir / "ui_ok.json", ui_rec)

            # 3. Real compare_ui_sequence() multi-state UI receipt
            seq_rec = ui_diff.compare_ui_sequence(
                [
                    {"state": "initial", "ref": ref_png, "dut": dut_png},
                    {"state": "after_click", "action": "click", "ref": ref_png, "dut": dut_png},
                ],
                target_format="uvi",
                reference_binary="UVIWorkstation.vst3",
                patch="micro_seq.uvip",
                symbols_exercised=["uvi.lua.fn.playNote"],
            )
            self.assertTrue(seq_rec["verdict"]["passed"])
            receipts.write_l3_receipt(rdir / "ui_seq_ok.json", seq_rec)

            data = ledger.compute_ledger(KONTRA_ROOT, receipts_dir=rdir)
            by_id = {e["id"]: e for e in data["entries"]}

            self.assertEqual(by_id["kontakt.par.ENGINE_PAR_VOLUME"]["tier"], "L3")
            self.assertIsNotNone(by_id["kontakt.par.ENGINE_PAR_VOLUME"]["l3_receipt"])
            self.assertEqual(by_id["kontakt.ui.ui_knob"]["tier"], "L3")
            self.assertEqual(by_id["uvi.lua.fn.playNote"]["tier"], "L3")
            # Disqualified L0 symbol MUST NEVER be promoted by an L3 receipt
            self.assertEqual(by_id["kontakt.par.ENGINE_PAR_POST_FX_SLOT"]["tier"], "L0")

    def test_rejects_failing_tampered_wrong_commit_and_empty_metrics_receipts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = pathlib.Path(td)
            ok_dir = root / "ok_inputs"
            ok_dir.mkdir()
            ref_wav, dut_wav = _make_stereo_wav_pair(ok_dir)
            base_ok = compare.compare_pair(
                ref_wav,
                dut_wav,
                mode="linear",
                target_format="kontakt",
                reference_binary="Kontakt 8.vst3",
                patch="micro.nki",
                symbols_exercised=["kontakt.par.ENGINE_PAR_PAN"],
            )
            self.assertTrue(base_ok["verdict"]["passed"])

            fail_dir = root / "fail_inputs"
            fail_dir.mkdir()
            rw_f, dw_f = _make_stereo_wav_pair(fail_dir, invert_dut_left=True)
            real_fail = compare.compare_pair(
                rw_f,
                dw_f,
                mode="linear",
                target_format="kontakt",
                reference_binary="Kontakt 8.vst3",
                patch="micro_fail.nki",
                symbols_exercised=["kontakt.par.ENGINE_PAR_PAN"],
            )
            self.assertFalse(real_fail["verdict"]["passed"])

            # Build every adversarial attack variant
            attacks: dict[str, dict] = {
                "a_real_fail": real_fail,
                "a_string_fail": {**copy.deepcopy(base_ok), "verdict": "fail"},
                "a_spoofed_string_pass": {**copy.deepcopy(base_ok), "verdict": "pass"},
                "b_tampered_sha256_bad_hex": {
                    **copy.deepcopy(base_ok),
                    "sha256_inputs": {"ref_wav": "not-hex", "dut_wav": "not-hex"},
                },
                "b_tampered_sha256_valid_hex_breaks_integrity": {
                    **copy.deepcopy(base_ok),
                    "sha256_inputs": {"ref_wav": "0" * 64, "dut_wav": "1" * 64},
                },
                "b_wrong_commit_sha_resigned": self._resign({**copy.deepcopy(base_ok), "commit_sha": "deadbeef00"}),
                "b_unknown_commit_sha_resigned": self._resign({**copy.deepcopy(base_ok), "commit_sha": "unknown"}),
                "c_missing_audio_and_ui_metrics_resigned": self._resign(
                    {**copy.deepcopy(base_ok), "audio_metrics": None, "ui_metrics": None}
                ),
                "c_silent_audio_metrics_resigned": self._resign(
                    {
                        **copy.deepcopy(base_ok),
                        "audio_metrics": {"silent": "dut", "null_db": -120.0, "stft_db": 0.0, "left_rms_delta_db": 0.0, "right_rms_delta_db": 0.0},
                    }
                ),
                "d_missing_integrity_sha256": {k: v for k, v in base_ok.items() if k != "integrity_sha256"},
                "e_wrong_receipt_version_resigned": self._resign({**copy.deepcopy(base_ok), "receipt_version": "l3.v999"}),
            }

            for name, payload in attacks.items():
                rdir = root / f"case_{name}"
                rdir.mkdir()
                (rdir / f"{name}.json").write_text(json.dumps(payload, indent=2), encoding="utf-8")
                loaded = ledger._load_l3_receipts(KONTRA_ROOT, receipts_dir=rdir)
                self.assertEqual(
                    loaded,
                    {},
                    f"Attack receipt {name!r} MUST be rejected by ledger._load_l3_receipts(), got {loaded}",
                )

    @staticmethod
    def _resign(payload: dict) -> dict:
        payload = copy.deepcopy(payload)
        payload["integrity_sha256"] = receipts.compute_receipt_integrity_sha256(payload)
        return payload


if __name__ == "__main__":
    unittest.main()
