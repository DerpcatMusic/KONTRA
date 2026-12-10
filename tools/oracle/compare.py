#!/usr/bin/env python3
"""Stereo L/R & Mid/Side differential audio + MIDI-out oracle comparator.

Supports two modes:
  1. Single-pair deterministic offline comparison (with L3 Differential Receipt JSON):
       tools/oracle/compare.py --ref REF.wav --dut DUT.wav [--mode linear|nonlinear] \\
           [--ref-midi REF.json --dut-midi DUT.json] [--receipt OUT.json] \\
           [--format kontakt|uvi|sd3] [--ref-bin NAME_OR_PATH] [--patch PATH] \\
           [--symbols sym1,sym2]

  2. Batch directory comparison (compatible with run_sample.py / capture.py):
       tools/oracle/compare.py CAPTURE_DIR KONTRA_DIR [--window S] [--pre S] \\
           [--mode linear|nonlinear|live] [--md OUT.md] [--json OUT.json]

All metrics preserve true Stereo (Left, Right) and orthogonal Mid/Side channels;
mono collapsing is never performed.
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import math
import sys
import wave
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

import numpy as np

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))
import receipts  # noqa: E402


def _load_wavutil():
    p = HERE.parent / "kontakt-oracle" / "wavutil.py"
    if not p.is_file():
        return None
    spec = importlib.util.spec_from_file_location("wavutil", p)
    if spec is None or spec.loader is None:
        return None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


_WAVUTIL = _load_wavutil()

RATE = 48000
PRE = 0.5
SILENT_DB = -80.0
ACTIVE_CHAN_DB = -75.0
CANARY_NAME = "__canary__"

# Strict deterministic offline parity gates (linear sample/DSP vs nonlinear/FX/reverb).
DEFAULT_GATES: dict[str, dict[str, float]] = {
    "linear": {
        "max_rms_delta_db": 0.25,
        "max_balance_delta_db": 0.25,
        "max_onset_lag_samples": 1.0,
        "max_null_db": -55.0,
        "max_stft_db": 0.5,
        "max_env_db": 0.5,
        "max_release_env_db": 0.5,
        "min_stereo_corr": 0.999,
    },
    "nonlinear": {
        "max_rms_delta_db": 0.5,
        "max_balance_delta_db": 0.5,
        "max_onset_lag_samples": 1.0,
        "max_null_db": 0.0,  # not gated in nonlinear/stochastic mode
        "max_stft_db": 0.5,
        "max_env_db": 0.5,
        "max_release_env_db": 0.75,
        "min_stereo_corr": -0.5,  # allows decorrelated reverbs/choruses (~0), catches pure polarity inversion (-1.0)
    },
    "live": {
        "max_rms_delta_db": 1.0,
        "max_balance_delta_db": 1.0,
        "max_onset_lag_samples": 480.0,  # 10 ms live PipeWire/Wine capture tolerance
        "max_null_db": 0.0,
        "max_stft_db": 1.5,
        "max_env_db": 1.5,
        "max_release_env_db": 1.5,
        "min_stereo_corr": 0.7,
    },
}


def load(path: str | Path, expected_rate: int | None = RATE) -> np.ndarray:
    """Load WAV (PCM 16/24/32 or IEEE float32) as float64 array of shape (2, n)."""
    p = Path(path)
    if _WAVUTIL is not None:
        _ch, rate, chans = _WAVUTIL.read(p)
        if expected_rate is not None and rate != expected_rate:
            raise ValueError(f"{p}: {rate} Hz, expected {expected_rate}")
        x = np.asarray(chans, dtype=np.float64)
    else:
        with wave.open(str(p), "rb") as wf:
            ch = wf.getnchannels()
            rate = wf.getframerate()
            sw = wf.getsampwidth()
            raw = wf.readframes(wf.getnframes())
        if expected_rate is not None and rate != expected_rate:
            raise ValueError(f"{p}: {rate} Hz, expected {expected_rate}")
        if sw == 2:
            data = np.frombuffer(raw, dtype="<i2").astype(np.float64) / 32768.0
        elif sw == 4:
            data = np.frombuffer(raw, dtype="<i4").astype(np.float64) / 2147483648.0
        else:
            raise ValueError(f"{p}: unsupported sample width {sw}")
        x = data.reshape(-1, ch).T
    if x.ndim == 1:
        x = np.vstack([x, x])
    elif x.shape[0] == 1:
        x = np.vstack([x, x])
    return np.ascontiguousarray(x[:2], dtype=np.float64)


def write_wav_f32(path: str | Path, stereo: np.ndarray, rate: int = RATE) -> None:
    """Write a (2, n) float array as 32-bit IEEE float WAV (self-contained helper for tests/tools)."""
    import struct

    x = np.asarray(stereo, dtype=np.float32)
    if x.ndim == 1:
        x = np.vstack([x, x])
    interleaved = np.ascontiguousarray(x[:2].T, dtype="<f4").tobytes()
    n_ch = 2
    bps = 32
    byte_rate = rate * n_ch * (bps // 8)
    block_align = n_ch * (bps // 8)
    fmt = struct.pack("<HHIIHH", 3, n_ch, rate, byte_rate, block_align, bps)
    riff_size = 4 + (8 + len(fmt)) + (8 + len(interleaved))
    p = Path(path)
    p.parent.mkdir(parents=True, exist_ok=True)
    with p.open("wb") as f:
        f.write(struct.pack("<4sI4s", b"RIFF", riff_size, b"WAVE"))
        f.write(struct.pack("<4sI", b"fmt ", len(fmt)) + fmt)
        f.write(struct.pack("<4sI", b"data", len(interleaved)) + interleaved)


def db(v: float) -> float:
    return 20.0 * math.log10(max(float(v), 1e-12))


def rms(x: np.ndarray) -> float:
    if x.size == 0:
        return 0.0
    return math.sqrt(float(np.mean(x * x)) + 1e-30)


def rms_db(x: np.ndarray) -> float:
    return db(rms(x))


def mid_side(stereo: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """Energy-preserving orthogonal Mid/Side transform: E_M + E_S == E_L + E_R."""
    inv_sqrt2 = 1.0 / math.sqrt(2.0)
    mid = (stereo[0] + stereo[1]) * inv_sqrt2
    side = (stereo[0] - stereo[1]) * inv_sqrt2
    return mid, side


def _safe_rms_delta_db(ref_ch: np.ndarray, dut_ch: np.ndarray) -> float:
    """Return dut_rms_db - ref_rms_db, returning 0.0 only when BOTH channels are below noise floor."""
    r_db = rms_db(ref_ch)
    d_db = rms_db(dut_ch)
    if r_db < ACTIVE_CHAN_DB and d_db < ACTIVE_CHAN_DB:
        return 0.0
    return d_db - r_db


def stereo_onset_sample(stereo: np.ndarray, thresh_below_peak_db: float = 36.0) -> int:
    """First sample index where max(|L|, |R|) crosses (peak - thresh_below_peak_db)."""
    mag = np.maximum(np.abs(stereo[0]), np.abs(stereo[1]))
    peak = float(mag.max()) if mag.size else 0.0
    if peak < 1e-6:
        return 0
    thr = peak * (10.0 ** (-thresh_below_peak_db / 20.0))
    idx = np.flatnonzero(mag >= thr)
    return int(idx[0]) if idx.size else 0


def stereo_xcorr_lag(ref: np.ndarray, dut: np.ndarray, max_lag: int) -> tuple[int, float]:
    """Sample-exact integer lag (+ means dut is later than ref) maximising stereo L+R dot product.

    Computes sum_c xcorr(dut[c], ref[c]) via FFT without collapsing L and R into mono:
    a channel swap or phase inversion on one channel reduces correlation rather than cancelling.
    """
    n = min(ref.shape[1], dut.shape[1])
    if n == 0:
        return 0, 0.0
    r = ref[:, :n]
    d = dut[:, :n]
    max_lag = min(max_lag, n - 1)
    n_fft = 1 << (2 * n - 1).bit_length()
    acc = np.zeros(n_fft, dtype=np.float64)
    denom_r = 0.0
    denom_d = 0.0
    for c in (0, 1):
        fc_d = np.fft.rfft(d[c], n=n_fft)
        fc_r = np.fft.rfft(r[c], n=n_fft)
        acc += np.fft.irfft(fc_d * np.conj(fc_r), n=n_fft)
        denom_r += float(np.dot(r[c], r[c]))
        denom_d += float(np.dot(d[c], d[c]))
    denom = math.sqrt(denom_r * denom_d) + 1e-30
    # Positive lag k means dut[k:] aligns with ref[:n-k] -> index k in acc.
    # Negative lag -k means dut[:n-k] aligns with ref[k:] -> index n_fft - k in acc.
    pos = acc[: max_lag + 1]
    neg = acc[n_fft - max_lag :] if max_lag > 0 else np.empty(0, dtype=np.float64)
    best_pos_i = int(np.argmax(pos))
    best_pos_v = float(pos[best_pos_i])
    if neg.size:
        best_neg_i = int(np.argmax(neg))
        best_neg_v = float(neg[best_neg_i])
    else:
        best_neg_i, best_neg_v = 0, -1e30
    if best_pos_v >= best_neg_v:
        lag = best_pos_i
        val = best_pos_v
    else:
        lag = best_neg_i - max_lag
        val = best_neg_v
    return int(lag), float(val / denom)


def align_stereo(ref: np.ndarray, dut: np.ndarray, lag_samples: int) -> tuple[np.ndarray, np.ndarray]:
    """Shift dut by -lag_samples (so +lag means dut was later) and trim to common length."""
    if lag_samples > 0:
        r = ref
        d = dut[:, lag_samples:]
    elif lag_samples < 0:
        r = ref[:, -lag_samples:]
        d = dut
    else:
        r = ref
        d = dut
    m = min(r.shape[1], d.shape[1])
    return r[:, :m], d[:, :m]


def stereo_null_metrics(ref: np.ndarray, dut: np.ndarray) -> dict[str, float]:
    """Time-aligned stereo residual null ratio (dB) on joint stereo, L, R, Mid, and Side."""
    m = min(ref.shape[1], dut.shape[1])
    r, d = ref[:, :m], dut[:, :m]
    diff = d - r
    ref_m, ref_s = mid_side(r)
    dut_m, dut_s = mid_side(d)

    def _null(a: np.ndarray, b: np.ndarray) -> float:
        ra = rms(a)
        rb = rms(b)
        rd = rms(b - a)
        if ra < 1e-4 and rb < 1e-4:
            return -120.0
        denom = max(ra, rb, 1e-12)
        return db(rd / denom)

    joint = _null(r, d)
    n_l = _null(r[0], d[0])
    n_r = _null(r[1], d[1])
    n_m = _null(ref_m, dut_m)
    n_s = _null(ref_s, dut_s)
    # Worst active L/R channel null (catches single-channel errors even when the other is loud)
    active_lr = []
    if rms_db(r[0]) > ACTIVE_CHAN_DB or rms_db(d[0]) > ACTIVE_CHAN_DB:
        active_lr.append(n_l)
    if rms_db(r[1]) > ACTIVE_CHAN_DB or rms_db(d[1]) > ACTIVE_CHAN_DB:
        active_lr.append(n_r)
    worst_lr = max(active_lr) if active_lr else joint
    return {
        "null_db": joint,
        "null_left_db": n_l,
        "null_right_db": n_r,
        "null_mid_db": n_m,
        "null_side_db": n_s,
        "null_worst_channel_db": worst_lr,
    }


def _channel_stft_distance_db(
    ref_c: np.ndarray,
    dut_c: np.ndarray,
    fft_sizes: tuple[int, ...] = (512, 2048, 8192),
) -> float:
    """Multi-resolution log-magnitude STFT RMS distance (dB) for a single channel."""
    n = min(len(ref_c), len(dut_c))
    if n < 64:
        return 0.0
    if rms_db(ref_c[:n]) < ACTIVE_CHAN_DB and rms_db(dut_c[:n]) < ACTIVE_CHAN_DB:
        return 0.0
    per_res: list[float] = []
    for n_fft in fft_sizes:
        nf = min(n_fft, 1 << (n.bit_length() - 1))
        if nf < 64:
            continue
        hop = nf // 2
        n_frames = 1 + (n - nf) // hop
        if n_frames <= 0:
            continue
        idx = np.arange(nf)[None, :] + (np.arange(n_frames) * hop)[:, None]
        win = np.hanning(nf)
        sr = np.abs(np.fft.rfft(ref_c[idx] * win, axis=1))
        sd = np.abs(np.fft.rfft(dut_c[idx] * win, axis=1))
        frame_e = np.maximum(np.mean(sr * sr, axis=1), np.mean(sd * sd, axis=1))
        peak_e = float(frame_e.max())
        if peak_e <= 1e-24:
            per_res.append(0.0)
            continue
        active_frames = frame_e >= peak_e * 1e-6
        sr_a = sr[active_frames]
        sd_a = sd[active_frames]
        peak_mag = max(float(sr_a.max()), float(sd_a.max()), 1e-12)
        active_bins = np.maximum(sr_a, sd_a) >= peak_mag * 1e-3
        if not np.any(active_bins):
            per_res.append(0.0)
            continue
        eps = peak_mag * 1e-6
        diff_db = 20.0 * np.log10((sd_a[active_bins] + eps) / (sr_a[active_bins] + eps))
        per_res.append(float(np.sqrt(np.mean(diff_db * diff_db))))
    return float(np.mean(per_res)) if per_res else 0.0


def stereo_stft_metrics(
    ref: np.ndarray,
    dut: np.ndarray,
    fft_sizes: tuple[int, ...] = (512, 2048, 8192),
) -> dict[str, float]:
    """Multi-resolution STFT spectral distance on Left, Right, and Side independently."""
    ref_m, ref_s = mid_side(ref)
    dut_m, dut_s = mid_side(dut)
    stft_l = _channel_stft_distance_db(ref[0], dut[0], fft_sizes)
    stft_r = _channel_stft_distance_db(ref[1], dut[1], fft_sizes)
    stft_m = _channel_stft_distance_db(ref_m, dut_m, fft_sizes)
    stft_s = _channel_stft_distance_db(ref_s, dut_s, fft_sizes)
    # Include Side in worst-case distance whenever Side carries meaningful energy.
    side_active = rms_db(ref_s) > -60.0 or rms_db(dut_s) > -60.0
    stft_db = max(stft_l, stft_r, stft_s if side_active else 0.0)
    return {
        "stft_db": stft_db,
        "stft_left_db": stft_l,
        "stft_right_db": stft_r,
        "stft_mid_db": stft_m,
        "stft_side_db": stft_s,
    }


def stereo_envelope_metrics(
    ref: np.ndarray,
    dut: np.ndarray,
    rate: int = RATE,
    frame_ms: float = 5.0,
    release_start_s: float | None = None,
) -> dict[str, float]:
    """5 ms per-channel (L, R) RMS envelope and release-tail decay error in dB."""
    frame = max(1, int(round(rate * frame_ms / 1000.0)))
    n = min(ref.shape[1], dut.shape[1]) // frame
    if n == 0:
        return {"env_db": 0.0, "env_left_db": 0.0, "env_right_db": 0.0, "release_env_db": 0.0}

    def _chan_env_db(x: np.ndarray) -> np.ndarray:
        e = np.sqrt(np.mean(x[: n * frame].reshape(n, frame) ** 2, axis=1) + 1e-30)
        return 20.0 * np.log10(np.maximum(e, 1e-12))

    rl, rr = _chan_env_db(ref[0]), _chan_env_db(ref[1])
    dl, dr = _chan_env_db(dut[0]), _chan_env_db(dut[1])

    def _env_err(a: np.ndarray, b: np.ndarray) -> tuple[float, float]:
        peak = max(float(a.max()), float(b.max()))
        if peak < ACTIVE_CHAN_DB:
            return 0.0, 0.0
        floor = max(peak - 55.0, SILENT_DB)
        active = np.maximum(a, b) > floor
        if not np.any(active):
            return 0.0, 0.0
        ac = np.maximum(a, floor)
        bc = np.maximum(b, floor)
        full_err = float(np.sqrt(np.mean((bc[active] - ac[active]) ** 2)))

        if release_start_s is not None:
            rel_idx = max(0, min(n, int(round(release_start_s * rate / frame))))
            rel_mask = np.zeros(n, dtype=bool)
            rel_mask[rel_idx:] = True
            rel_mask &= active
        else:
            # Automatic decay/tail region: frames after the last high-energy sustained frame (> peak - 6 dB)
            high = np.flatnonzero(a >= peak - 6.0)
            last_high = int(high[-1]) if high.size else 0
            rel_mask = np.zeros(n, dtype=bool)
            if last_high + 1 < n:
                rel_mask[last_high + 1 :] = True
            rel_mask &= active
        rel_err = float(np.sqrt(np.mean((bc[rel_mask] - ac[rel_mask]) ** 2))) if np.any(rel_mask) else 0.0
        return full_err, rel_err

    el, rel_l = _env_err(rl, dl)
    er, rel_r = _env_err(rr, dr)
    return {
        "env_db": max(el, er),
        "env_left_db": el,
        "env_right_db": er,
        "release_env_db": max(rel_l, rel_r),
    }


def _normalize_midi_event(ev: dict[str, Any]) -> dict[str, Any]:
    kind = str(ev.get("kind") or ev.get("type") or "").lower()
    sample_offset = int(ev.get("sample_offset", ev.get("frame", 0)))
    channel = int(ev.get("channel", 0))
    note = int(ev.get("note", ev.get("key", ev.get("cc", 0))))
    val = ev.get("value", ev.get("velocity", 0))
    value = round(float(val), 4) if isinstance(val, float) else int(val)
    return {
        "sample_offset": sample_offset,
        "channel": channel,
        "kind": kind,
        "note": note,
        "value": value,
    }


def _load_midi_events(src: str | Path | list[dict[str, Any]] | dict[str, Any]) -> list[dict[str, Any]]:
    if isinstance(src, (str, Path)):
        raw = json.loads(Path(src).read_text())
    else:
        raw = src
    if isinstance(raw, dict):
        items = raw.get("events", [])
    elif isinstance(raw, list):
        items = raw
    else:
        raise ValueError("MIDI event log must be a JSON list or {'events': [...]}")
    norm = [_normalize_midi_event(e) for e in items]
    norm.sort(key=lambda e: (e["sample_offset"], e["channel"], e["kind"], e["note"], e["value"]))
    return norm


def compare_midi_out(
    ref_midi: str | Path | list[dict[str, Any]] | dict[str, Any],
    dut_midi: str | Path | list[dict[str, Any]] | dict[str, Any],
    max_sample_diff: int = 0,
) -> dict[str, Any]:
    """Exact diff of outbound MIDI event logs (for KSP/Lua script MIDI generation)."""
    ref_ev = _load_midi_events(ref_midi)
    dut_ev = _load_midi_events(dut_midi)
    used_dut = [False] * len(dut_ev)
    missing: list[dict[str, Any]] = []
    mismatched: list[dict[str, Any]] = []
    max_observed_lag = 0

    for re_item in ref_ev:
        matched_idx = None
        for j, de_item in enumerate(dut_ev):
            if used_dut[j]:
                continue
            if (
                de_item["channel"] == re_item["channel"]
                and de_item["kind"] == re_item["kind"]
                and de_item["note"] == re_item["note"]
                and de_item["value"] == re_item["value"]
                and abs(de_item["sample_offset"] - re_item["sample_offset"]) <= max_sample_diff
            ):
                matched_idx = j
                max_observed_lag = max(max_observed_lag, abs(de_item["sample_offset"] - re_item["sample_offset"]))
                break
        if matched_idx is not None:
            used_dut[matched_idx] = True
        else:
            # Check if same kind/channel/note exists at a wrong sample offset or wrong value for better diagnostics
            near = None
            for j, de_item in enumerate(dut_ev):
                if not used_dut[j] and de_item["kind"] == re_item["kind"] and de_item["channel"] == re_item["channel"] and de_item["note"] == re_item["note"]:
                    near = j
                    break
            if near is not None:
                used_dut[near] = True
                mismatched.append({"expected": re_item, "actual": dut_ev[near]})
            else:
                missing.append(re_item)

    extra = [dut_ev[j] for j in range(len(dut_ev)) if not used_dut[j]]
    ok = (len(missing) == 0) and (len(extra) == 0) and (len(mismatched) == 0)
    return {
        "midi_out_match": ok,
        "ref_count": len(ref_ev),
        "dut_count": len(dut_ev),
        "max_sample_diff_allowed": max_sample_diff,
        "max_observed_sample_diff": max_observed_lag,
        "missing_count": len(missing),
        "extra_count": len(extra),
        "mismatched_count": len(mismatched),
        "missing": missing[:20],
        "extra": extra[:20],
        "mismatched": mismatched[:20],
    }


def evaluate_gates(
    audio_metrics: dict[str, Any],
    midi_metrics: dict[str, Any] | None = None,
    mode: str = "linear",
    gates: dict[str, float] | None = None,
) -> tuple[bool, list[str]]:
    """Evaluate strict stereo parity gates and return (passed, failure_reasons)."""
    if mode not in DEFAULT_GATES:
        raise ValueError(f"Unknown mode {mode!r}; expected one of {sorted(DEFAULT_GATES)}")
    g = dict(DEFAULT_GATES[mode])
    if gates:
        g.update(gates)

    failures: list[str] = []
    if audio_metrics.get("silent"):
        failures.append(f"silent render ({audio_metrics['silent']})")
        return False, failures

    for key in ("left_rms_delta_db", "right_rms_delta_db", "mid_rms_delta_db", "side_rms_delta_db"):
        val = abs(float(audio_metrics[key]))
        if val > g["max_rms_delta_db"]:
            failures.append(f"{key}={audio_metrics[key]:+.3f} dB exceeds +/-{g['max_rms_delta_db']} dB")

    bal = abs(float(audio_metrics["stereo_balance_delta_db"]))
    if bal > g["max_balance_delta_db"]:
        failures.append(f"stereo_balance_delta_db={audio_metrics['stereo_balance_delta_db']:+.3f} dB exceeds +/-{g['max_balance_delta_db']} dB")

    lag = abs(int(audio_metrics["onset_lag_samples"]))
    if lag > g["max_onset_lag_samples"]:
        failures.append(f"onset_lag_samples={audio_metrics['onset_lag_samples']} exceeds +/-{int(g['max_onset_lag_samples'])} samples")

    if mode == "linear":
        null_db = float(audio_metrics["null_db"])
        worst_null = float(audio_metrics["null_worst_channel_db"])
        if null_db > g["max_null_db"]:
            failures.append(f"null_db={null_db:.2f} dB exceeds {g['max_null_db']:.1f} dB")
        elif worst_null > g["max_null_db"]:
            failures.append(f"null_worst_channel_db={worst_null:.2f} dB exceeds {g['max_null_db']:.1f} dB")

    stft_db = float(audio_metrics["stft_db"])
    if stft_db > g["max_stft_db"]:
        failures.append(f"stft_db={stft_db:.3f} dB exceeds {g['max_stft_db']} dB")

    env_db = float(audio_metrics["env_db"])
    if env_db > g["max_env_db"]:
        failures.append(f"env_db={env_db:.3f} dB exceeds {g['max_env_db']} dB")

    rel_db = float(audio_metrics["release_env_db"])
    if rel_db > g["max_release_env_db"]:
        failures.append(f"release_env_db={rel_db:.3f} dB exceeds {g['max_release_env_db']} dB")

    if g["min_stereo_corr"] > -1.0:
        corr = float(audio_metrics["stereo_corr"])
        if corr < g["min_stereo_corr"]:
            failures.append(f"stereo_corr={corr:.5f} below {g['min_stereo_corr']}")

    if midi_metrics is not None and not midi_metrics.get("midi_out_match", False):
        failures.append(
            f"midi_out_match=False (missing={midi_metrics.get('missing_count', 0)}, "
            f"extra={midi_metrics.get('extra_count', 0)}, mismatched={midi_metrics.get('mismatched_count', 0)})"
        )

    return len(failures) == 0, failures


def compare_stereo_arrays(
    ref: np.ndarray,
    dut: np.ndarray,
    *,
    rate: int = RATE,
    mode: str = "linear",
    latency_samples: int = 0,
    max_search_lag_samples: int | None = None,
    release_start_s: float | None = None,
    midi_metrics: dict[str, Any] | None = None,
    gates: dict[str, float] | None = None,
) -> tuple[dict[str, Any], bool, list[str]]:
    """Compute complete stereo L/R + Mid/Side differential metrics on (2, n) arrays."""
    ref = np.asarray(ref, dtype=np.float64)
    dut = np.asarray(dut, dtype=np.float64)
    if ref.ndim != 2 or ref.shape[0] != 2 or dut.ndim != 2 or dut.shape[0] != 2:
        raise ValueError("ref and dut must both have shape (2, n)")

    if latency_samples != 0:
        ref, dut = align_stereo(ref, dut, latency_samples)

    m = min(ref.shape[1], dut.shape[1])
    ref = ref[:, :m]
    dut = dut[:, :m]

    ref_rms_total = rms_db(ref)
    dut_rms_total = rms_db(dut)
    if ref_rms_total < SILENT_DB or dut_rms_total < SILENT_DB:
        who = "both" if (ref_rms_total < SILENT_DB and dut_rms_total < SILENT_DB) else ("ref" if ref_rms_total < SILENT_DB else "dut")
        metrics = {
            "silent": who,
            "seconds": m / rate,
            "ref_rms_db": ref_rms_total,
            "dut_rms_db": dut_rms_total,
        }
        return metrics, False, [f"silent render ({who})"]

    # Determine sample-accurate onset lag (never collapsed to mono).
    search_lag = max_search_lag_samples if max_search_lag_samples is not None else (
        rate // 10 if mode != "live" else rate * 2
    )
    onset_ref = stereo_onset_sample(ref)
    onset_dut = stereo_onset_sample(dut)
    raw_onset_diff = onset_dut - onset_ref

    # Refine lag via full-stereo FFT cross-correlation over up to the first 2 seconds.
    corr_len = min(m, 2 * rate)
    xcorr_lag, xcorr_peak = stereo_xcorr_lag(ref[:, :corr_len], dut[:, :corr_len], min(search_lag, corr_len // 2))

    # For nonlinear/decorrelated signals where xcorr peak is low, trust onset_dut - onset_ref.
    onset_lag_samples = xcorr_lag if xcorr_peak >= 0.5 else raw_onset_diff

    # Raw (unshifted) null ratio vs time-aligned null ratio.
    raw_null = stereo_null_metrics(ref, dut)["null_db"]
    ref_al, dut_al = align_stereo(ref, dut, onset_lag_samples)

    # Zero-lag stereo correlation after alignment.
    al_denom = math.sqrt(float(np.sum(ref_al * ref_al) * np.sum(dut_al * dut_al))) + 1e-30
    stereo_corr = float(np.sum(ref_al * dut_al) / al_denom)

    # True Stereo L/R & Mid/Side RMS deltas.
    ref_m, ref_s = mid_side(ref_al)
    dut_m, dut_s = mid_side(dut_al)

    ref_l_db, ref_r_db = rms_db(ref_al[0]), rms_db(ref_al[1])
    dut_l_db, dut_r_db = rms_db(dut_al[0]), rms_db(dut_al[1])
    left_delta = _safe_rms_delta_db(ref_al[0], dut_al[0])
    right_delta = _safe_rms_delta_db(ref_al[1], dut_al[1])
    mid_delta = _safe_rms_delta_db(ref_m, dut_m)
    side_delta = _safe_rms_delta_db(ref_s, dut_s)

    ref_bal = ref_l_db - ref_r_db
    dut_bal = dut_l_db - dut_r_db
    stereo_balance_delta = dut_bal - ref_bal

    null_m = stereo_null_metrics(ref_al, dut_al)
    stft_m = stereo_stft_metrics(ref_al, dut_al)
    env_m = stereo_envelope_metrics(ref_al, dut_al, rate=rate, release_start_s=release_start_s)

    audio_metrics: dict[str, Any] = {
        "seconds": round(ref_al.shape[1] / rate, 4),
        "sample_rate": rate,
        "ref_rms_db": round(rms_db(ref_al), 4),
        "dut_rms_db": round(rms_db(dut_al), 4),
        "ref_left_rms_db": round(ref_l_db, 4),
        "dut_left_rms_db": round(dut_l_db, 4),
        "ref_right_rms_db": round(ref_r_db, 4),
        "dut_right_rms_db": round(dut_r_db, 4),
        "left_rms_delta_db": round(left_delta, 4),
        "right_rms_delta_db": round(right_delta, 4),
        "mid_rms_delta_db": round(mid_delta, 4),
        "side_rms_delta_db": round(side_delta, 4),
        "stereo_balance_delta_db": round(stereo_balance_delta, 4),
        "onset_ref_sample": int(onset_ref),
        "onset_dut_sample": int(onset_dut),
        "onset_lag_samples": int(onset_lag_samples),
        "onset_lag_ms": round(onset_lag_samples * 1000.0 / rate, 4),
        "stereo_corr": round(stereo_corr, 6),
        "raw_null_db": round(raw_null, 3),
        **{k: round(v, 3) for k, v in null_m.items()},
        **{k: round(v, 4) for k, v in stft_m.items()},
        **{k: round(v, 4) for k, v in env_m.items()},
    }

    passed, failures = evaluate_gates(audio_metrics, midi_metrics=midi_metrics, mode=mode, gates=gates)
    return audio_metrics, passed, failures


def compare_pair(
    ref_wav: str | Path,
    dut_wav: str | Path,
    *,
    mode: str = "linear",
    window: float | None = None,
    ref_pre_s: float = 0.0,
    latency_samples: int = 0,
    release_start_s: float | None = None,
    ref_midi: str | Path | None = None,
    dut_midi: str | Path | None = None,
    max_midi_sample_diff: int = 0,
    target_format: str = "kontakt",
    reference_binary: str | dict[str, Any] = "unknown",
    patch: str | dict[str, Any] = "unknown",
    symbols_exercised: list[str] | None = None,
    scenario: str | None = None,
    gates: dict[str, float] | None = None,
) -> dict[str, Any]:
    """Compare a single reference WAV vs DUT WAV (+ optional MIDI-out) and return an L3 receipt."""
    ref = load(ref_wav)
    if ref_pre_s > 0.0:
        ref = ref[:, int(round(ref_pre_s * RATE)) :]
    dut = load(dut_wav)
    if window is not None:
        n = int(round(window * RATE))
        ref = ref[:, :n]
        dut = dut[:, :n]

    midi_metrics = (
        compare_midi_out(ref_midi, dut_midi, max_sample_diff=max_midi_sample_diff)
        if (ref_midi is not None and dut_midi is not None)
        else None
    )
    audio_metrics, passed, failures = compare_stereo_arrays(
        ref,
        dut,
        rate=RATE,
        mode=mode,
        latency_samples=latency_samples,
        release_start_s=release_start_s,
        midi_metrics=midi_metrics,
        gates=gates,
    )
    sha_inputs: dict[str, str | None] = {
        "ref_wav": receipts.sha256_file(ref_wav),
        "dut_wav": receipts.sha256_file(dut_wav),
    }
    if ref_midi is not None:
        sha_inputs["ref_midi"] = receipts.sha256_file(ref_midi)
    if dut_midi is not None:
        sha_inputs["dut_midi"] = receipts.sha256_file(dut_midi)

    return receipts.build_l3_receipt(
        target_format=target_format,
        reference_binary=reference_binary,
        patch=patch,
        symbols_exercised=symbols_exercised,
        audio_metrics=audio_metrics,
        midi_metrics=midi_metrics,
        ui_metrics=None,
        passed=passed,
        mode=mode,
        failures=failures,
        sha256_inputs=sha_inputs,
        scenario=scenario,
    )


def library_of(patch_path: str | None) -> str:
    """Library folder name under Kontakt/UVI root, or parent folder."""
    parts = Path(patch_path).parts if patch_path else ()
    for root_name in ("Kontakt", "UVI", "Superior Drummer"):
        if root_name in parts:
            i = parts.index(root_name)
            if i + 1 < len(parts):
                return parts[i + 1]
    return Path(patch_path).parent.name if patch_path else "?"


def _compare_batch_dir(
    capture_dir: Path,
    kontra_dir: Path,
    window: float,
    pre_s: float,
    mode: str,
    md_out: str | None,
    json_out: str | None,
) -> int:
    manifest = json.loads((capture_dir / "capture.json").read_text())
    scen_path = capture_dir / "scenario.json"
    scen = json.loads(scen_path.read_text()) if scen_path.exists() else {}
    rows: list[dict[str, Any]] = []
    for name, entry in sorted(manifest.items()):
        if name.startswith(CANARY_NAME):
            continue
        dut = kontra_dir / f"{name}.wav"
        library = library_of(entry.get("nki") or entry.get("patch"))
        if not entry.get("wav") or not dut.exists():
            reason = scen.get(name, {}).get("reason") or entry.get("error") or "no capture"
            rows.append({"name": name, "library": library, "silent": "capture" if not entry.get("wav") else "kontra", "reason": reason})
            continue
        rec = compare_pair(
            entry["wav"],
            dut,
            mode=mode,
            window=window,
            ref_pre_s=pre_s,
            patch=entry.get("nki") or entry.get("patch") or name,
        )
        m = rec["audio_metrics"]
        row = {
            "name": name,
            "library": library,
            "passed": rec["verdict"]["passed"],
            "flags": rec["verdict"]["failures"],
            **m,
        }
        rows.append(row)

    passed_count = sum(1 for r in rows if r.get("passed"))
    silent_count = sum(1 for r in rows if "silent" in r)
    failed_count = len(rows) - passed_count - silent_count
    summary = {"total": len(rows), "passed": passed_count, "failed": failed_count, "silent": silent_count, "mode": mode}

    if json_out:
        Path(json_out).write_text(json.dumps({"summary": summary, "rows": rows}, indent=2, default=float) + "\n")
    if md_out:
        lines = [
            f"# Stereo Differential Audio Report ({mode})",
            "",
            f"Window: {window:g} s | Passed: {passed_count}/{len(rows)} | Failed: {failed_count} | Silent: {silent_count}",
            "",
            "| # | instrument | library | L dB | R dB | M dB | S dB | bal dB | lag smp | null dB | STFT dB | env dB | verdict |",
            "|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|",
        ]
        for i, r in enumerate(rows, 1):
            if "silent" in r:
                lines.append(f"| {i} | {r['name']} | {r['library']} | | | | | | | | | | SILENT ({r.get('reason') or r['silent']}) |")
            else:
                v = "PASS" if r["passed"] else "FAIL: " + "; ".join(r["flags"][:2])
                lines.append(
                    f"| {i} | {r['name']} | {r['library']} | {r['left_rms_delta_db']:+.2f} | {r['right_rms_delta_db']:+.2f} | "
                    f"{r['mid_rms_delta_db']:+.2f} | {r['side_rms_delta_db']:+.2f} | {r['stereo_balance_delta_db']:+.2f} | "
                    f"{r['onset_lag_samples']:+d} | {r['null_db']:.1f} | {r['stft_db']:.2f} | {r['env_db']:.2f} | {v} |"
                )
        Path(md_out).write_text("\n".join(lines) + "\n")
    print(f"{len(rows)} instruments: {passed_count} passed, {failed_count} failed, {silent_count} silent")
    return 0 if failed_count == 0 and silent_count == 0 else 1


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("capture_dir", nargs="?", help="Batch mode: capture directory with capture.json")
    ap.add_argument("kontra_dir", nargs="?", help="Batch mode: KONTRA render directory")
    ap.add_argument("--ref", help="Single-pair mode: reference WAV path")
    ap.add_argument("--dut", help="Single-pair mode: DUT (KONTRA) WAV path")
    ap.add_argument("--ref-midi", help="Optional reference MIDI-out JSON log")
    ap.add_argument("--dut-midi", help="Optional DUT MIDI-out JSON log")
    ap.add_argument("--mode", choices=sorted(DEFAULT_GATES), default="linear")
    ap.add_argument("--window", type=float, default=None)
    ap.add_argument("--pre", type=float, default=0.0, help="Seconds to skip from start of reference WAV")
    ap.add_argument("--latency-samples", type=int, default=0, help="Known host-reported plugin latency to compensate")
    ap.add_argument("--release-start", type=float, default=None, help="Release phase start time in seconds")
    ap.add_argument("--format", dest="target_format", default="kontakt", help="Target format (kontakt|uvi|sd3)")
    ap.add_argument("--ref-bin", default="unknown", help="Reference binary name or path")
    ap.add_argument("--patch", default="unknown", help="Patch name or path")
    ap.add_argument("--symbols", default="", help="Comma-separated list of symbols exercised")
    ap.add_argument("--scenario", default=None, help="Scenario identifier")
    ap.add_argument("--receipt", help="Output L3 differential receipt JSON path")
    ap.add_argument("--md", help="Batch mode: output Markdown path")
    ap.add_argument("--json", help="Output JSON summary path")
    args = ap.parse_args(argv)

    if args.ref and args.dut:
        symbols = [s.strip() for s in args.symbols.split(",") if s.strip()]
        receipt = compare_pair(
            args.ref,
            args.dut,
            mode=args.mode,
            window=args.window,
            ref_pre_s=args.pre,
            latency_samples=args.latency_samples,
            release_start_s=args.release_start,
            ref_midi=args.ref_midi,
            dut_midi=args.dut_midi,
            target_format=args.target_format,
            reference_binary=args.ref_bin,
            patch=args.patch,
            symbols_exercised=symbols,
            scenario=args.scenario,
        )
        if args.receipt:
            receipts.write_l3_receipt(args.receipt, receipt)
        if args.json:
            Path(args.json).write_text(json.dumps(receipt, indent=2) + "\n")
        else:
            print(json.dumps(receipt, indent=2))
        return 0 if receipt["verdict"]["passed"] else 1

    if args.capture_dir and args.kontra_dir:
        return _compare_batch_dir(
            Path(args.capture_dir),
            Path(args.kontra_dir),
            window=args.window if args.window is not None else 6.0,
            pre_s=args.pre if args.pre > 0 else PRE,
            mode=args.mode if args.mode != "linear" else "live",
            md_out=args.md,
            json_out=args.json,
        )

    ap.error("Provide either (--ref REF.wav --dut DUT.wav) or (CAPTURE_DIR KONTRA_DIR)")
    return 2


if __name__ == "__main__":
    sys.exit(main())
