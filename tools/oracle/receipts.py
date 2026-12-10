#!/usr/bin/env python3
"""Shared L3 Differential Receipt JSON builder and validator for KONTRA oracles.

Used by:
  - tools/oracle/compare.py     (stereo audio + MIDI-out differential receipts)
  - tools/oracle/offline_ref.py (offline VST3 vs KONTRA end-to-end receipts)
  - tools/oracle/ui_diff.py     (color CIE dE76 + SSIM + widget-blame UI receipts)

The emitted JSON schema is consumed by the machine-attested parity proof ledger.
"""
from __future__ import annotations

import datetime
import hashlib
import json
import re
import subprocess
from pathlib import Path
from typing import Any

RECEIPT_VERSION = "l3.v1"
_SHA256_HEX_RE = re.compile(r"^[0-9a-f]{64}$")

REQUIRED_TOP_LEVEL_KEYS = (
    "receipt_version",
    "commit_sha",
    "target_format",
    "reference_binary",
    "patch",
    "symbols_exercised",
    "audio_metrics",
    "midi_metrics",
    "ui_metrics",
    "verdict",
    "sha256_inputs",
)


def compute_receipt_integrity_sha256(receipt: dict[str, Any]) -> str:
    """Compute deterministic SHA-256 digest over canonical receipt contents (excluding integrity_sha256)."""
    payload = {k: v for k, v in receipt.items() if k != "integrity_sha256"}
    canonical = json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=True)
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def sha256_file(path: str | Path | None) -> str | None:
    """Return hex SHA-256 of an existing file, or None if missing."""
    if path is None:
        return None
    p = Path(path)
    if not p.is_file():
        return None
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def git_commit_sha(cwd: Path | None = None) -> str:
    """Return current git HEAD commit SHA, or 'unknown' outside a git tree."""
    try:
        out = subprocess.check_output(
            ["git", "rev-parse", "HEAD"],
            cwd=str(cwd or Path(__file__).resolve().parent),
            stderr=subprocess.DEVNULL,
            text=True,
        ).strip()
        return out or "unknown"
    except (OSError, subprocess.SubprocessError):
        return "unknown"


def build_l3_receipt(
    *,
    target_format: str,
    reference_binary: str | dict[str, Any],
    patch: str | dict[str, Any],
    symbols_exercised: list[str] | None = None,
    audio_metrics: dict[str, Any] | None = None,
    midi_metrics: dict[str, Any] | None = None,
    ui_metrics: dict[str, Any] | None = None,
    passed: bool,
    mode: str,
    failures: list[str] | None = None,
    sha256_inputs: dict[str, str | None] | None = None,
    commit_sha: str | None = None,
    scenario: str | None = None,
) -> dict[str, Any]:
    """Construct a canonical L3 differential receipt dictionary."""
    if isinstance(reference_binary, str):
        ref_path = Path(reference_binary)
        ref_meta: dict[str, Any] = {
            "name": ref_path.name if reference_binary else "unknown",
            "sha256": sha256_file(ref_path) if reference_binary else None,
        }
    else:
        ref_meta = dict(reference_binary)

    if isinstance(patch, str):
        patch_path = Path(patch)
        patch_meta: dict[str, Any] = {
            "name": patch_path.name if patch else "unknown",
            "sha256": sha256_file(patch_path) if patch else None,
        }
    else:
        patch_meta = dict(patch)

    clean_hashes = {k: v for k, v in (sha256_inputs or {}).items() if v is not None}
    failure_list = list(failures or [])
    receipt: dict[str, Any] = {
        "receipt_version": RECEIPT_VERSION,
        "generated_at_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "commit_sha": commit_sha or git_commit_sha(),
        "target_format": target_format,
        "reference_binary": ref_meta,
        "patch": patch_meta,
        "symbols_exercised": sorted(set(symbols_exercised or [])),
        "audio_metrics": audio_metrics,
        "midi_metrics": midi_metrics,
        "ui_metrics": ui_metrics,
        "verdict": {
            "passed": bool(passed and not failure_list),
            "tier": "L3" if (passed and not failure_list) else "FAIL",
            "mode": mode,
            "failures": failure_list,
        },
        "sha256_inputs": clean_hashes,
    }
    if scenario is not None:
        receipt["scenario"] = scenario
    receipt["integrity_sha256"] = compute_receipt_integrity_sha256(receipt)
    validate_l3_receipt(receipt)
    return receipt


def validate_l3_receipt(receipt: dict[str, Any]) -> None:
    """Raise ValueError if a receipt violates the canonical L3 schema."""
    missing = [k for k in REQUIRED_TOP_LEVEL_KEYS if k not in receipt]
    if missing:
        raise ValueError(f"L3 receipt missing required keys: {missing}")
    if receipt["receipt_version"] != RECEIPT_VERSION:
        raise ValueError(f"Unsupported receipt_version: {receipt['receipt_version']!r}")
    if not isinstance(receipt["symbols_exercised"], list):
        raise ValueError("symbols_exercised must be a list")
    verdict = receipt["verdict"]
    if not isinstance(verdict, dict) or not isinstance(verdict.get("passed"), bool):
        raise ValueError("verdict must be an object with boolean 'passed'")
    if verdict["passed"] and verdict.get("failures"):
        raise ValueError("verdict.passed cannot be True when verdict.failures is non-empty")
    sha_inputs = receipt["sha256_inputs"]
    if not isinstance(sha_inputs, dict):
        raise ValueError("sha256_inputs must be an object")
    for k, v in sha_inputs.items():
        if not isinstance(k, str) or not k:
            raise ValueError(f"sha256_inputs key must be non-empty string, got {k!r}")
        if not isinstance(v, str) or not _SHA256_HEX_RE.match(v):
            raise ValueError(f"sha256_inputs[{k!r}] must be a 64-char lowercase hex SHA-256, got {v!r}")
    if "integrity_sha256" in receipt:
        expected = compute_receipt_integrity_sha256(receipt)
        if receipt["integrity_sha256"] != expected:
            raise ValueError("integrity_sha256 mismatch (receipt payload was tampered with)")


def write_l3_receipt(path: str | Path, receipt: dict[str, Any]) -> Path:
    validate_l3_receipt(receipt)
    out = Path(path)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2, sort_keys=False) + "\n")
    return out
