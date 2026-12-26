#!/usr/bin/env python3
"""Machine-Attested L0-L4 Proof Ledger for KONTRA (Kontakt 8.13 & UVI Workstation 4.0.9).

Tiers (strictly monotonic, zero human checkboxes, zero comment/MockHost/Opaque theater):
  L0: Missing / Unsupported / HeldOnly / Opaque / NeedsIr / Sidechain / StubNoop / Fabricated / Wrong-Sig
  L1: Wired in VM + real Engine/IR (passes all anti-theater disqualifiers)
  L2: Real-Engine behavioral test receipt (compiled KSP/Lua script running in real Engine/Rack,
      NOT MockHost, NOT parser-only, linked to exact test_file::test_fn + source SHA-256)
  L3: Signed offline differential oracle receipt JSON (`tools/oracle/receipts/*.json`) comparing
      real Kontakt 8 / UVI Workstation vs KONTRA with verdict == "pass"
  L4: Commercial corpus clean pass (L3 + 0 Broken/Audible/Unsupported diagnostics across every
      corpus patch exercising the symbol)
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import json
import pathlib
import re
import subprocess
import sys
from typing import Any

if __package__ in (None, ""):
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent))
    from parity_ledger import rust_scan, toml_io
else:
    from . import rust_scan, toml_io

KONTRA_ROOT = pathlib.Path(__file__).resolve().parent.parent.parent

TIERS = ("L0", "L1", "L2", "L3", "L4")
TIER_RANK = {t: i for i, t in enumerate(TIERS)}

# Known semantic/theater disqualifiers proven by static & empirical code audit on eb97e91045.
# Once Phase B fixes a defect, our dynamic source checks detect the fix automatically;
# these checks inspect real source patterns so they stop firing as soon as the code is fixed!


def _sha256_file(path: pathlib.Path) -> str:
    if not path.is_file():
        return ""
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _git_head_sha(repo_root: pathlib.Path, full: bool = False) -> str:
    cmd = ["git", "-C", str(repo_root), "rev-parse"]
    if not full:
        cmd.append("--short=10")
    cmd.append("HEAD")
    r = subprocess.run(cmd, capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 else "unknown"


def _read_tsv(path: pathlib.Path) -> list[dict[str, str]]:
    if not path.is_file():
        return []
    lines = [
        l.rstrip("\n").split("\t")
        for l in path.read_text(encoding="utf-8", errors="ignore").splitlines()
        if l and not l.startswith("#")
    ]
    if not lines:
        return []
    hdr = lines[0]
    return [dict(zip(hdr, row)) for row in lines[1:]]


def _load_ksp_status(repo_root: pathlib.Path) -> dict[tuple[str, str], str]:
    path = repo_root / "docs/parity/snapshots/ksp-status.tsv"
    if not path.is_file():
        return {}
    out: dict[tuple[str, str], str] = {}
    for line in path.read_text(encoding="utf-8", errors="ignore").splitlines():
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) != 3:
            continue
        kind, name, st = parts
        key = name.lstrip("$").upper() if kind in ("par", "zpar") else name.lower()
        out[(kind, key)] = st
    return out


_SHA256_HEX_RE = re.compile(r"^[0-9a-f]{64}$")
_COMMIT_HEX_RE = re.compile(r"^[0-9a-f]{7,40}$")
_NON_FORMAT_DIRS = frozenset({"common", "kontakt-effects"})
_FORMAT_TITLES = {
    "kontakt": "**Kontakt 8.13 Total**",
    "uvi": "**UVI Workstation 4.0.9 Total**",
    "toontrack": "**Toontrack SD3 / EZD Total**",
    "ample": "**Ample Sound (.acpf / .ascf) Total**",
    "sfz": "**SFZ v1/v2 / ARIA Total**",
    "sf2": "**SoundFont 2 (.sf2) Total**",
    "decentsampler": "**DecentSampler (.dspreset / .dslibrary) Total**",
    "hydrogen": "**Hydrogen (.h2drumkit / drumkit.xml) Total**",
    "native": "**KONTRA Native (.kontra) Total**",
}
_VALID_TARGET_FORMATS = frozenset(
    {"kontakt", "uvi", "sd3", "toontrack", "ample", "sfz", "sf2", "decentsampler", "hydrogen", "native"}
)


def _discover_sampler_formats(repo_root: pathlib.Path) -> list[str]:
    """Dynamically discover all built-in sampler format crates under `crates/format/*`."""
    froot = repo_root / "crates/format"
    discovered: list[str] = []
    if froot.is_dir():
        for d in sorted(froot.iterdir()):
            if d.is_dir() and d.name not in _NON_FORMAT_DIRS and (d / "src/lib.rs").is_file():
                discovered.append(d.name)
    ordered: list[str] = []
    for primary in ("kontakt", "uvi"):
        if primary in discovered or not discovered:
            ordered.append(primary)
    for name in discovered:
        if name not in ordered:
            ordered.append(name)
    return ordered
_REQUIRED_AUDIO_METRIC_KEYS = frozenset({"null_db", "stft_db", "left_rms_delta_db", "right_rms_delta_db"})


def _compute_receipt_integrity_sha256(data: dict[str, Any]) -> str:
    """Mirror of `oracle/receipts.py::compute_receipt_integrity_sha256`."""
    payload = {k: v for k, v in data.items() if k != "integrity_sha256"}
    canonical = json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=True)
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def _validate_l3_receipt_for_ledger(data: Any, head_full_sha: str) -> bool:
    """Strictly validate a canonical `l3.v1` differential oracle receipt.

    Rejects:
      - wrong receipt_version or unknown target_format
      - non-object or failing verdict (`passed != True`, `tier != "L3"`, non-empty `failures`)
      - missing/unknown/wrong `commit_sha` (must match repo HEAD when available)
      - empty/non-dict/malformed `sha256_inputs` or missing required ref/dut input hashes
      - missing or mismatched `integrity_sha256` (catches any post-generation tampering)
      - missing BOTH valid `audio_metrics` and valid `ui_metrics`
    """
    if not isinstance(data, dict):
        return False
    required_keys = {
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
        "integrity_sha256",
    }
    if not required_keys.issubset(data.keys()):
        return False
    if data.get("receipt_version") != "l3.v1":
        return False
    if str(data.get("target_format", "")).lower() not in _VALID_TARGET_FORMATS:
        return False

    # 1. Canonical verdict object check
    verdict = data.get("verdict")
    if not isinstance(verdict, dict):
        return False
    if verdict.get("passed") is not True:
        return False
    if verdict.get("tier") != "L3":
        return False
    if verdict.get("failures"):
        return False

    # 2. Commit SHA check (valid hex, and matches current repo HEAD)
    commit_sha = data.get("commit_sha")
    if not isinstance(commit_sha, str) or not _COMMIT_HEX_RE.match(commit_sha.lower()):
        return False
    if head_full_sha and head_full_sha != "unknown":
        if not head_full_sha.lower().startswith(commit_sha.lower()):
            return False

    # 3. Integrity digest check (catches tampered sha256_inputs, verdict, symbols, metrics, commit_sha)
    integrity = data.get("integrity_sha256")
    if not isinstance(integrity, str) or not _SHA256_HEX_RE.match(integrity):
        return False
    if integrity != _compute_receipt_integrity_sha256(data):
        return False

    # 4. At least one valid audio_metrics or ui_metrics payload MUST be present
    audio_m = data.get("audio_metrics")
    ui_m = data.get("ui_metrics")
    has_valid_audio = (
        isinstance(audio_m, dict)
        and bool(audio_m)
        and not audio_m.get("silent")
        and _REQUIRED_AUDIO_METRIC_KEYS.issubset(audio_m.keys())
    )
    has_valid_ui_single = (
        isinstance(ui_m, dict)
        and "mean_delta_e76" in ui_m
        and "ssim" in ui_m
    )
    has_valid_ui_seq = (
        isinstance(ui_m, dict)
        and isinstance(ui_m.get("steps"), list)
        and len(ui_m["steps"]) > 0
        and "worst_mean_delta_e76" in ui_m
        and "min_ssim" in ui_m
    )
    has_valid_ui = has_valid_ui_single or has_valid_ui_seq
    if not (has_valid_audio or has_valid_ui):
        return False

    # 5. sha256_inputs must be a non-empty dict of valid 64-hex SHA-256 digests with required pairs
    sha_inputs = data.get("sha256_inputs")
    if not isinstance(sha_inputs, dict) or not sha_inputs:
        return False
    for k, v in sha_inputs.items():
        if not isinstance(k, str) or not k:
            return False
        if not isinstance(v, str) or not _SHA256_HEX_RE.match(v):
            return False
    if has_valid_audio and not ("ref_wav" in sha_inputs and "dut_wav" in sha_inputs):
        return False
    if has_valid_ui_single and not ("ref_png" in sha_inputs and "dut_png" in sha_inputs):
        return False
    if has_valid_ui_seq:
        has_ref_step = any(k.endswith("_ref") or k == "ref_png" for k in sha_inputs)
        has_dut_step = any(k.endswith("_dut") or k == "dut_png" for k in sha_inputs)
        if not (has_ref_step and has_dut_step):
            return False

    # 6. symbols_exercised must be a non-empty list of non-empty strings
    syms = data.get("symbols_exercised")
    if not isinstance(syms, list) or not any(isinstance(s, str) and s for s in syms):
        return False

    return True


def _load_l3_receipts(repo_root: pathlib.Path, receipts_dir: pathlib.Path | None = None) -> dict[str, dict[str, Any]]:
    """Load and validate signed offline differential oracle L3 receipts from `tools/oracle/receipts/*.json`."""
    rdir = receipts_dir or (repo_root / "tools/oracle/receipts")
    if not rdir.is_dir():
        return {}
    head_full = _git_head_sha(repo_root, full=True)
    by_sym: dict[str, dict[str, Any]] = {}
    for p in sorted(rdir.glob("*.json")):
        try:
            data = json.loads(p.read_text(encoding="utf-8"))
        except Exception:
            continue
        if not _validate_l3_receipt_for_ledger(data, head_full):
            continue
        rel = p.relative_to(repo_root).as_posix() if p.is_relative_to(repo_root) else str(p)
        file_sha = _sha256_file(p)
        for sym in data.get("symbols_exercised", []):
            if isinstance(sym, str) and sym:
                by_sym[sym] = {
                    "receipt": rel,
                    "receipt_sha256": file_sha,
                    "integrity_sha256": data["integrity_sha256"],
                    "commit_sha": data["commit_sha"],
                    "reference_binary": data["reference_binary"],
                    "patch": data["patch"],
                }
    return by_sym


def _load_corpus_usage(repo_root: pathlib.Path) -> dict[str, dict[str, dict[str, int]]]:
    """Load docs/parity/corpus-usage.json into `{section: {symbol: {libraries, patches, calls}}}`."""
    path = repo_root / "docs/parity/corpus-usage.json"
    if not path.is_file():
        return {}
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        return {}
    out: dict[str, dict[str, dict[str, int]]] = {}
    for fmt, fpayload in data.items():
        if not isinstance(fpayload, dict) or not isinstance(fpayload.get("usage"), dict):
            continue
        usage = fpayload["usage"]
        for cat, rows in usage.items():
            key = f"{fmt}.{cat}"
            out[key] = {
                r["symbol"]: {
                    "libraries": int(r.get("libraries", 0)),
                    "patches": int(r.get("patches", 0)),
                    "calls": int(r.get("calls", 0)),
                }
                for r in rows
            }
    return out


def _collect_real_engine_tests(repo_root: pathlib.Path) -> tuple[list[rust_scan.TestFunctionRef], dict[str, str]]:
    """Scan ONLY real Engine/Rack behavioral test suites (NEVER MockHost, NEVER parser-only ksp/tests)."""
    tests: list[rust_scan.TestFunctionRef] = []
    file_hashes: dict[str, str] = {}
    roots = [
        repo_root / "crates/app/host/tests",
        repo_root / "crates/engine/engine/tests",
    ]
    fmt_dir = repo_root / "crates/format"
    if fmt_dir.is_dir():
        for d in sorted(fmt_dir.iterdir()):
            if d.is_dir() and (d / "tests").is_dir():
                roots.append(d / "tests")
    for r in roots:
        if not r.is_dir():
            continue
        for p in sorted(r.rglob("*.rs")):
            rel = p.relative_to(repo_root).as_posix()
            txt = p.read_text(encoding="utf-8", errors="ignore")
            extracted = rust_scan.extract_rust_test_functions(txt, rel)
            real = [t for t in extracted if t.uses_real_engine and not t.uses_mock_host]
            if real:
                file_hashes[rel] = _sha256_file(p)
                tests.extend(real)
    return tests, file_hashes


def _collect_measured_ksp_probes(repo_root: pathlib.Path) -> list[tuple[str, str, str]]:
    """Return `[(rel_path, clean_text, sha256)]` for KSP probes with `.measured` files."""
    out: list[tuple[str, str, str]] = []
    for pat in ("tools/kontakt-oracle/probes/ksp/*.kspp", "tools/ksp-ui/probes/*.ksp"):
        for p in sorted(repo_root.glob(pat)):
            if p.with_suffix(".measured").is_file():
                rel = p.relative_to(repo_root).as_posix()
                clean = rust_scan.strip_ksp_comments(p.read_text(encoding="utf-8", errors="ignore"))
                out.append((rel, clean, _sha256_file(p)))
    return out


def _detect_kontakt_disqualifiers(repo_root: pathlib.Path) -> dict[str, str]:
    """Detect live source-level Kontakt no-ops, dead stores, and known broken semantics dynamically."""
    bad: dict[str, str] = {}

    # 1. Runtime silent `=> ()` no-ops in runtime.rs
    rt_path = repo_root / "crates/engine/engine/src/runtime.rs"
    if rt_path.is_file():
        rt_txt = rust_scan.strip_rust_comments(rt_path.read_text(encoding="utf-8", errors="ignore"))
        noops = rust_scan.parse_kontakt_runtime_noops(rt_txt)
        # Exclude AttachZone / SetUiWfProperty because script-ui/src/controls.rs handles them
        noops -= {"AttachZone", "SetUiWfProperty"}
        # Map Action PascalCase back to snake_case builtin names via builtins.rs
        b_path = repo_root / "crates/script/ksp/src/builtins.rs"
        if b_path.is_file():
            for b in rust_scan.parse_ksp_builtins_rs(b_path.read_text(encoding="utf-8", errors="ignore")):
                if b.variant in noops:
                    bad[f"kontakt.ksp.cmd.{b.name}"] = f"silent no-op Action::{b.variant} => () in runtime.rs"
        # Check %GROUPS_SELECTED boolean-mask bug (`is_ok_and(|g| g < self.plan.groups.len())`)
        if "Action::GroupsSelected =>" in rt_txt and "self.plan.groups.len()" in rt_txt:
            bad["kontakt.ksp.var.GROUPS_SELECTED"] = "broken boolean mask (expected dense group index list)"

    # 2. Check %GROUPS_AFFECTED boolean-mask bug in script.rs
    sc_path = repo_root / "crates/engine/engine/src/script.rs"
    if sc_path.is_file():
        sc_txt = rust_scan.strip_rust_comments(sc_path.read_text(encoding="utf-8", errors="ignore"))
        if re.search(r"Action::GroupsAffected\s*=>[^\n;]*self\.masks\.allows\(", sc_txt):
            bad["kontakt.ksp.var.GROUPS_AFFECTED"] = "broken boolean mask (expected dense group index list)"

    # 3. Check ShowLibraryTab silent no-op in script-ui/src/lib.rs
    sui_path = repo_root / "crates/engine/script-ui/src/lib.rs"
    if sui_path.is_file():
        sui_txt = rust_scan.strip_rust_comments(sui_path.read_text(encoding="utf-8", errors="ignore"))
        if re.search(r"Action::ShowLibraryTab\s*=>\s*HostValue::Nothing", sui_txt):
            bad["kontakt.ksp.cmd.show_library_tab"] = "silent no-op Action::ShowLibraryTab => HostValue::Nothing"

    # 4. Check dead-store engine fields (global_key, global_scale, async_subs, voice_limits)
    eng_src = ""
    for p in sorted((repo_root / "crates/engine/engine/src").rglob("*.rs")):
        if p.name in ("runtime.rs", "lib.rs"):
            continue
        eng_src += "\n" + rust_scan.strip_rust_comments(p.read_text(encoding="utf-8", errors="ignore"))
    if "global_key" not in eng_src:
        bad["kontakt.ksp.cmd.set_global_key"] = "dead-store field Engine::global_key never read by DSP/MIDI"
    if "global_scale" not in eng_src:
        bad["kontakt.ksp.cmd.set_global_scale"] = "dead-store field Engine::global_scale never read by DSP/MIDI"
    if "async_subs" not in eng_src:
        bad["kontakt.ksp.cmd.subscribe_async"] = "dead-store field Engine::async_subs never dispatched"
    if "voice_limits" not in eng_src:
        bad["kontakt.ksp.cmd.set_voice_limit"] = "dead-store field Engine::voice_limits never enforced"
        bad["kontakt.ksp.cmd.get_voice_limit"] = "dead-store field Engine::voice_limits never enforced"

    # 5. Check get_sel_zones_idx stub returning -1
    zc_path = repo_root / "crates/engine/engine/src/zone_commands.rs"
    if zc_path.is_file():
        zc_txt = rust_scan.strip_rust_comments(zc_path.read_text(encoding="utf-8", errors="ignore"))
        if re.search(r"GetSelZonesIdx\s*=>\s*\{[^}]*\*cell\s*=\s*-1", zc_txt, re.S):
            bad["kontakt.ksp.cmd.get_sel_zones_idx"] = "constant stub always writes -1"

    # 6. watch_var / watch_array_idx compile to 0 ops
    ce_path = repo_root / "crates/script/ksp/src/compile/expr.rs"
    if ce_path.is_file():
        ce_txt = rust_scan.strip_rust_comments(ce_path.read_text(encoding="utf-8", errors="ignore"))
        if "WatchVar" in ce_txt and "WatchArrayIdx" in ce_txt:
            if re.search(r"Builtin::WatchVar\s*\|\s*Builtin::WatchArrayIdx\s*=>\s*\{?\s*\(\s*\)", ce_txt, re.S) or (
                "WatchVar | Builtin::WatchArrayIdx" in ce_txt and "Ok(None)" in ce_txt
            ):
                bad["kontakt.ksp.cmd.watch_var"] = "0-op compiler no-op"
                bad["kontakt.ksp.cmd.watch_array_idx"] = "0-op compiler no-op"

    # 7. Silent `core_cell` Gain(0.0) placeholder stub in `kontakt-effects/src/core_cell.rs`
    cc_path = repo_root / "crates/format/kontakt-effects/src/core_cell.rs"
    if cc_path.is_file():
        cc_txt = rust_scan.strip_rust_comments(cc_path.read_text(encoding="utf-8", errors="ignore"))
        if "ir::EffectKind::Gain(0.0)" in cc_txt:
            bad["kontakt.dsp.core_cell"] = (
                "silent stub: ir::EffectKind::Gain(0.0) placeholder in crates/format/kontakt-effects/src/core_cell.rs"
            )

    # 8. Dead-stored / readback-only $CONTROL_PAR_* controls: any CONTROL_PAR listed
    #    only in face/src/lib.rs CARRIED (without a real consumer in widget.rs,
    #    script-ui, ui-view, ui, or plugin) or NKS_* metadata-only controls MUST NOT
    #    receive L2 from readback-only `control_pars_*.kspp` probes.
    bad.update(_detect_dead_stored_control_pars(repo_root))

    return bad


# KSP query/state control parameters computed directly by `crates/engine/script-ui/src/`
# via numeric IDs rather than string names.
_SCRIPT_UI_COMPUTED_CONTROL_PARS = frozenset(
    {
        "CONTROL_PAR_CUSTOM_ID",
        "CONTROL_PAR_NUM_ITEMS",
        "CONTROL_PAR_SELECTED_ITEM_IDX",
        "CONTROL_PAR_KEY_SHIFT",
        "CONTROL_PAR_KEY_ALT",
        "CONTROL_PAR_KEY_CONTROL",
        "CONTROL_PAR_TEXTLINE",
        "CONTROL_PAR_TYPE",
    }
)


def _is_readback_only_control_probe(rel_path: str) -> bool:
    """True when `rel_path` is a readback-only `control_pars_*.kspp` probe that
    tests `set_control_par`/`get_control_par` storage without UI/host execution."""
    return rel_path.startswith("tools/kontakt-oracle/probes/ksp/control_par")


def _detect_dead_stored_control_pars(repo_root: pathlib.Path) -> dict[str, str]:
    """Detect `$CONTROL_PAR_*` symbols that are dead-stored/no-op (no live UI/host consumer)."""
    bad: dict[str, str] = {}
    face_lib = repo_root / "crates/app/face/src/lib.rs"
    if not face_lib.is_file():
        return bad
    face_txt = rust_scan.strip_rust_comments(face_lib.read_text(encoding="utf-8", errors="ignore"))

    # Collect active runtime consumers (excluding face/src/lib.rs allow-lists & host/src/script.rs law table).
    consumer_chunks: list[str] = []
    for d in (
        "crates/app/face/src",
        "crates/app/ui-view/src",
        "crates/app/ui/src",
        "crates/engine/script-ui/src",
        "crates/engine/behaviour/src",
        "crates/engine/engine/src",
        "plugin/src",
    ):
        base = repo_root / d
        if not base.is_dir():
            continue
        for p in sorted(base.rglob("*.rs")):
            if p.name == "tests.rs":
                continue
            rel = p.relative_to(repo_root).as_posix()
            txt = rust_scan.strip_rust_comments(p.read_text(encoding="utf-8", errors="ignore"))
            if rel == "crates/app/face/src/lib.rs":
                # Strip the passive CARRIED/MAPPED allow-list arrays; keep COLORS, STATE_FONTS, and logic.
                txt = re.sub(r"const\s+(?:CARRIED|MAPPED)\s*:\s*&\[&str\]\s*=\s*&\[.*?\];", "", txt, flags=re.S)
            consumer_chunks.append(txt)
    consumers = "\n".join(consumer_chunks)

    # Check every entry in face/src/lib.rs CARRIED: if neither script-ui computed nor consumed, disqualify.
    m_carried = re.search(r"const\s+CARRIED\s*:\s*&\[&str\]\s*=\s*&\[(.*?)\];", face_txt, re.S)
    if m_carried:
        for bare in re.findall(r'"\$(CONTROL_PAR_[A-Z0-9_]+)"', m_carried.group(1)):
            if bare in _SCRIPT_UI_COMPUTED_CONTROL_PARS:
                continue
            if bare == "CONTROL_PAR_IDENTIFIER" and "find_control_by_identifier" in consumers:
                continue
            if bare == "CONTROL_PAR_NONE" and "ParRead::Unset" in consumers:
                continue
            if bare not in consumers:
                bad[f"kontakt.ctrlpar.{bare}"] = (
                    "dead-stored/no-op control_par (no live UI/host consumer; readback-only .kspp probe disqualified)"
                )

    # Check NKS control parameters: stored as passive metadata without NKS2 runtime behavior.
    for bare in ("CONTROL_PAR_NKS_TYPE", "CONTROL_PAR_NKS_STYLE", "CONTROL_PAR_NKS_NUM_VALUES", "CONTROL_PAR_NKS_STR_VALUES"):
        if bare not in consumers:
            bad[f"kontakt.ctrlpar.{bare}"] = "passive NKS2 metadata only (no NKS2 host/browser runtime)"

    return bad


def _detect_uvi_disqualifiers(
    repo_root: pathlib.Path,
    uvi_abi: dict[str, Any],
    uvi_audit: rust_scan.UviSchemaAudit,
) -> dict[str, str]:
    """Detect live source-level UVI Lua signature mismatches, dead tables, missing callbacks, and fabricated XML."""
    bad: dict[str, str] = {}

    prelude_path = repo_root / "crates/script/lua/src/prelude.lua"
    prelude_clean = (
        rust_scan.strip_lua_comments(prelude_path.read_text(encoding="utf-8", errors="ignore"))
        if prelude_path.is_file()
        else ""
    )
    prelude_fns = rust_scan.parse_lua_functions(prelude_clean)

    # 1. Check onProgramChange actually dispatched in prelude.lua
    if "onProgramChange" not in prelude_clean:
        bad["uvi.lua.cb.onProgramChange"] = "0 occurrences in prelude.lua (never dispatched)"

    # 2. Check dead __midi_flags (written in prelude.lua, 0 readers in Rust crates)
    rust_lua_src = "\n".join(
        rust_scan.strip_rust_comments(p.read_text(encoding="utf-8", errors="ignore"))
        for p in sorted((repo_root / "crates/script/lua/src").rglob("*.rs"))
    )
    if "__midi_flags" in prelude_clean and "__midi_flags" not in rust_lua_src:
        for fn in ("enable_data_entry_as_cc", "enable_nrpn_as_cc", "enable_rpn_as_cc"):
            bad[f"uvi.lua.fn.{fn}"] = "dead Lua table __midi_flags (0 Rust readers)"

    # 3. Check verified UVI 4.0.9 parameter signatures & order against prelude.lua!
    # polyAfterTouch(v, n, ch, inp) vs wrong (note, value, ...)
    if "polyAfterTouch" in prelude_fns:
        args = prelude_fns["polyAfterTouch"]
        if len(args) >= 2 and ("note" in args[0].lower() or "val" in args[1].lower()):
            bad["uvi.lua.fn.polyAfterTouch"] = (
                f"swapped args ({', '.join(args)}) vs UVI 4.0.9 polyAfterTouch(v, n, ch, inp)"
            )
    # setPlaybackOptions(oscillator, start, end_, loopType, loopStart, loopEnd, playForward, callback)
    if "setPlaybackOptions" in prelude_fns:
        args = prelude_fns["setPlaybackOptions"]
        if len(args) < 8:
            bad["uvi.lua.fn.setPlaybackOptions"] = (
                f"wrong arity/signature ({', '.join(args)}) vs UVI 4.0.9 8-arg positional signature"
            )
    # fadein(voiceId, duration, reset, layer) & fadeout(voiceId, duration, killVoice, reset, layer)
    if "fadein" in prelude_fns and len(prelude_fns["fadein"]) < 4:
        bad["uvi.lua.fn.fadein"] = (
            f"drops reset/layer ({', '.join(prelude_fns['fadein'])}) vs UVI 4.0.9 fadein(voiceId, duration, reset, layer)"
        )
    if "fadeout" in prelude_fns and len(prelude_fns["fadeout"]) < 5:
        bad["uvi.lua.fn.fadeout"] = (
            f"drops reset/layer ({', '.join(prelude_fns['fadeout'])}) vs UVI 4.0.9 fadeout(voiceId, duration, killVoice, reset, layer)"
        )
    # createMidiFile(maxNumTracks, maxNumEvents, callback)
    if "createMidiFile" in prelude_fns and len(prelude_fns["createMidiFile"]) < 3:
        bad["uvi.lua.fn.createMidiFile"] = (
            f"drops args ({', '.join(prelude_fns['createMidiFile'])}) vs UVI 4.0.9 createMidiFile(maxNumTracks, maxNumEvents, callback)"
        )

    # 4. Disqualify XML elements with fabricated attributes or `report: nothing` laundering
    fab_by_tag: dict[str, list[str]] = collections.defaultdict(list)
    for item in uvi_audit.fabricated_attrs:
        fab_by_tag[item["tag"]].append(item["attr"])
    for tag, attrs in fab_by_tag.items():
        bad[f"uvi.xml.elem.{tag}"] = f"fabricated XML attrs not in UVI 4.0.9 ABI: {', '.join(sorted(set(attrs))[:6])}"
    for item in uvi_audit.laundered_modules:
        tag = item["tag"]
        bad.setdefault(
            f"uvi.xml.elem.{tag}",
            f"diagnostic laundering: report: nothing ({item['valid_attrs']}/{item['abi_attrs']} ABI attrs)",
        )

    return bad



_UVI_WIDGET_CLASSES = frozenset(
    {
        "AudioMeter",
        "Button",
        "DnDArea",
        "FileSelector",
        "Image",
        "Knob",
        "Label",
        "Menu",
        "MultiStateButton",
        "NumBox",
        "OnOffButton",
        "Panel",
        "ParamKnob",
        "ParamMenu",
        "ParamNumBox",
        "ParamOnOffButton",
        "ParamSlider",
        "ParameterValue",
        "SVG",
        "Slider",
        "Table",
        "Viewport",
        "WaveView",
        "XY",
    }
)
_UVI_BINDABLE_CLASSES = frozenset(
    {"ParamKnob", "ParamMenu", "ParamNumBox", "ParamOnOffButton", "ParamSlider", "ParameterValue", "WaveView"}
)
_UVI_RANGE_CLASSES = frozenset({"Knob", "Slider", "NumBox", "ParamKnob", "ParamSlider", "Table"})
_UVI_LOTTIE_CLASSES = frozenset(
    {"AudioMeter", "Button", "Knob", "OnOffButton", "ParamKnob", "ParamOnOffButton", "ParamSlider", "Slider"}
)
_UVI_MENU_CLASSES = frozenset({"Menu", "MultiStateButton"})
_UVI_CONSTRUCTOR_CLASSES = _UVI_WIDGET_CLASSES | frozenset({"MidiEvent", "MidiSequence"})
_UVI_CTOR_ASSIGN_RE = re.compile(
    r"\b(?:local\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(?:[A-Za-z_][A-Za-z0-9_]*\s*[:.]\s*)?"
    r"(" + "|".join(sorted(_UVI_CONSTRUCTOR_CLASSES, key=len, reverse=True)) + r")\s*(?:\(|\{)"
)
_UVI_TASK_RETURN_OWNERS: tuple[tuple[re.Pattern[str], tuple[str, ...]], ...] = (
    (re.compile(r"\b(?:local\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*browseForFile\s*\("), ("AsyncBrowseForFileTask", "AsyncTask")),
    (re.compile(r"\b(?:local\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(?:loadData|loadTextData)\s*\("), ("AsyncDataLoadTask", "AsyncTask")),
    (re.compile(r"\b(?:local\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(?:saveData|saveTextData|saveMidi)\s*\("), ("AsyncDataSaveTask", "AsyncTask")),
    (re.compile(r"\b(?:local\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*listFiles\s*\("), ("AsyncListFilesTask", "AsyncTask")),
    (re.compile(r"\b(?:local\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*loadMidi\s*\("), ("AsyncMidiFileLoadTask", "AsyncTask")),
    (re.compile(r"\b(?:local\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*createMidiFile\s*\("), ("MidiSequence", "AsyncMidiFileLoadTask", "AsyncTask")),
    (re.compile(r"\b(?:local\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(?:purge|unpurge|loadSample|setPlaybackOptions)\s*\("), ("AsyncTask",)),
)


def _is_uvi_class_member_wired(
    owner: str,
    mem: str,
    prelude_clean: str,
    widgets_clean: str,
    lua_fns_defined: dict[str, list[str]],
) -> bool:
    """Owner-qualified L1 wiring check for `uvi.lua.classes` (`Owner.member`)."""
    lua_clean = prelude_clean + "\n" + widgets_clean
    if mem == owner:
        return (
            f'"{owner}"' in prelude_clean
            or f"init.{owner}" in widgets_clean
            or f"{owner}.{owner}" in lua_fns_defined
            or bool(re.search(rf"\b{re.escape(owner)}\s*=", lua_clean))
        )
    if mem in ("Type", "Parameters"):
        return bool(
            re.search(rf"\b{re.escape(owner)}\s*\.\s*{re.escape(mem)}\s*=", prelude_clean)
            or re.search(rf"\b{re.escape(owner)}\s*=\s*\{{[^}}]*\b{re.escape(mem)}\s*=", prelude_clean, re.S)
        )
    if owner.startswith("Async"):
        if mem == "cancel":
            return (
                f"{owner}:cancel" in lua_fns_defined
                or f"{owner}.cancel" in lua_fns_defined
                or (f"{owner} = task_class()" in prelude_clean and "Task:cancel" in lua_fns_defined)
            )
        return bool(
            re.search(rf"make_task\s*\(\s*{re.escape(owner)}\s*,\s*\{{[^}}]*\b{re.escape(mem)}\s*=", prelude_clean)
        )
    if owner == "MidiSequence":
        return f"MidiSequence:{mem}" in lua_fns_defined or f"MidiSequence.{mem}" in lua_fns_defined
    if owner == "SampledReverb":
        return f"Element.{mem}" in lua_fns_defined or f"Element:{mem}" in lua_fns_defined
    if owner in ("Element", "Keygroup", "Oscillator", "SampleBasedOscillator", "SampleMappingOscillator", "SamplePlayer"):
        if (
            f"{owner}.{mem}" in lua_fns_defined
            or f"{owner}:{mem}" in lua_fns_defined
            or f"Element.{mem}" in lua_fns_defined
            or f"Element:{mem}" in lua_fns_defined
        ):
            return True
        return bool(re.search(rf'key\s*==\s*"{re.escape(mem)}"', prelude_clean))
    if owner == "Widget" or owner in _UVI_WIDGET_CLASSES:
        owner_exists = owner == "Widget" or f'"{owner}"' in prelude_clean or f"init.{owner}" in widgets_clean
        if not owner_exists:
            return False
        if mem == "bind":
            return owner in _UVI_BINDABLE_CLASSES and "w.bind" in widgets_clean
        if mem == "toString":
            return owner == "ParameterValue" and "w.toString" in widgets_clean
        if mem == "push":
            return owner == "Button" and "w.push" in widgets_clean
        if mem == "setRange":
            return owner in _UVI_RANGE_CLASSES and "w.setRange" in lua_clean
        if mem == "setLottieAnimation":
            return owner in _UVI_LOTTIE_CLASSES and "w.setLottieAnimation" in widgets_clean
        if mem in ("addItem", "setItem", "getText"):
            return owner in _UVI_MENU_CLASSES and bool(re.search(rf"\b{re.escape(mem)}\s*=", prelude_clean))
        if mem in ("setStripImage", "setValue", "getValue"):
            return bool(re.search(rf"\b{re.escape(mem)}\s*=", lua_clean))
        return bool(re.search(rf'(?:\b{re.escape(mem)}\b|"{re.escape(mem)}")', lua_clean))
    return (
        f"{owner}.{mem}" in lua_fns_defined
        or f"{owner}:{mem}" in lua_fns_defined
    )


def _infer_uvi_lua_var_owners(lua_code: str) -> dict[str, set[str]]:
    """Infer receiver class ownership `var_name -> {OwnerClass, ...}` in comment-stripped Lua."""
    owners: dict[str, set[str]] = collections.defaultdict(set)
    owners["Program"].add("Element")
    for m in _UVI_CTOR_ASSIGN_RE.finditer(lua_code):
        var, cls = m.group(1), m.group(2)
        owners[var].add(cls)
        if cls in _UVI_WIDGET_CLASSES and cls != "ParameterValue":
            owners[var].add("Widget")
    for rx, cls_list in _UVI_TASK_RETURN_OWNERS:
        for m in rx.finditer(lua_code):
            owners[m.group(1)].update(cls_list)
    # Callback parameters on async loaders/listers
    for m in re.finditer(r"\b(?:loadData|loadTextData)\s*\([^,]+,\s*function\s*\(\s*\w+\s*,\s*(\w+)", lua_code):
        owners[m.group(1)].update(("AsyncDataLoadTask", "AsyncTask"))
    for m in re.finditer(r"\blistFiles\s*\([^)]*function\s*\(\s*(\w+)", lua_code):
        owners[m.group(1)].update(("AsyncListFilesTask", "AsyncTask"))
    for m in re.finditer(r"\bloadMidi\s*\([^)]*function\s*\(\s*(\w+)", lua_code):
        owners[m.group(1)].update(("AsyncMidiFileLoadTask", "AsyncTask"))
    for m in re.finditer(r"\b(?:saveData|saveTextData|saveMidi)\s*\([^)]*function\s*\(\s*(\w+)", lua_code):
        owners[m.group(1)].update(("AsyncDataSaveTask", "AsyncTask"))
    # Program hierarchy assignments
    for m in re.finditer(r"\b(?:local\s+)?(\w+)\s*=\s*[\w.\[\]]+\.layers\[[^\]]+\]", lua_code):
        owners[m.group(1)].add("Element")
    for m in re.finditer(r"\b(?:local\s+)?(\w+)\s*=\s*[\w.\[\]]+\.keygroups\[[^\]]+\]", lua_code):
        owners[m.group(1)].update(("Keygroup", "Element"))
    for m in re.finditer(
        r"\b(?:local\s+)?(\w+)\s*=\s*[\w.\[\]]+\.(?:oscillators\[[^\]]+\]|findOscillator\([^)]*\))",
        lua_code,
    ):
        v = m.group(1)
        owners[v].update(("Element", "Oscillator", "SampleBasedOscillator", "SamplePlayer"))
        if re.search(
            rf"\b{re.escape(v)}\s*:\s*(?:loadMapping|getNumZones|getLoadingStatus|purgeZones|unpurgeZones|waitForLoading)\b"
            rf"|SampleMappingOscillator\s*\.\s*\w+\s*\(\s*{re.escape(v)}\b",
            lua_code,
        ):
            owners[v].add("SampleMappingOscillator")
    for m in re.finditer(
        r"\b(?:local\s+)?(\w+)\s*=\s*[\w.\[\]]+\.(?:inserts\[[^\]]+\]|effects\[[^\]]+\]|findFilter\([^)]*\)|findModulator\([^)]*\))",
        lua_code,
    ):
        v = m.group(1)
        owners[v].add("Element")
        if re.search(rf"\b{re.escape(v)}\s*:\s*loadImpulse\s*\(", lua_code):
            owners[v].add("SampledReverb")
    return owners


def _test_proves_uvi_class_member(
    lua_code: str,
    var_owners: dict[str, set[str]],
    owner: str,
    mem: str,
) -> bool:
    """Strictly owner-qualified L2 proof check for `Owner.member` (blocks cross-class false matches)."""
    if mem == owner:
        return bool(
            re.search(
                rf"(?:^|[^.\w])(?:[A-Za-z_][A-Za-z0-9_]*\s*:\s*)?{re.escape(owner)}\s*(?:\(|\{{)",
                lua_code,
            )
        )
    # 1. Explicit static / class-qualified access `Owner.mem` or `Owner:mem`
    if re.search(rf"\b{re.escape(owner)}\s*[.:]\s*{re.escape(mem)}\b", lua_code):
        return True
    # 2. Constructor table field `Owner { ..., mem = ... }` (or `Widget` base field on any widget ctor)
    ctor_classes = _UVI_WIDGET_CLASSES if owner == "Widget" else ({owner} if owner in _UVI_CONSTRUCTOR_CLASSES else set())
    for ccls in ctor_classes:
        for cm in re.finditer(rf"\b{re.escape(ccls)}\s*\{{([^}}]+)\}}", lua_code, re.S):
            if re.search(rf"\b{re.escape(mem)}\s*=", cm.group(1)):
                return True
    # 3. Instance method / property read or write `v:mem(...)`, `v.mem = ...`, `v.mem` where `owner in var_owners[v]`
    owned_vars = [v for v, oset in var_owners.items() if owner in oset]
    for v in owned_vars:
        if re.search(rf"\b{re.escape(v)}\s*[.:]\s*{re.escape(mem)}\b", lua_code):
            return True
    # 4. Chained Program tree expressions (`Program.layers[1]:setParameter(...)`, `...oscillators[1].sampleInfo`)
    if owner == "Element" and re.search(rf"\bProgram(?:\.[\w\[\]]+)*\s*[.:]\s*{re.escape(mem)}\b", lua_code):
        return True
    if owner in ("Oscillator", "SampleBasedOscillator", "SamplePlayer") and re.search(
        rf"\.oscillators\[[^\]]+\]\s*[.:]\s*{re.escape(mem)}\b", lua_code
    ):
        return True
    return False


_MULTI_FORMAT_TEST_RES: dict[str, re.Pattern[str]] = {
    "toontrack": re.compile(r"crates/format/toontrack/|toontrack_kit\.rs|\bkontra_format_toontrack\b|\.sdx\b|\.ezx\b"),
    "ample": re.compile(r"crates/format/ample/|\bkontra_format_ample\b|\.acpf\b|\.ascf\b|_DBConfig\.cf\b"),
    "sfz": re.compile(r"crates/format/sfz/|sfz_loading\.rs|\bkontra_format_sfz\b|\.sfz\b|<region>"),
    "sf2": re.compile(r"crates/format/sf2/|\bkontra_format_sf2\b|\ban_sf2_|\.sf2\b"),
    "decentsampler": re.compile(r"crates/format/decentsampler/|\bkontra_format_decentsampler\b|\.dspreset\b|\.dslibrary\b|<DecentSampler\b"),
    "hydrogen": re.compile(r"crates/format/hydrogen/|\bkontra_format_hydrogen\b|\.h2drumkit\b|drumkit\.xml\b|<drumkit_info\b"),
    "native": re.compile(r"crates/format/native/|\bkontra_format_native\b|\bnative_kontra_|a_native_kontra_|\.kontra\b"),
}


def _evaluate_secondary_format_rows(
    repo_root: pathlib.Path,
    fmt: str,
    real_tests: list[rust_scan.TestFunctionRef],
    test_hashes: dict[str, str],
) -> list[tuple[str, str, str, bool, dict[str, str] | None, str]]:
    """Evaluate machine-attested L0-L2 parity rows for non-Kontakt/non-UVI sampler format `fmt`."""
    crate_dir = repo_root / "crates/format" / fmt / "src"
    if not crate_dir.is_dir():
        return []
    fmt_src = "\n".join(
        rust_scan.strip_rust_comments(p.read_text(encoding="utf-8", errors="ignore"))
        for p in sorted(crate_dir.rglob("*.rs"))
        if p.name != "tests.rs"
    )
    inst_path = repo_root / "crates/app/host/src/instrument.rs"
    inst_src = (
        rust_scan.strip_rust_comments(inst_path.read_text(encoding="utf-8", errors="ignore"))
        if inst_path.is_file()
        else ""
    )
    crate_ident = f"kontra_format_{fmt.replace('-', '_')}::"
    in_registry = crate_ident in inst_src
    has_format_impl = ("impl Format for" in fmt_src) and ("fn sniff(" in fmt_src) and ("fn load(" in fmt_src)
    has_ir_translation = ("Instrument" in fmt_src) and ("zones" in fmt_src or "Zone" in fmt_src) and ("groups" in fmt_src or "Group" in fmt_src)

    rx = _MULTI_FORMAT_TEST_RES.get(
        fmt,
        re.compile(rf"crates/format/{re.escape(fmt)}/|\b{re.escape(crate_ident)}"),
    )
    l2_match: dict[str, str] | None = None
    for t in real_tests:
        if rx.search(t.file) or rx.search(t.body):
            l2_match = {
                "test_id": f"{t.file}::{t.fn_name}",
                "source_sha256": test_hashes.get(t.file, ""),
            }
            break

    label = fmt.capitalize()
    return [
        (
            f"{fmt}.format.registry_sniff_scan",
            "format.loader",
            f"{label} Format Sniff, Scan & Container Loader",
            in_registry and has_format_impl,
            l2_match if (in_registry and has_format_impl) else None,
            "" if (in_registry and has_format_impl) else f"{fmt} missing Format impl or host registry entry",
        ),
        (
            f"{fmt}.format.ir_plan_translation",
            "format.translation",
            f"{label} IR Zone, Group & Envelope/DSP Translation",
            has_ir_translation,
            l2_match if has_ir_translation else None,
            "" if has_ir_translation else f"{fmt} missing IR zone/group translation",
        ),
        (
            f"{fmt}.host.rack_playback",
            "host.runtime",
            f"{label} Host Rack Real-Time Engine Playback",
            in_registry and has_format_impl and has_ir_translation,
            l2_match if (in_registry and has_format_impl and has_ir_translation) else None,
            "" if (in_registry and has_format_impl and has_ir_translation) else f"{fmt} not wired into Rack::load",
        ),
    ]


def _find_matching_test(
    tests: list[rust_scan.TestFunctionRef],
    file_hashes: dict[str, str],
    pattern: re.Pattern[str],
    exclude_fns: set[str] | None = None,
) -> dict[str, str] | None:
    excl = exclude_fns or set()
    for t in tests:
        if t.fn_name in excl:
            continue
        if pattern.search(t.body):
            return {
                "test_id": f"{t.file}::{t.fn_name}",
                "source_sha256": file_hashes.get(t.file, ""),
            }
    return None


def compute_ledger(
    repo_root: pathlib.Path = KONTRA_ROOT,
    receipts_dir: pathlib.Path | None = None,
) -> dict[str, Any]:
    """Compute the full machine-attested L0-L4 Proof Ledger for the current repository tree."""
    k_abi = toml_io.load_toml(repo_root / "docs/parity/kontakt_abi.toml")
    u_abi = toml_io.load_toml(repo_root / "docs/parity/uvi_abi.toml")
    ksp_status = _load_ksp_status(repo_root)
    l3_receipts = _load_l3_receipts(repo_root, receipts_dir=receipts_dir)
    corpus_usage = _load_corpus_usage(repo_root)
    real_tests, test_hashes = _collect_real_engine_tests(repo_root)
    measured_probes = _collect_measured_ksp_probes(repo_root)

    # Split real tests into KSP-script vs UVI-Lua vs UVI-XML embedded-script views so Rust
    # std methods (`f32::abs()`, `f32::sin()`, `Vec::push()`, `thread::spawn()`), KSP/Lua
    # comments inside string literals, and `assert!(..., "...")` messages NEVER grant fake L2!
    ksp_tests: list[rust_scan.TestFunctionRef] = []
    uvi_lua_tests: list[rust_scan.TestFunctionRef] = []
    uvi_xml_tests: list[rust_scan.TestFunctionRef] = []
    for t in real_tests:
        ksp_code = rust_scan.extract_ksp_code_from_rust_test(t.body)
        if ksp_code and (
            re.search(r"\bon\s+(?:init|note|release|controller|ui_control|ui_controls|listener|pgs_changed|async_complete|persistence_changed|poly_at|rpn|nrpn|ui_update|midi_in)\b", ksp_code, re.I)
            or "$ENGINE_PAR_" in ksp_code
            or "$CONTROL_PAR_" in ksp_code
            or "$EVENT_PAR_" in ksp_code
            or "$ZONE_PAR_" in ksp_code
            or "$LOOP_PAR_" in ksp_code
        ):
            ksp_tests.append(
                rust_scan.TestFunctionRef(
                    file=t.file,
                    fn_name=t.fn_name,
                    body=ksp_code,
                    uses_real_engine=t.uses_real_engine,
                    uses_mock_host=t.uses_mock_host,
                )
            )

        is_uvi_test = (
            "uvi" in t.file.lower()
            or "kontra_lua" in t.body
            or "<UVI4" in t.body
            or "ScriptProcessor" in t.body
            or bool(re.search(r"\b(?:uvi|lua)_\w*\s*\(", t.body, re.I))
            or bool(re.search(r"\bfunction\s+on(?:Init|Note|Release|Controller|PitchBend|AfterTouch|PolyAfterTouch|Transport|Save|Load|ProgramChange)\b", t.body))
            or any(mk in t.body for mk in ("sendScriptModulation", "playNote(", "loadSample(", "loadImpulse(", "setKeyColour(", "setPlaybackOptions(", "waitForRelease("))
        )
        if is_uvi_test:
            lua_code = rust_scan.extract_uvi_lua_from_rust_test(t.body)
            if lua_code:
                uvi_lua_tests.append(
                    rust_scan.TestFunctionRef(
                        file=t.file,
                        fn_name=t.fn_name,
                        body=lua_code,
                        uses_real_engine=t.uses_real_engine,
                        uses_mock_host=t.uses_mock_host,
                    )
                )
            xml_code = rust_scan.extract_uvi_xml_from_rust_test(t.body)
            if xml_code:
                uvi_xml_tests.append(
                    rust_scan.TestFunctionRef(
                        file=t.file,
                        fn_name=t.fn_name,
                        body=xml_code,
                        uses_real_engine=t.uses_real_engine,
                        uses_mock_host=t.uses_mock_host,
                    )
                )

    # Load verified DSP oracle manifest
    dsp_oracle = {
        r["effect_id"]: r
        for r in _read_tsv(repo_root / "docs/parity/snapshots/dsp-oracle.tsv")
        if r.get("status") == "tested"
        and r.get("provenance") != "synthetic-approx"
        and r.get("kind") not in ("sanity", "unit")
    }

    # Parse modulation.rs structurally (NeedsIr/Sidechain NEVER wired!)
    mod_rs_path = repo_root / "crates/format/kontakt/src/modulation.rs"
    mod_impls = (
        rust_scan.parse_kontakt_modulation_rs(mod_rs_path.read_text(encoding="utf-8", errors="ignore"))
        if mod_rs_path.is_file()
        else {}
    )

    # Parse Kontakt effects.rs Read vs Unread
    eff_rs_path = repo_root / "crates/format/kontakt/src/effects.rs"
    eff_ir_ok: set[str] = set()
    if eff_rs_path.is_file():
        eff_clean = rust_scan.strip_rust_comments(eff_rs_path.read_text(encoding="utf-8", errors="ignore"))
        idx = eff_clean.find("const MODULES")
        if idx != -1:
            tbl = eff_clean[idx : eff_clean.find("];", idx)]
            for m in re.finditer(
                r'(fx|model)\((0x[0-9a-f]+|&crate::[\w:]+),\s*"([^"]+)",\s*[^\n]*?(Read|Unread|\|s\|)',
                tbl,
            ):
                if m.group(4) != "Unread":
                    fx_name = m.group(3)
                    words = [w for w in re.findall(r"[a-z0-9]+", fx_name.lower()) if w != "legacy"]
                    eff_ir_ok.add("reverb2" if fx_name == "Reverb" else "_".join(words))

    # Kontakt callbacks wired in plan/src/script.rs
    plan_script_path = repo_root / "crates/engine/plan/src/script.rs"
    plan_cbs: set[str] = set()
    if plan_script_path.is_file():
        ps = rust_scan.strip_rust_comments(plan_script_path.read_text(encoding="utf-8", errors="ignore"))
        if "pub struct Callbacks" in ps:
            plan_cbs = set(re.findall(r"pub\s+(\w+)\s*:", ps[ps.index("pub struct Callbacks") :].split("\n}", 1)[0]))

    # Kontakt UI control pars & event pars handled in real non-comment Rust code
    ui_text = "\n".join(
        rust_scan.strip_rust_comments(p.read_text(encoding="utf-8", errors="ignore"))
        for d in (
            "crates/app/face/src",
            "crates/app/ui/src",
            "crates/engine/script-ui/src",
            "crates/engine/engine/src",
            "crates/app/host/src",
        )
        if (repo_root / d).is_dir()
        for p in sorted((repo_root / d).rglob("*.rs"))
    )
    handled_ctrl_pars = set(re.findall(r'"\$((?:CONTROL_PAR|UI_WF_PROP|UI_WAVEFORM|NI_MOUSE)[A-Z0-9_]*)"', ui_text))
    for c_const, c_par in (
        ("control::KEY", "CONTROL_PAR_KEY"),
        ("control::WAVETABLE", "CONTROL_PAR_WAVETABLE"),
    ):
        if c_const in ui_text:
            handled_ctrl_pars.add(c_par)

    ev_src = "\n".join(
        rust_scan.strip_rust_comments((repo_root / rel).read_text(encoding="utf-8", errors="ignore"))
        for rel in (
            "crates/engine/engine/src/script.rs",
            "crates/engine/engine/src/midi_in.rs",
            "crates/engine/engine/src/midi_object.rs",
        )
        if (repo_root / rel).is_file()
    )
    event_const_map = {
        "VOLUME": ("EVENT_PAR_VOLUME", "EVENT_PAR_VOL"),
        "PAN": ("EVENT_PAR_PAN",),
        "TUNE": ("EVENT_PAR_TUNE",),
        "NOTE": ("EVENT_PAR_NOTE",),
        "SOURCE": ("EVENT_PAR_SOURCE",),
        "VELOCITY": ("EVENT_PAR_VELOCITY",),
        "REL_VELOCITY": ("EVENT_PAR_REL_VELOCITY",),
        "ALLOW_GROUP": ("EVENT_PAR_ALLOW_GROUP",),
        "MOD_VALUE": ("EVENT_PAR_MOD_VALUE_ID",),
        "MOD_VALUE_EX": ("EVENT_PAR_MOD_VALUE_EX_ID",),
        "CUSTOM": ("EVENT_PAR_CUSTOM",),
        "CUSTOM_LAST": ("EVENT_PAR_0", "EVENT_PAR_1", "EVENT_PAR_2", "EVENT_PAR_3", "EVENT_PAR_#"),
        "ZONE_SLOT": ("EVENT_PAR_ZONE_SLOT",),
        "PLAY_POS": ("EVENT_PAR_PLAY_POS",),
        "ZONE_ID": ("EVENT_PAR_ZONE_ID",),
        "MIDI_CHANNEL": ("EVENT_PAR_MIDI_CHANNEL", "EVENT_PAR_MIDI_CHANNNEL"),
        "MIDI_COMMAND": ("EVENT_PAR_MIDI_COMMAND",),
        "MIDI_BYTE_1": ("EVENT_PAR_MIDI_BYTE_1",),
        "MIDI_BYTE_2": ("EVENT_PAR_MIDI_BYTE_2", "EVENT_PAR_MIDI_BYTE_#"),
        "POS": ("EVENT_PAR_POS",),
        "TRACK_NR": ("EVENT_PAR_TRACK_NR",),
        "NOTE_LENGTH": ("EVENT_PAR_NOTE_LENGTH",),
        "ID": ("EVENT_PAR_ID",),
        "START_OFFSET": ("EVENT_PAR_START_OFFSET",),
        "OUTPUT_INDEX": ("EVENT_PAR_OUTPUT_INDEX",),
        "OUTPUT_TYPE": ("EVENT_PAR_OUTPUT_TYPE",),
        "MPE_PITCH": ("EVENT_PAR_MPE_PITCH",),
        "MPE_PRESSURE": ("EVENT_PAR_MPE_PRESSURE",),
        "MPE_SLIDE": ("EVENT_PAR_MPE_SLIDE",),
    }
    handled_ev_pars: set[str] = set()
    for c in re.findall(r"\bevent::([A-Z0-9_]+)\b", ev_src):
        handled_ev_pars.update(event_const_map.get(c, ()))

    # UVI schema audit + prelude/widgets + uvi format code (comment-stripped!)
    uvi_el_map = {e["name"]: set(e["attrs"]) for e in u_abi.get("xml_elements", [])}
    uvi_audit = rust_scan.audit_uvi_against_abi(repo_root, uvi_el_map)

    k_disq = _detect_kontakt_disqualifiers(repo_root)
    u_disq = _detect_uvi_disqualifiers(repo_root, u_abi, uvi_audit)

    prelude_clean = ""
    widgets_clean = ""
    for rel in ("crates/script/lua/src/prelude.lua", "crates/script/lua/src/widgets.lua"):
        p = repo_root / rel
        if p.is_file():
            cleaned = rust_scan.strip_lua_comments(p.read_text(encoding="utf-8", errors="ignore"))
            if "prelude" in rel:
                prelude_clean = cleaned
            else:
                widgets_clean = cleaned
    lua_clean = prelude_clean + "\n" + widgets_clean
    lua_fns_defined = rust_scan.parse_lua_functions(lua_clean)

    uvi_fmt_non_ignored_chunks: list[str] = []
    uvi_mod_attrs: dict[str, set[str]] = {}
    for p in sorted((repo_root / "crates/format/uvi/src").rglob("*.rs")):
        if p.name in ("tests.rs", "ignored.rs"):
            continue
        raw_txt = p.read_text(encoding="utf-8", errors="ignore")
        uvi_fmt_non_ignored_chunks.append(rust_scan.strip_rust_comments(raw_txt))
        for mod in rust_scan.parse_uvi_modules_rs(raw_txt, p.relative_to(repo_root).as_posix()):
            uvi_mod_attrs.setdefault(mod.tag, set()).update(mod.attrs)
    uvi_fmt_clean = "\n".join(uvi_fmt_non_ignored_chunks)
    uvi_elements_tsv = {
        r["name"]: r.get("coverage", "")
        for r in _read_tsv(repo_root / "docs/parity/snapshots/uvi-elements.tsv")
        if r.get("kind") == "element"
    }

    # Pre-index `(Tag, Attr)` pairs exercised in real-Engine UVI XML tests (`<Tag ... Attr=...>`).
    uvi_xml_tested_pairs: dict[tuple[str, str], dict[str, str]] = {}
    xml_tag_re = re.compile(r"<([A-Z][A-Za-z0-9_]*)\b([^>]*)>")
    xml_attr_re = re.compile(r"\b([A-Za-z][A-Za-z0-9_]*)\s*=")
    for t in uvi_xml_tests:
        receipt = {
            "test_id": f"{t.file}::{t.fn_name}",
            "source_sha256": test_hashes.get(t.file, ""),
        }
        for tm in xml_tag_re.finditer(t.body):
            tg, attrs_str = tm.group(1), tm.group(2)
            for am in xml_attr_re.finditer(attrs_str):
                uvi_xml_tested_pairs.setdefault((tg, am.group(1)), receipt)

    # Corpus cleanliness for L4 (currently 0/11 Kontakt and 0/660 UVI unless corpus-census proves 100%)
    corpus_clean_fmt: dict[str, bool] = {fmt: False for fmt in _discover_sampler_formats(repo_root)}
    for r in _read_tsv(repo_root / "docs/parity/snapshots/corpus-census.tsv"):
        if r.get("check") == "clean":
            fmt = r.get("format", "").lower()
            if fmt in corpus_clean_fmt:
                tot = int(r.get("instruments", 0))
                ok = int(r.get("pass", 0))
                corpus_clean_fmt[fmt] = tot > 0 and ok == tot

    entries: list[dict[str, Any]] = []

    def add_entry(
        sym_id: str,
        fmt: str,
        category: str,
        name: str,
        wired: bool,
        l2_receipt: dict[str, str] | None,
        disqualifier: str = "",
        corpus_key: str = "",
        corpus_sym: str = "",
    ) -> None:
        if disqualifier:
            tier = "L0"
            l2_final = None
        elif not wired:
            tier = "L0"
            l2_final = None
        else:
            tier = "L1"
            l2_final = l2_receipt
            if l2_final:
                tier = "L2"

        l3_final = l3_receipts.get(sym_id) or l3_receipts.get(name)
        if tier in ("L1", "L2") and l3_final and not disqualifier:
            tier = "L3"
            if corpus_clean_fmt.get(fmt, False):
                tier = "L4"

        usage = corpus_usage.get(corpus_key, {}).get(corpus_sym or name, {"libraries": 0, "patches": 0, "calls": 0})
        entries.append(
            {
                "id": sym_id,
                "format": fmt,
                "category": category,
                "name": name,
                "tier": tier,
                "disqualifier": disqualifier,
                "l2_receipt": l2_final,
                "l3_receipt": l3_final if tier in ("L3", "L4") else None,
                "corpus": usage,
            }
        )

    # ---------------- KONTAKT ----------------
    # 1. KSP Commands (267)
    # Parameterless KSP statements/keywords are written without `(...)` in valid KSP.
    zero_arg_ksp_cmds = frozenset(
        {
            "continue",
            "exit",
            "ignore_controller",
            "ignore_midi",
            "make_perfview",
            "reset_ksp_timer",
        }
    )
    for item in k_abi["commands"]:
        name = item["name"]
        sid = f"kontakt.ksp.cmd.{name}"
        st = ksp_status.get(("fn", name.lower()), "missing")
        wired = item["in_builtins"] and st in ("wired", "proved", "vm", "answered")
        disq = k_disq.get(sid, "")
        if not disq and st in ("held_noop", "stub_noop"):
            disq = f"ksp_status reports {st}"
        l2 = None
        if wired and not disq:
            if name.lower() in zero_arg_ksp_cmds:
                rx = re.compile(rf"(?:^|[\s;]){re.escape(name)}(?:\s*\(\s*\))?(?:$|[\s;])", re.I | re.M)
            else:
                rx = re.compile(rf"\b{re.escape(name)}\s*\(", re.I)
            l2 = _find_matching_test(ksp_tests, test_hashes, rx)
            if not l2:
                for prel, ptxt, psha in measured_probes:
                    if rx.search(ptxt):
                        l2 = {"test_id": f"crates/app/host/tests/oracle_probes.rs::{prel}", "source_sha256": psha}
                        break
        add_entry(sid, "kontakt", "ksp.commands", name, wired, l2, disq, "kontakt.commands", name.lower())

    # 2. KSP Vars (72)
    for item in k_abi["vars"]:
        name = item["name"]
        bare = item["bare"]
        sid = f"kontakt.ksp.var.{bare}"
        st = ksp_status.get(("fn", name.lower()), "missing")
        wired = item["in_builtins"] and st in ("wired", "proved", "vm", "answered")
        disq = k_disq.get(sid, "")
        if not disq and st in ("held_noop", "stub_noop"):
            disq = f"ksp_status reports {st}"
        l2 = None
        if wired and not disq:
            rx = re.compile(rf"[$%~@!]{re.escape(bare)}\b", re.I)
            l2 = _find_matching_test(ksp_tests, test_hashes, rx)
            if not l2:
                for prel, ptxt, psha in measured_probes:
                    if rx.search(ptxt):
                        l2 = {"test_id": f"crates/app/host/tests/oracle_probes.rs::{prel}", "source_sha256": psha}
                        break
        add_entry(sid, "kontakt", "ksp.vars", name, wired, l2, disq, "kontakt.vars", name.upper())

    # 3. KSP Callbacks (16)
    for item in k_abi["callbacks"]:
        cb = item["name"]
        sid = f"kontakt.ksp.cb.{cb}"
        cb_st = ksp_status.get(("cb", cb.replace("_", "").lower()), "missing")
        disq = ""
        if cb in plan_cbs and cb_st not in ("wired", "proved", "vm", "answered"):
            disq = f"ksp_status reports callback {cb_st}"
        wired = (cb in plan_cbs) and (cb_st in ("wired", "proved", "vm", "answered"))
        l2 = None
        if wired:
            rx = re.compile(rf"\bon\s+{re.escape(cb)}\b", re.I)
            l2 = _find_matching_test(ksp_tests, test_hashes, rx)
        add_entry(sid, "kontakt", "ksp.callbacks", f"on {cb}", wired, l2, disq, "kontakt.callbacks", cb)

    # 4. Concrete $ENGINE_PAR_* (708)
    for item in k_abi["engine_pars"]:
        bare = item["bare"]
        name = item["name"]
        sid = f"kontakt.par.{bare}"
        st = ksp_status.get(("par", bare), "missing")
        wired = st in ("wired", "proved", "carried")
        disq = "ParRole::HeldOnly (Opaque/GroupHeld readback-only no-op)" if st in ("held", "held_noop") else ""
        l2 = None
        if wired and not disq:
            rx = re.compile(rf"\${re.escape(bare)}\b", re.I)
            l2 = _find_matching_test(ksp_tests, test_hashes, rx)
            if not l2:
                for prel, ptxt, psha in measured_probes:
                    if rx.search(ptxt):
                        l2 = {"test_id": f"crates/app/host/tests/oracle_probes.rs::{prel}", "source_sha256": psha}
                        break
        add_entry(sid, "kontakt", "ksp.engine_pars", name, wired, l2, disq, "kontakt.engine_pars", name)

    # 5. $EVENT_PAR_* (34)
    # Template family entries (`EVENT_PAR_#`, `EVENT_PAR_MIDI_BYTE_#`) are only L2
    # when EVERY concrete family member is proved in real-Engine KSP tests.
    event_par_families: dict[str, tuple[str, ...]] = {
        "EVENT_PAR_#": ("EVENT_PAR_0", "EVENT_PAR_1", "EVENT_PAR_2", "EVENT_PAR_3"),
        "EVENT_PAR_MIDI_BYTE_#": ("EVENT_PAR_MIDI_BYTE_1", "EVENT_PAR_MIDI_BYTE_2"),
    }
    for item in k_abi["event_pars"]:
        bare = item["bare"]
        name = item["name"]
        sid = f"kontakt.evpar.{bare}"
        wired = bare in handled_ev_pars
        l2 = None
        if wired:
            if bare in event_par_families:
                member_receipts = [
                    _find_matching_test(ksp_tests, test_hashes, re.compile(rf"\${re.escape(m)}\b", re.I))
                    for m in event_par_families[bare]
                ]
                if all(member_receipts):
                    l2 = member_receipts[0]
            else:
                rx = re.compile(rf"\${re.escape(bare)}\b", re.I)
                l2 = _find_matching_test(ksp_tests, test_hashes, rx)
        add_entry(sid, "kontakt", "ksp.event_pars", name, wired, l2, "", "kontakt.event_pars", name)

    # 6. $CONTROL_PAR_* (94)
    # Dead-stored/no-op controls are disqualified from L2 even if readback-only
    # `control_pars_*.kspp` probes match them.
    for item in k_abi["control_pars"]:
        bare = item["bare"]
        name = item["name"]
        sid = f"kontakt.ctrlpar.{bare}"
        disq = k_disq.get(sid, "")
        wired = (bare in handled_ctrl_pars) and not disq
        l2 = None
        if wired and not disq:
            rx = re.compile(rf"\${re.escape(bare)}\b", re.I)
            for prel, ptxt, psha in measured_probes:
                if rx.search(ptxt):
                    if _is_readback_only_control_probe(prel) and disq:
                        continue
                    l2 = {"test_id": f"crates/app/host/tests/oracle_probes.rs::{prel}", "source_sha256": psha}
                    break
            if not l2:
                l2 = _find_matching_test(ksp_tests, test_hashes, rx)
        add_entry(sid, "kontakt", "ksp.control_pars", name, wired, l2, disq, "kontakt.control_pars", name)

    # 7. $ZONE_PAR_* (19)
    for item in k_abi["zone_pars"]:
        bare = item["bare"]
        name = item["name"]
        sid = f"kontakt.zonepar.{bare}"
        st = ksp_status.get(("zpar", bare), ksp_status.get(("par", bare), "missing"))
        wired = st in ("wired", "proved", "carried")
        l2 = None
        if wired:
            rx = re.compile(rf"\${re.escape(bare)}\b", re.I)
            l2 = _find_matching_test(ksp_tests, test_hashes, rx)
        add_entry(sid, "kontakt", "ksp.zone_pars", name, wired, l2, "", "kontakt.zone_pars", name)

    # 8. $LOOP_PAR_* (6)
    zc_clean = (
        rust_scan.strip_rust_comments((repo_root / "crates/engine/engine/src/zone_commands.rs").read_text(encoding="utf-8", errors="ignore"))
        if (repo_root / "crates/engine/engine/src/zone_commands.rs").is_file()
        else ""
    )
    for item in k_abi["loop_pars"]:
        bare = item["bare"]
        name = item["name"]
        sid = f"kontakt.looppar.{bare}"
        wired = ("GetLoopPar" in zc_clean and "SetLoopPar" in zc_clean)
        l2 = None
        if wired:
            rx = re.compile(rf"\${re.escape(bare)}\b", re.I)
            l2 = _find_matching_test(ksp_tests, test_hashes, rx)
        add_entry(sid, "kontakt", "ksp.loop_pars", name, wired, l2, "", "kontakt.loop_pars", name)

    # 9. UI Controls (16)
    declare_path = repo_root / "crates/script/ksp/src/compile/declare.rs"
    declare_clean = (
        rust_scan.strip_rust_comments(declare_path.read_text(encoding="utf-8", errors="ignore"))
        if declare_path.is_file()
        else ""
    )
    for item in k_abi["ui_controls"]:
        name = item["name"]
        sid = f"kontakt.ui.{name}"
        wired = (f'"{name}"' in declare_clean) or (name in ui_text)
        l2 = None
        if wired:
            rx = re.compile(rf"\bdeclare\s+{re.escape(name)}\b", re.I)
            for prel, ptxt, psha in measured_probes:
                if rx.search(ptxt):
                    l2 = {"test_id": f"crates/app/host/tests/oracle_probes.rs::{prel}", "source_sha256": psha}
                    break
            if not l2:
                l2 = _find_matching_test(ksp_tests, test_hashes, rx)
        add_entry(sid, "kontakt", "ksp.ui_controls", name, wired, l2)

    # 10. Modulation Targets (168) — NeedsIr and Sidechain are STRICTLY L0!
    for item in k_abi["mod_targets"]:
        param = item["param"]
        sid = f"kontakt.mod.{param}"
        if item.get("unregistered"):
            add_entry(sid, "kontakt", "dsp.mod_targets", param, False, None, "UNREGISTERED in Kontakt")
            continue
        impl = mod_impls.get(param)
        if not impl:
            add_entry(sid, "kontakt", "dsp.mod_targets", param, False, None, "not in modulation.rs TARGETS")
            continue
        if not impl.wired:
            add_entry(
                sid,
                "kontakt",
                "dsp.mod_targets",
                param,
                False,
                None,
                f"unwired TargetKind::{impl.kind} ({impl.detail or 'slot_route returns None'})",
            )
            continue
        # Wired modulation target -> check real Engine tests
        rx = re.compile(rf'"{re.escape(param)}"')
        l2 = _find_matching_test(real_tests, test_hashes, rx)
        add_entry(sid, "kontakt", "dsp.mod_targets", param, True, l2)

    # 11. Kontakt FX & Modulator Modules (78)
    for item in k_abi["fx_modules"]:
        slug = item["slug"]
        name = item["name"]
        sid = f"kontakt.dsp.{slug}"
        disq = k_disq.get(sid, "")
        wired = ((slug in eff_ir_ok) if item["kind"] == "fx" else True) and not disq
        l2 = None
        if wired and slug in dsp_oracle:
            hit = dsp_oracle[slug]
            tpath = hit["test_name"].split("::", 1)[0]
            l2 = {"test_id": hit["test_name"], "source_sha256": _sha256_file(repo_root / tpath)}
        add_entry(sid, "kontakt", "dsp.fx_modules", name, wired, l2, disq)

    # 12. Kontakt Host / Multi / Bank / Automation / MIDI-Learn / Snapshot / Resource / Format rows
    for h_sid, h_name, h_wired, h_l2, h_disq in _evaluate_kontakt_host_rows(repo_root):
        add_entry(h_sid, "kontakt", "host.runtime", h_name, h_wired, h_l2, h_disq)

    # ---------------- UVI ----------------
    # 1. UVI Lua Callbacks (14)
    for item in u_abi["lua_callbacks"]:
        name = item["name"]
        sid = f"uvi.lua.cb.{name}"
        disq = u_disq.get(sid, "")
        wired = (name in prelude_clean) and not disq
        l2 = None
        if wired:
            rx = re.compile(rf"\bfunction\s+{re.escape(name)}\b")
            l2 = _find_matching_test(uvi_lua_tests, test_hashes, rx)
        add_entry(sid, "uvi", "lua.callbacks", name, wired, l2, disq, "uvi.lua_callbacks", name)

    # 2. UVI Lua Globals (71)
    for item in u_abi["lua_globals"]:
        name = item["name"]
        sid = f"uvi.lua.fn.{name}"
        disq = u_disq.get(sid, "")
        defined = (name in lua_fns_defined) or bool(re.search(rf"\b{re.escape(name)}\s*=", lua_clean))
        wired = defined and not disq
        l2 = None
        if wired:
            rx = re.compile(rf"\b{re.escape(name)}\s*(?:\(|\{{)")
            l2 = _find_matching_test(uvi_lua_tests, test_hashes, rx)
        add_entry(sid, "uvi", "lua.globals", name, wired, l2, disq, "uvi.lua_globals", name)

    # 3. UVI Lua Class Members (200) — strictly owner-qualified L1 wiring & L2 receiver proofs
    uvi_lua_test_owners = [(t, _infer_uvi_lua_var_owners(t.body)) for t in uvi_lua_tests]
    for cls in u_abi["lua_classes"]:
        owner = cls["name"]
        for mem in cls["members"]:
            full = f"{owner}.{mem}"
            sid = f"uvi.lua.class.{full}"
            defined = _is_uvi_class_member_wired(owner, mem, prelude_clean, widgets_clean, lua_fns_defined)
            l2 = None
            if defined:
                for t, vowners in uvi_lua_test_owners:
                    if _test_proves_uvi_class_member(t.body, vowners, owner, mem):
                        l2 = {
                            "test_id": f"{t.file}::{t.fn_name}",
                            "source_sha256": test_hashes.get(t.file, ""),
                        }
                        break
            add_entry(sid, "uvi", "lua.classes", full, defined, l2, "", "uvi.lua_members", full)

    # 4. UVI Official XML Elements (182)
    # Refuse `ignored/unsupported` in `uvi-elements.tsv` as fully wired L1/L2.
    for item in u_abi["xml_elements"]:
        name = item["name"]
        sid = f"uvi.xml.elem.{name}"
        disq = u_disq.get(sid, "")
        cov = uvi_elements_tsv.get(name, "")
        has_ignored = "ignored/unsupported" in cov
        if has_ignored and not disq:
            disq = f"uvi-elements.tsv coverage={cov!r} (contains ignored/unsupported parameters)"
        in_code = (f'"{name}"' in uvi_fmt_clean) or (f"<{name}" in uvi_fmt_clean)
        wired = in_code and any(w in cov for w in ("mapped", "runtime-consumed")) and not has_ignored and not disq
        l2 = None
        if wired:
            xml_rx = re.compile(rf"<{re.escape(name)}\b")
            l2 = _find_matching_test(uvi_xml_tests, test_hashes, xml_rx)
            if not l2:
                lua_rx = re.compile(rf'(?:insertEffect|addEffect|createEffect)\s*\(\s*"{re.escape(name)}"')
                l2 = _find_matching_test(uvi_lua_tests, test_hashes, lua_rx)
        add_entry(sid, "uvi", "xml.elements", name, wired, l2, disq, "uvi.xml_elements", name)

    # 5. UVI Official XML Parameters (3,065 from uvi_abi.toml / uvi-reference.tsv)
    # Stops hiding missing UVI XML attributes behind the 467-symbol subset.
    for item in u_abi["xml_elements"]:
        tag = item["name"]
        el_disq = u_disq.get(f"uvi.xml.elem.{tag}", "")
        tag_in_code = (f'"{tag}"' in uvi_fmt_clean) or (f"<{tag}" in uvi_fmt_clean)
        for attr in item["attrs"]:
            sid = f"uvi.xml.param.{tag}.{attr}"
            if tag in uvi_mod_attrs:
                wired = (not el_disq) and ((attr in uvi_mod_attrs[tag]) or (attr == "Bypass"))
            else:
                wired = (not el_disq) and tag_in_code and (f'"{attr}"' in uvi_fmt_clean)
            l2 = uvi_xml_tested_pairs.get((tag, attr)) if wired else None
            add_entry(sid, "uvi", "xml.params", f"{tag}.{attr}", wired, l2, el_disq)

    # 6. UVI DSP Output-vs-Oracle (182 official elements — 0/182 audio oracles exist in repo)
    for item in u_abi["xml_elements"]:
        tag = item["name"]
        sid = f"uvi.dsp.{tag}.measured"
        has_l3 = sid in l3_receipts
        disq = "" if has_l3 else "no UVI Workstation 4.0.9 DSP audio oracle in repo"
        add_entry(sid, "uvi", "dsp.oracle", f"{tag}: output vs oracle", has_l3, None, disq)

    # ---------------- DYNAMIC MULTI-FORMAT EVALUATION ----------------
    all_formats = _discover_sampler_formats(repo_root)
    for fmt in all_formats:
        if fmt in ("kontakt", "uvi"):
            continue
        for f_sid, f_cat, f_name, f_wired, f_l2, f_disq in _evaluate_secondary_format_rows(
            repo_root, fmt, real_tests, test_hashes
        ):
            add_entry(f_sid, fmt, f_cat, f_name, f_wired, f_l2, f_disq, f"{fmt}.format", f_name)

    # Summaries
    def summarize(subset: list[dict[str, Any]]) -> dict[str, Any]:
        c = collections.Counter(e["tier"] for e in subset)
        total = len(subset)
        return {
            "total": total,
            **{t: c[t] for t in TIERS},
            "pct_L1_plus": round(100.0 * sum(c[t] for t in TIERS[1:]) / total, 1) if total else 0.0,
            "pct_L2_plus": round(100.0 * sum(c[t] for t in TIERS[2:]) / total, 1) if total else 0.0,
            "pct_L3_plus": round(100.0 * sum(c[t] for t in TIERS[3:]) / total, 1) if total else 0.0,
            "pct_L4": round(100.0 * c["L4"] / total, 1) if total else 0.0,
        }

    active_formats = [fmt for fmt in all_formats if any(e["format"] == fmt for e in entries)]
    for fmt in sorted({e["format"] for e in entries}):
        if fmt not in active_formats:
            active_formats.append(fmt)

    by_format = {
        fmt: summarize([e for e in entries if e["format"] == fmt]) for fmt in active_formats
    }
    by_category: dict[str, dict[str, Any]] = {}
    for fmt in active_formats:
        cats = sorted({e["category"] for e in entries if e["format"] == fmt})
        for cat in cats:
            by_category[f"{fmt}.{cat}"] = summarize(
                [e for e in entries if e["format"] == fmt and e["category"] == cat]
            )

    return {
        "schema_version": 1,
        "commit_sha": _git_head_sha(repo_root),
        "summary": {
            "overall": summarize(entries),
            "by_format": by_format,
            "by_category": by_category,
        },
        "uvi_schema_audit": {
            "fabricated_tags": uvi_audit.fabricated_tags,
            "fabricated_attrs": uvi_audit.fabricated_attrs,
            "laundered_modules": uvi_audit.laundered_modules,
        },
        "entries": entries,
    }


def _find_rust_unit_test_receipt(
    repo_root: pathlib.Path,
    rel_paths: tuple[str, ...],
    fn_pattern: str,
) -> dict[str, str] | None:
    """Find a non-ignored Rust `#[test]` matching `fn_pattern` in `rel_paths`."""
    rx = re.compile(fn_pattern)
    for rel in rel_paths:
        p = repo_root / rel
        if not p.is_file():
            continue
        src = p.read_text(encoding="utf-8", errors="ignore")
        for fn in rust_scan.extract_rust_test_functions(src, rel):
            if rx.search(fn.fn_name):
                return {"test_id": f"{rel}::{fn.fn_name}", "source_sha256": _sha256_file(p)}
    return None


def _evaluate_kontakt_host_rows(
    repo_root: pathlib.Path,
) -> list[tuple[str, str, bool, dict[str, str] | None, str]]:
    """Evaluate Host / Multi / Bank / Automation / MIDI-Learn / Snapshot / Resource / Format parity rows."""
    def _has(rel: str, needle: str) -> bool:
        p = repo_root / rel
        return p.is_file() and needle in rust_scan.strip_rust_comments(p.read_text(encoding="utf-8", errors="ignore"))

    rows: list[tuple[str, str, bool, dict[str, str] | None, str]] = []

    # 1. .nkb Bank Program Change Switching
    nkb_wired = _has("crates/app/host/src/rack.rs", "select_bank_program") and _has(
        "crates/app/host/src/rack/audio.rs", "midi_program_change"
    )
    nkb_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/app/host/tests/rack_routing_and_audio.rs", "crates/app/host/src/rack.rs"),
            r"bank_program_change|nkb_bank",
        )
        if nkb_wired
        else None
    )
    rows.append(("kontakt.host.nkb_bank_switching", ".nkb Bank Program Change Switching", nkb_wired, nkb_l2, ""))

    # 2. .nkm Multi 64-Part Cap + Aux/Output Strips + MIDI Ports A-D
    nkm_wired = (
        _has("crates/model/protocol/src/lib.rs", "MAX_PARTS: usize = 64")
        and _has("crates/app/host/src/rack.rs", "apply_multi_metadata")
        and _has("crates/app/host/src/rack/audio.rs", "listens_mapped")
    )
    nkm_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/app/host/tests/rack_routing_and_audio.rs", "crates/app/host/src/rack.rs"),
            r"multi_64_parts|nkm_port_and_aux",
        )
        if nkm_wired
        else None
    )
    rows.append(("kontakt.host.nkm_multi_64_parts", ".nkm Multi 64-Part Cap, Aux Strips & MIDI Ports", nkm_wired, nkm_l2, ""))

    # 3. Host Automation Pool (>= 512) + ui_xy + exclude latching ui_button
    auto_wired = (
        _has("crates/app/host/src/rack/macros.rs", "MACROS: usize = 512")
        and _has("plugin/src/macros.rs", "Kind::Xy")
        and _has("plugin/src/macros.rs", "Kind::Button { .. } => None")
    )
    auto_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("plugin/src/macros.rs", "plugin/src/tests.rs"),
            r"xy_axes_and_excludes_latching_button|automation_ids_take_their_slots",
        )
        if auto_wired
        else None
    )
    rows.append(("kontakt.host.automation_slots", "Host Automation Pool (>=512), ui_xy & ui_button Guard", auto_wired, auto_l2, ""))

    # 4. MIDI CC Learn (Arm -> Bind -> Drive -> Save/Restore -> Unlearn)
    cc_wired = (
        _has("crates/app/host/src/rack.rs", "arm_cc_learn")
        and _has("crates/app/host/src/rack/audio.rs", "handle_midi_cc")
        and _has("crates/app/host/src/state.rs", "cc_bindings")
    )
    cc_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/app/host/tests/rack_state_and_presets.rs", "crates/app/host/src/rack.rs"),
            r"midi_cc_learn",
        )
        if cc_wired
        else None
    )
    rows.append(("kontakt.host.midi_cc_learn", "MIDI CC Learn (Arm, Bind, Drive, Save/Restore, Unlearn)", cc_wired, cc_l2, ""))

    # 5. .nksn Snapshots & Persistence (recall + save verified on real Engine)
    snap_wired = _has("crates/format/kontakt/src/snapshot.rs", "pub fn save") and _has(
        "crates/engine/engine/src/recall.rs", "Recall"
    )
    snap_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/app/host/tests/parity_l2_proofs.rs",),
            r"nksn_snapshot_save_load_and_audio_recall",
        )
        if snap_wired
        else None
    )
    rows.append(("kontakt.host.nksn_snapshots", ".nksn Snapshots & Persistence Recall", snap_wired, snap_l2, ""))

    # 6. Resource Containers (Loose Resources/ precedence + Documents/Factory fallback)
    res_wired = _has("crates/format/kontakt/src/resources.rs", "kontakt_fallback_dirs") and _has(
        "crates/format/kontakt/src/resources.rs", "loose_sources"
    )
    res_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/format/kontakt/src/resources.rs",),
            r"documents_fallback|loose_resources_precedence|fallback",
        )
        if res_wired
        else None
    )
    rows.append(("kontakt.host.resource_containers", "Resource Containers (Loose Precedence & Documents Fallback)", res_wired, res_l2, ""))

    # 7. Legacy Kontakt 1-4.1 XML .nki Loading
    xml_wired = _has("crates/format/kontakt/src/container.rs", "opened_or_xml") and _has(
        "crates/format/kontakt/src/lib.rs", "translate_xml_preset"
    )
    xml_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/format/kontakt/src/lib.rs", "crates/format/kontakt/src/container.rs"),
            r"legacy_xml_nki",
        )
        if xml_wired
        else None
    )
    rows.append(("kontakt.host.legacy_xml_nki", "Kontakt 1-4.1 Legacy XML .nki Loader", xml_wired, xml_l2, ""))

    # 8. Kontakt 8 "Kon8" Container Header
    kon8_wired = _has("vendor/ni-file/src/kontakt/schemas/preset.rs", '"Kon8"')
    kon8_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("vendor/ni-file/src/kontakt/schemas/preset.rs",),
            r"nis_readers_known_instrument_schemas",
        )
        if kon8_wired
        else None
    )
    rows.append(("kontakt.host.kon8_header", 'Kontakt 8 "Kon8" Container Schema', kon8_wired, kon8_l2, ""))

    # 9. BMP Artwork Decoder
    bmp_wired = _has("crates/app/ui-pictures/src/lib.rs", "fn bmp(")
    bmp_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/app/ui-pictures/src/lib.rs",),
            r"bmp",
        )
        if bmp_wired
        else None
    )
    rows.append(("kontakt.host.bmp_pictures", "BMP Artwork Decoder (Legacy Skins)", bmp_wired, bmp_l2, ""))

    # 10. ui_label MIDI Drag-Out Export
    dnd_wired = (
        _has("crates/app/face/src/widget.rs", "CONTROL_PAR_DND_BEHAVIOUR")
        and _has("crates/app/host/src/rack.rs", "request_midi_export")
        and _has("plugin/src/editor.rs", "ui.drag_files")
    )
    dnd_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/app/host/tests/rack_state_and_presets.rs", "crates/app/face/src/lib.rs"),
            r"midi_drag_out|midi_export",
        )
        if dnd_wired
        else None
    )
    rows.append(("kontakt.host.midi_drag_export", "ui_label MIDI Drag-Out Export", dnd_wired, dnd_l2, ""))

    # 11. Kontakt 8 NKS2 Navigation Runtime
    nks_wired = (
        _has("crates/engine/behaviour/src/nks_nav.rs", "struct NksNavState")
        and _has("crates/app/face/src/nks.rs", "struct NksNavSnapshot")
        and _has("crates/engine/engine/src/runtime.rs", "SetNksNavPar")
    )
    nks_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/app/host/tests/formats.rs",),
            r"nks2_nav_ksp_and_control_par_live_mapping",
        )
        if nks_wired
        else None
    )
    rows.append(("kontakt.host.nks2_nav", "Kontakt 8 NKS2 Navigation", nks_wired, nks_l2, ""))

    # 12. Kontakt 8 Komplete UI (.kscript) Runtime
    kui_wired = (
        _has("crates/app/face/src/komplete_ui.rs", "parse_kscript")
        and _has("crates/app/host/src/komplete_ui.rs", "struct KompleteUiSession")
    )
    kui_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/app/host/tests/formats.rs",),
            r"komplete_ui_kscript_and_native_ui_live_session",
        )
        if kui_wired
        else None
    )
    rows.append(("kontakt.host.komplete_ui", "Kontakt 8 Komplete UI (.kscript)", kui_wired, kui_l2, ""))

    # 13. Kontakt 8 Tools & Leap (.nkl) Runtime
    k8t_wired = (
        _has("crates/engine/behaviour/src/k8_tools.rs", "struct ToolsChain")
        and _has("crates/app/host/src/k8_tools.rs", "fn load_nkl_bytes")
    )
    k8t_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/app/host/tests/formats.rs",),
            r"k8_midi_tools_chords_and_arp_render_richer_audio|k8_leap_nkl_kit_loads_and_renders_distinct_fx_audio",
        )
        if k8t_wired
        else None
    )
    rows.append(("kontakt.host.k8_tools_leap", "Kontakt 8 Tools & Leap (.nkl)", k8t_wired, k8t_l2, ""))

    # 14. Master Editor Microtuning / Scala (.scl / .kbm)
    scl_wired = (
        _has("crates/engine/behaviour/src/microtuning.rs", "struct MicrotuningTable")
        and _has("crates/app/host/src/microtuning.rs", "fn load_scala_str")
    )
    scl_l2 = (
        _find_rust_unit_test_receipt(
            repo_root,
            ("crates/app/host/tests/formats.rs",),
            r"microtuning_scala_19tet_and_just_intonation_shift_audio_pitch",
        )
        if scl_wired
        else None
    )
    rows.append(("kontakt.host.microtuning_scala", "Master Editor Microtuning / Scala", scl_wired, scl_l2, ""))

    return rows


def render_ledger_markdown(ledger_data: dict[str, Any]) -> str:
    """Render human-readable `docs/parity/PARITY-LEDGER.md` from machine-attested ledger data."""
    sha = ledger_data.get("commit_sha", "unknown")
    summ = ledger_data["summary"]
    audit = ledger_data["uvi_schema_audit"]
    entries = ledger_data["entries"]

    overall = summ["overall"]
    k_tot = summ["by_format"].get("kontakt", {})
    u_tot = summ["by_format"].get("uvi", {})
    lines: list[str] = [
        "# KONTRA Machine-Attested `L0`–`L4` Proof Ledger",
        "",
        f"Generated automatically by `tools/parity-board.py --ledger` on commit `{sha}`.",
        "**Zero manual checkboxes. Zero comment matches. Zero `MockHost` / `Opaque` / `NeedsIr` / `report: nothing` / denominator-erasure theater.**",
        "",
        "## Executive Reality Check (`L2` Unit vs `L3` Binary Oracle vs `L4` Corpus-Clean)",
        "",
        f"- **`L3` Binary Differential Oracle (Kontakt 8.13 / UVI 4.0.9 audio & UI parity):** **`{overall['L3'] + overall['L4']} / {overall['total']} ({overall['pct_L3_plus']:.1f}%)`**",
        f"- **`L4` Commercial Corpus Clean (0 audible/script/parse drops):** **`{overall['L4']} / {overall['total']} ({overall['pct_L4']:.1f}%)`**",
        f"- **`L2` Unit / Real-Engine Behavioral Tests (NOT binary oracle parity):** **`{overall['L2'] + overall['L3'] + overall['L4']} / {overall['total']} ({overall['pct_L2_plus']:.1f}%)`** "
        f"(Kontakt `{k_tot.get('pct_L2_plus', 0.0):.1f}%` across `{k_tot.get('total', 0)}` symbols; UVI `{u_tot.get('pct_L2_plus', 0.0):.1f}%` across `{u_tot.get('total', 0)}` symbols including all `3,065` XML params and `182` DSP oracle slots)",
        "",
        "## Proof Tier Definitions",
        "",
        "| Tier | Meaning | Strict Machine Requirement |",
        "|---|---|---|",
        "| **`L0`** | Missing / Unwired / Disqualified | Unimplemented, `HeldOnly`/`Opaque`, `NeedsIr`/`Sidechain`, silent `=> ()` no-op, dead-store (`stub_noop`/`held_noop`), `ignored/unsupported` UVI coverage, silent `Gain(0.0)` stub, fabricated XML attr, missing UVI DSP oracle, or wrong Lua signature |",
        "| **`L1`** | Wired (Unproved) | Live VM + Engine/IR wiring passing all anti-theater disqualifiers (includes smoke/sanity-only DSP modules without Kontakt oracle measurements) |",
        "| **`L2`** | Real-Engine Unit Proof (**NOT** Binary Oracle) | Compiled KSP/Lua/XML executed in real `Engine`/`Rack` (never `MockHost`) or measured Kontakt DSP law test, linked to exact `file::test_fn` + SHA-256 |",
        "| **`L3`** | Signed Offline Differential Oracle | Passing `tools/oracle/receipts/*.json` comparing real Kontakt 8.13 / UVI Workstation 4.0.9 vs KONTRA |",
        "| **`L4`** | Commercial Corpus Clean | `L3` + `0` Broken/Audible/Unsupported diagnostics across every commercial corpus patch using the symbol |",
        "",
        "## Honest Baseline Scorecard",
        "",
        "| Scope | Total | `L0` Missing/Disq | `L1` Wired | `L2` Unit/Engine | `L3` Binary-Oracle | `L4` Corpus-Clean | `% L2+` (Unit) | `% L3+` (Oracle) | `% L4` (Corpus) |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]

    def fmt_row(label: str, s: dict[str, Any]) -> str:
        return (
            f"| {label} | {s['total']} | {s['L0']} | {s['L1']} | {s['L2']} | {s['L3']} | {s['L4']} | "
            f"{s['pct_L2_plus']:.1f}% | {s['pct_L3_plus']:.1f}% | {s['pct_L4']:.1f}% |"
        )

    for fmt, fmt_s in summ["by_format"].items():
        title = _FORMAT_TITLES.get(fmt, f"**{fmt.capitalize()} Total**")
        lines.append(fmt_row(title, fmt_s))
        for cat_key, cat_s in summ["by_category"].items():
            if cat_key.startswith(fmt + "."):
                lines.append(fmt_row(f"  `{cat_key}`", cat_s))
    lines.append(fmt_row("**Grand Total**", summ["overall"]))

    lines += [
        "",
        "## UVI 4.0.9 Binary Schema Audit (Automated Fabrication Detector)",
        "",
        f"- **Fabricated XML tags absent from `uvi_abi.toml`:** `{len(audit['fabricated_tags'])}` "
        + (
            "(" + ", ".join(f"`{x['tag']}`" for x in audit["fabricated_tags"]) + ")"
            if audit["fabricated_tags"]
            else "(none)"
        ),
        f"- **Fabricated XML attributes absent from `uvi_abi.toml`:** `{len(audit['fabricated_attrs'])}`",
        f"- **Diagnostic-laundered `report: nothing` FX modules:** `{len(audit['laundered_modules'])}`",
        "",
    ]

    if audit["fabricated_attrs"]:
        lines += [
            "<details><summary>All fabricated UVI XML attributes flagged against uvi_abi.toml</summary>",
            "",
            "| XML Tag | Fabricated Attr | File | Reason |",
            "|---|---|---|---|",
        ]
        for x in audit["fabricated_attrs"]:
            lines.append(f"| `{x['tag']}` | `{x['attr']}` | `{x['file']}` | {x['reason']} |")
        lines += ["", "</details>", ""]

    # High-priority commercial corpus gaps (L0 symbols used in commercial libraries!)
    corp_l0 = [e for e in entries if e["tier"] == "L0" and e["corpus"]["calls"] > 0]
    corp_l0.sort(key=lambda e: (-e["corpus"]["libraries"], -e["corpus"]["patches"], -e["corpus"]["calls"], e["id"]))
    if corp_l0:
        lines += [
            "## Top Commercial Corpus `L0` Gaps (Ranked by Real Library Usage)",
            "",
            "| Symbol ID | Format | Category | Libs | Patches | Calls | Disqualifier / Gap |",
            "|---|---|---|---:|---:|---:|---|",
        ]
        for e in corp_l0[:50]:
            c = e["corpus"]
            lines.append(
                f"| `{e['id']}` | {e['format']} | `{e['category']}` | {c['libraries']} | {c['patches']} | {c['calls']} | {e['disqualifier'] or 'missing/unwired'} |"
            )
        lines.append("")

    # Full per-category ledger tables
    lines += ["## Complete Symbol Ledger", ""]
    by_cat: dict[str, list[dict[str, Any]]] = collections.defaultdict(list)
    for e in entries:
        by_cat[f"{e['format']}.{e['category']}"].append(e)

    for cat_key in sorted(by_cat):
        cat_entries = by_cat[cat_key]
        cs = summ["by_category"][cat_key]
        lines += [
            f"<details><summary><b>{cat_key}</b> — {cs['total']} symbols (L0:{cs['L0']} · L1:{cs['L1']} · L2:{cs['L2']} · L3:{cs['L3']} · L4:{cs['L4']})</summary>",
            "",
            "| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |",
            "|---|---|---|---|---|",
        ]
        for e in cat_entries:
            c = e["corpus"]
            corp_str = f"{c['libraries']}/{c['patches']}/{c['calls']}" if c["calls"] else "—"
            if e["l3_receipt"]:
                proof = f"L3 `{e['l3_receipt']['receipt']}`"
            elif e["l2_receipt"]:
                proof = f"L2 `{e['l2_receipt']['test_id']}` (`{e['l2_receipt']['source_sha256'][:10]}`)"
            elif e["disqualifier"]:
                proof = f"DISQUALIFIED: {e['disqualifier']}"
            else:
                proof = "wired (no L2 receipt)" if e["tier"] == "L1" else "missing"
            lines.append(f"| `{e['tier']}` | `{e['id']}` | `{e['name']}` | {corp_str} | {proof} |")
        lines += ["", "</details>", ""]

    return "\n".join(lines) + "\n"


def write_ledger(
    repo_root: pathlib.Path = KONTRA_ROOT,
    receipts_dir: pathlib.Path | None = None,
    json_out: pathlib.Path | None = None,
    md_out: pathlib.Path | None = None,
) -> dict[str, Any]:
    data = compute_ledger(repo_root=repo_root, receipts_dir=receipts_dir)
    jpath = json_out or (repo_root / "docs/parity/proof-ledger.json")
    mpath = md_out or (repo_root / "docs/parity/PARITY-LEDGER.md")
    jpath.parent.mkdir(parents=True, exist_ok=True)
    mpath.parent.mkdir(parents=True, exist_ok=True)
    jpath.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    mpath.write_text(render_ledger_markdown(data), encoding="utf-8")
    return data


def check_ratchet(
    current: dict[str, Any],
    baseline: dict[str, Any],
    strict_uvi_schema: bool = False,
) -> list[str]:
    """Compare current ledger against baseline. Fails on ANY tier drop or fabricated UVI XML attr."""
    errors: list[str] = []

    base_tiers = {e["id"]: e["tier"] for e in baseline.get("entries", [])}
    curr_tiers = {e["id"]: e["tier"] for e in current.get("entries", [])}

    for sym_id, base_t in sorted(base_tiers.items()):
        curr_t = curr_tiers.get(sym_id)
        if curr_t is None:
            errors.append(f"ratchet: symbol removed from ledger: {sym_id} (was {base_t})")
        elif TIER_RANK[curr_t] < TIER_RANK[base_t]:
            errors.append(f"ratchet: symbol {sym_id} dropped tier {base_t} -> {curr_t}")

    # Check fabricated UVI XML attrs & tags
    curr_fab_attrs = {
        (x["tag"], x["attr"], x["file"])
        for x in current.get("uvi_schema_audit", {}).get("fabricated_attrs", [])
    }
    base_fab_attrs = {
        (x["tag"], x["attr"], x["file"])
        for x in baseline.get("uvi_schema_audit", {}).get("fabricated_attrs", [])
    }
    if strict_uvi_schema:
        for tag, attr, f in sorted(curr_fab_attrs):
            errors.append(f"uvi-schema: fabricated XML attr {tag}.{attr} in {f} (not in uvi_abi.toml)")
    else:
        for tag, attr, f in sorted(curr_fab_attrs - base_fab_attrs):
            errors.append(f"ratchet: new fabricated UVI XML attr {tag}.{attr} in {f} (not in uvi_abi.toml)")

    curr_fab_tags = {
        (x["tag"], x["file"])
        for x in current.get("uvi_schema_audit", {}).get("fabricated_tags", [])
    }
    base_fab_tags = {
        (x["tag"], x["file"])
        for x in baseline.get("uvi_schema_audit", {}).get("fabricated_tags", [])
    }
    if strict_uvi_schema:
        for tag, f in sorted(curr_fab_tags):
            errors.append(f"uvi-schema: fabricated XML tag <{tag}> in {f} (not in uvi_abi.toml)")
    else:
        for tag, f in sorted(curr_fab_tags - base_fab_tags):
            errors.append(f"ratchet: new fabricated UVI XML tag <{tag}> in {f} (not in uvi_abi.toml)")

    return errors


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Generate or check KONTRA's L0-L4 Proof Ledger.")
    ap.add_argument("--check-ratchet", action="store_true", help="Fail if any symbol drops tier or new fabricated UVI XML attr is added")
    ap.add_argument("--strict-uvi-schema", action="store_true", help="Fail if ANY fabricated UVI XML tag/attr exists")
    ap.add_argument("--baseline", default="", help="Path to baseline proof-ledger.json")
    ap.add_argument("--receipts-dir", default="", help="Optional L3 oracle receipts directory")
    args = ap.parse_args(argv)

    rdir = pathlib.Path(args.receipts_dir) if args.receipts_dir else None

    if args.check_ratchet:
        base_path = pathlib.Path(args.baseline) if args.baseline else (KONTRA_ROOT / "docs/parity/proof-ledger.json")
        if not base_path.is_file():
            sys.exit(f"ratchet baseline missing: {base_path}")
        baseline = json.loads(base_path.read_text(encoding="utf-8"))
        current = compute_ledger(KONTRA_ROOT, receipts_dir=rdir)
        errs = check_ratchet(current, baseline, strict_uvi_schema=args.strict_uvi_schema)
        if errs:
            sys.exit("\n".join(errs))
        print("proof-ledger ratchet OK: 0 tier regressions, 0 new fabricated UVI XML attributes")
        return 0

    data = write_ledger(KONTRA_ROOT, receipts_dir=rdir)
    for fmt, s in data["summary"]["by_format"].items():
        print(
            f"{fmt:14s}: total={s['total']:4d}  L0={s['L0']:4d}  L1={s['L1']:4d}  L2={s['L2']:4d}  L3={s['L3']:4d}  L4={s['L4']:4d}  (L2+={s['pct_L2_plus']}%)"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
