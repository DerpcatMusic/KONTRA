#!/usr/bin/env python3
"""Adversarial mutation tests for tools/oracle/compare.py and L3 receipts.

Proves the comparator FAILS on real DSP/scripting defects that mono/loose gates hide:
  (a) L/R channel swap (identical mono sum!) and right-channel gain error (gl vs gr)
  (b) 10-sample onset jitter
  (c) 2 dB shelf EQ coloration (in both linear and nonlinear modes)
  (d) wrong release tail decay (in both linear and nonlinear modes)
  (e) missing or shifted MIDI-out note
And PASSES on identical and sub-noise-floor (-70 dB) stereo renders.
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

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import compare  # noqa: E402
import receipts  # noqa: E402

RATE = compare.RATE


def synth_stereo_note(
    duration_s: float = 1.2,
    onset_s: float = 0.05,
    sustain_s: float = 0.5,
    release_tau_s: float = 0.18,
    gl: float = 0.8,
    gr: float = 0.45,
) -> np.ndarray:
    """Rich harmonic asymmetric stereo test signal with clean attack, sustain, and exp release."""
    n = int(round(duration_s * RATE))
    t = np.arange(n, dtype=np.float64) / RATE
    onset_i = int(round(onset_s * RATE))
    rel_i = int(round((onset_s + sustain_s) * RATE))

    # Build harmonic complex tones (different harmonic balance L vs R so L!=R even if normalized)
    sig_l = np.zeros(n, dtype=np.float64)
    sig_r = np.zeros(n, dtype=np.float64)
    for k in range(1, 18):
        f_l = 220.0 * k
        f_r = 330.0 * k
        amp = 1.0 / (k ** 1.15)
        sig_l += amp * np.sin(2.0 * math.pi * f_l * t + 0.13 * k)
        sig_r += amp * np.sin(2.0 * math.pi * f_r * t + 0.41 * k)

    # Normalize carriers to unit peak before envelope
    sig_l /= max(np.abs(sig_l).max(), 1e-9)
    sig_r /= max(np.abs(sig_r).max(), 1e-9)

    env = np.zeros(n, dtype=np.float64)
    att_len = int(round(0.004 * RATE))
    env[onset_i : onset_i + att_len] = np.linspace(0.0, 1.0, att_len)
    env[onset_i + att_len : rel_i] = 1.0
    t_rel = np.arange(n - rel_i, dtype=np.float64) / RATE
    env[rel_i:] = np.exp(-t_rel / max(release_tau_s, 1e-4))

    return np.vstack([gl * sig_l * env, gr * sig_r * env])


def apply_high_shelf_fft(stereo: np.ndarray, cutoff_hz: float = 1200.0, gain_db: float = 2.0) -> np.ndarray:
    """Apply a smooth zero-phase high-shelf EQ coloration (+gain_db above cutoff_hz)."""
    n = stereo.shape[1]
    freqs = np.fft.rfftfreq(n, 1.0 / RATE)
    # Smooth logistic transition in log-frequency space
    x = np.log2(np.maximum(freqs, 1.0) / cutoff_hz)
    shelf_db = gain_db / (1.0 + np.exp(-4.0 * x))
    gain = 10.0 ** (shelf_db / 20.0)
    out = np.empty_like(stereo)
    for c in (0, 1):
        spec = np.fft.rfft(stereo[c])
        out[c] = np.fft.irfft(spec * gain, n=n)
    return out


class TestStereoAudioComparator(unittest.TestCase):
    def test_no_mono_collapse_in_source(self) -> None:
        src = (HERE / "compare.py").read_text()
        self.assertNotIn("mean(axis=0)", src, "compare.py must never collapse stereo to mono")

    def test_passes_identical_stereo(self) -> None:
        ref = synth_stereo_note()
        metrics, passed, failures = compare.compare_stereo_arrays(ref, ref.copy(), mode="linear")
        self.assertTrue(passed, f"Expected pass, got failures: {failures}")
        self.assertEqual(metrics["onset_lag_samples"], 0)
        self.assertLessEqual(metrics["null_db"], -100.0)
        self.assertAlmostEqual(metrics["left_rms_delta_db"], 0.0, places=4)
        self.assertAlmostEqual(metrics["right_rms_delta_db"], 0.0, places=4)
        self.assertAlmostEqual(metrics["mid_rms_delta_db"], 0.0, places=4)
        self.assertAlmostEqual(metrics["side_rms_delta_db"], 0.0, places=4)
        self.assertAlmostEqual(metrics["stereo_balance_delta_db"], 0.0, places=4)
        self.assertAlmostEqual(metrics["stft_db"], 0.0, places=4)
        self.assertAlmostEqual(metrics["env_db"], 0.0, places=4)

    def test_passes_sub_noise_floor_stereo(self) -> None:
        rng = np.random.default_rng(42)
        ref = synth_stereo_note()
        # -70 dB noise relative to full scale (signal RMS is around -12 dB -> ~ -58 dB null)
        noise = rng.standard_normal(ref.shape) * (10.0 ** (-78.0 / 20.0))
        dut = ref + noise
        metrics, passed, failures = compare.compare_stereo_arrays(ref, dut, mode="linear")
        self.assertTrue(passed, f"Expected sub-noise-floor pass, got failures: {failures} metrics={metrics}")
        self.assertLessEqual(metrics["null_db"], -55.0)
        self.assertLessEqual(metrics["stft_db"], 0.1)

    def test_fails_lr_pan_swap_despite_identical_mono_sum(self) -> None:
        ref = synth_stereo_note(gl=0.85, gr=0.35)
        dut = ref[[1, 0], :].copy()
        # Sanity check: mono sum (L+R) is literally identical!
        np.testing.assert_allclose(ref[0] + ref[1], dut[0] + dut[1], atol=1e-12)
        for mode in ("linear", "nonlinear"):
            metrics, passed, failures = compare.compare_stereo_arrays(ref, dut, mode=mode)
            self.assertFalse(passed, f"L/R swap MUST fail in {mode} mode! metrics={metrics}")
            self.assertGreater(abs(metrics["stereo_balance_delta_db"]), 5.0)
            self.assertGreater(abs(metrics["left_rms_delta_db"]), 3.0)
            self.assertGreater(abs(metrics["right_rms_delta_db"]), 3.0)

    def test_fails_equal_rms_lr_swap(self) -> None:
        """Even when L and R have identical RMS (gl == gr), swapping distinct stereo channels MUST fail."""
        ref = synth_stereo_note(gl=0.6, gr=0.6)
        dut = ref[[1, 0], :].copy()
        metrics, passed, failures = compare.compare_stereo_arrays(ref, dut, mode="linear")
        self.assertFalse(passed, f"Equal-RMS L/R swap MUST fail! metrics={metrics}")
        self.assertGreater(metrics["null_db"], -10.0)
        self.assertGreater(metrics["stft_db"], 1.0)

    def test_fails_right_channel_gain_error(self) -> None:
        ref = synth_stereo_note(gl=0.7, gr=0.7)
        dut = ref.copy()
        dut[1] *= 10.0 ** (1.5 / 20.0)  # +1.5 dB on Right channel only
        for mode in ("linear", "nonlinear"):
            metrics, passed, failures = compare.compare_stereo_arrays(ref, dut, mode=mode)
            self.assertFalse(passed, f"Right-channel gain error MUST fail in {mode} mode")
            self.assertAlmostEqual(metrics["left_rms_delta_db"], 0.0, places=2)
            self.assertAlmostEqual(metrics["right_rms_delta_db"], 1.5, places=2)
            self.assertAlmostEqual(metrics["stereo_balance_delta_db"], -1.5, places=2)

    def test_fails_10_sample_onset_jitter(self) -> None:
        ref = synth_stereo_note()
        dut = np.zeros_like(ref)
        dut[:, 10:] = ref[:, :-10]  # 10-sample delay (~0.21 ms)
        for mode in ("linear", "nonlinear"):
            metrics, passed, failures = compare.compare_stereo_arrays(ref, dut, mode=mode)
            self.assertFalse(passed, f"10-sample onset jitter MUST fail in {mode} mode")
            self.assertEqual(metrics["onset_lag_samples"], 10)
            self.assertTrue(any("onset_lag_samples" in f for f in failures), failures)

    def test_fails_2db_shelf_eq_coloration(self) -> None:
        ref = synth_stereo_note()
        dut = apply_high_shelf_fft(ref, cutoff_hz=1200.0, gain_db=2.0)
        for mode in ("linear", "nonlinear"):
            metrics, passed, failures = compare.compare_stereo_arrays(ref, dut, mode=mode)
            self.assertFalse(passed, f"2 dB shelf EQ coloration MUST fail in {mode} mode; metrics={metrics}")
            self.assertGreater(metrics["stft_db"], 0.5)
            self.assertTrue(any("stft_db" in f for f in failures), failures)

    def test_fails_wrong_release_tail(self) -> None:
        ref = synth_stereo_note(release_tau_s=0.22)
        dut = synth_stereo_note(release_tau_s=0.07)  # release 3x too short
        for mode in ("linear", "nonlinear"):
            metrics, passed, failures = compare.compare_stereo_arrays(
                ref, dut, mode=mode, release_start_s=0.55
            )
            self.assertFalse(passed, f"Wrong release tail MUST fail in {mode} mode; metrics={metrics}")
            self.assertGreater(metrics["release_env_db"], 1.5)
            self.assertTrue(any("env_db" in f or "release_env_db" in f for f in failures), failures)

    def test_midi_out_exact_and_missing_note(self) -> None:
        ref_events = [
            {"sample_offset": 2400, "channel": 0, "kind": "note_on", "note": 60, "value": 100},
            {"sample_offset": 4800, "channel": 0, "kind": "note_on", "note": 64, "value": 96},
            {"sample_offset": 12000, "channel": 0, "kind": "note_off", "note": 60, "value": 0},
            {"sample_offset": 14400, "channel": 0, "kind": "note_off", "note": 64, "value": 0},
        ]
        # Exact match passes
        ok_m = compare.compare_midi_out(ref_events, list(ref_events))
        self.assertTrue(ok_m["midi_out_match"])
        self.assertEqual(ok_m["missing_count"], 0)

        # Missing note fails overall gate even with identical audio!
        dut_missing = [e for e in ref_events if not (e["kind"] == "note_on" and e["note"] == 64)]
        bad_m = compare.compare_midi_out(ref_events, dut_missing)
        self.assertFalse(bad_m["midi_out_match"])
        self.assertEqual(bad_m["missing_count"], 1)

        ref = synth_stereo_note()
        _am, passed, failures = compare.compare_stereo_arrays(ref, ref.copy(), mode="linear", midi_metrics=bad_m)
        self.assertFalse(passed)
        self.assertTrue(any("midi_out_match" in f for f in failures), failures)

        # Sample-shifted MIDI note fails at max_sample_diff=0
        dut_shifted = [dict(e) for e in ref_events]
        dut_shifted[1]["sample_offset"] += 5
        shift_m = compare.compare_midi_out(ref_events, dut_shifted, max_sample_diff=0)
        self.assertFalse(shift_m["midi_out_match"])
        self.assertEqual(shift_m["mismatched_count"], 1)

    def test_cli_emits_valid_l3_receipt(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            d = Path(td)
            ref_wav = d / "ref.wav"
            dut_wav = d / "dut.wav"
            bad_wav = d / "bad.wav"
            ref_mid = d / "ref_midi.json"
            dut_mid = d / "dut_midi.json"
            rec_ok = d / "ok.receipt.json"
            rec_bad = d / "bad.receipt.json"

            sig = synth_stereo_note()
            compare.write_wav_f32(ref_wav, sig)
            compare.write_wav_f32(dut_wav, sig)
            compare.write_wav_f32(bad_wav, sig[[1, 0], :])

            ev = [{"sample_offset": 100, "channel": 0, "kind": "note_on", "note": 60, "value": 100}]
            ref_mid.write_text(json.dumps(ev))
            dut_mid.write_text(json.dumps(ev))

            p_ok = subprocess.run(
                [
                    sys.executable,
                    str(HERE / "compare.py"),
                    "--ref", str(ref_wav),
                    "--dut", str(dut_wav),
                    "--ref-midi", str(ref_mid),
                    "--dut-midi", str(dut_mid),
                    "--format", "kontakt",
                    "--ref-bin", "Kontakt 8 Portable.vst3",
                    "--patch", "test.nki",
                    "--symbols", "$ENGINE_PAR_VOLUME,$ENGINE_PAR_PAN",
                    "--receipt", str(rec_ok),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(p_ok.returncode, 0, p_ok.stderr)
            r_ok = json.loads(rec_ok.read_text())
            receipts.validate_l3_receipt(r_ok)
            self.assertTrue(r_ok["verdict"]["passed"])
            self.assertEqual(r_ok["verdict"]["tier"], "L3")
            self.assertEqual(r_ok["target_format"], "kontakt")
            self.assertEqual(r_ok["symbols_exercised"], ["$ENGINE_PAR_PAN", "$ENGINE_PAR_VOLUME"])
            self.assertIn("ref_wav", r_ok["sha256_inputs"])
            self.assertTrue(r_ok["midi_metrics"]["midi_out_match"])

            p_bad = subprocess.run(
                [
                    sys.executable,
                    str(HERE / "compare.py"),
                    "--ref", str(ref_wav),
                    "--dut", str(bad_wav),
                    "--receipt", str(rec_bad),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(p_bad.returncode, 1)
            r_bad = json.loads(rec_bad.read_text())
            receipts.validate_l3_receipt(r_bad)
            self.assertFalse(r_bad["verdict"]["passed"])
            self.assertEqual(r_bad["verdict"]["tier"], "FAIL")

    def test_catches_polarity_inversion_2_sample_delay_and_1db_pan_shift(self) -> None:
        rng = np.random.default_rng(77)
        n = RATE
        t = np.arange(n, dtype=np.float64) / RATE
        env = np.where(t >= 0.05, np.exp(-(t - 0.05) * 3.0), 0.0)
        sig_l = rng.standard_normal(n) * 0.12 * env
        sig_r = rng.standard_normal(n) * 0.35 * env
        ref = np.vstack([sig_l, sig_r])

        # 1. Left-only polarity inversion: same L/R RMS & L/R STFT mag, huge stereo null!
        for mode in ("linear", "nonlinear"):
            m, passed, _ = compare.compare_stereo_arrays(ref, np.vstack([-sig_l, sig_r]), mode=mode)
            self.assertFalse(passed, f"Left-only polarity inversion MUST fail in {mode} mode: {m}")
            self.assertGreater(m["null_left_db"], 0.0)

        # 2. Both-channel polarity inversion MUST fail in BOTH linear and nonlinear modes!
        for mode in ("linear", "nonlinear"):
            m, passed, _ = compare.compare_stereo_arrays(ref, -ref, mode=mode)
            self.assertFalse(passed, f"Both-channel polarity inversion MUST fail in {mode} mode: {m}")
            self.assertLess(m["stereo_corr"], -0.99)

        # 3. 2-sample delay MUST fail (exceeds +/-1 sample tolerance)
        dut_2s = np.zeros_like(ref)
        dut_2s[:, 2:] = ref[:, :-2]
        m2, p2, f2 = compare.compare_stereo_arrays(ref, dut_2s, mode="linear")
        self.assertFalse(p2, f"2-sample delay MUST fail: {m2}")
        self.assertEqual(m2["onset_lag_samples"], 2)
        self.assertTrue(any("onset_lag_samples" in x for x in f2))

        # 4. Subtle 1 dB pan shift (+0.5 dB L / -0.5 dB R) MUST fail in both linear & nonlinear
        g_up = 10.0 ** (0.5 / 20.0)
        g_dn = 10.0 ** (-0.5 / 20.0)
        dut_pan = np.vstack([sig_l * g_up, sig_r * g_dn])
        for mode in ("linear", "nonlinear"):
            mp, pp, fp = compare.compare_stereo_arrays(ref, dut_pan, mode=mode)
            self.assertFalse(pp, f"1 dB pan shift MUST fail in {mode} mode: {mp}")
            self.assertAlmostEqual(mp["stereo_balance_delta_db"], 1.0, places=2)


if __name__ == "__main__":
    unittest.main()
