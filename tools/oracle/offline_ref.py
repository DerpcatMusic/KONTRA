#!/usr/bin/env python3
"""Deterministic Offline VST3 Reference Runner & Differential Harness (Kontakt 8, UVI Workstation, SD3 vs KONTRA).

Replaces jittery Wine/PipeWire live captures with sample-accurate `kOffline` VST3 rendering
at fixed 48 kHz using `tools/native-hosts/vst3-offline-host.cpp` (compiled automatically for
both native Linux `.vst3` and Win64 `.vst3` under Wine).

Subcommands:
  probe       Discover and probe installed Kontakt 8, UVI Workstation, SD3, and KONTRA VST3 binaries
  render-ref  Render deterministic offline WAV + MIDI-out JSON (+ optional screenshot) from a reference VST3
  bootstrap   Open a reference VST3 GUI once to load a patch and dump its reusable state chunk
  diff        Run Reference VST3 + KONTRA on the exact same sample-accurate schedule and emit an L3 receipt

All binary/prefix paths are discovered via CLI flags, environment variables, or standard
user-home locations (no machine-private paths are hardcoded as mandatory defaults).
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
NATIVE_HOST_SRC = HERE.parent / "native-hosts" / "vst3-offline-host.cpp"
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import compare  # noqa: E402
import receipts  # noqa: E402

RATE = 48000
DEFAULT_CACHE_DIR = Path.home() / ".cache" / "kontra-offline-oracle"


def _candidate_plugins(fmt: str) -> list[Path]:
    """Return ordered candidate VST3 binary paths discovered from env vars and standard user locations."""
    home = Path.home()
    env_map = {
        "kontakt": "KONTRA_REF_KONTAKT_VST3",
        "uvi": "KONTRA_REF_UVI_VST3",
        "sd3": "KONTRA_REF_SD3_VST3",
        "kontra": "KONTRA_VST3",
    }
    out: list[Path] = []
    env_key = env_map.get(fmt)
    if env_key and os.environ.get(env_key):
        out.append(Path(os.environ[env_key]).expanduser())

    wine_prefix = Path(os.environ.get("WINEPREFIX", str(home / ".wine"))).expanduser()
    uvi_prefix = Path(
        os.environ.get("KONTRA_WINEPREFIX_UVI", str(home / ".local" / "share" / "wineprefixes" / "kontra-uvi"))
    ).expanduser()

    win_vst3 = wine_prefix / "drive_c" / "Program Files" / "Common Files" / "VST3"
    uvi_win_vst3 = uvi_prefix / "drive_c" / "Program Files" / "Common Files" / "VST3"

    if fmt == "kontakt":
        out.extend(
            [
                win_vst3 / "Kontakt 8.vst3" / "Contents" / "x86_64-win" / "Kontakt 8.vst3",
                win_vst3 / "Kontakt 8.vst3",
                win_vst3 / "Kontakt 8 Portable.vst3",
                win_vst3 / "Portapotty" / "Kontakt 8" / "x64" / "VST3" / "Kontakt 8 Portable.vst3",
                home / ".vst3" / "yabridge" / "Portapotty" / "Kontakt 8" / "x64" / "VST3" / "Kontakt 8 Portable.vst3",
            ]
        )
    elif fmt == "uvi":
        out.extend(
            [
                uvi_win_vst3 / "UVIWorkstation.vst3" / "Contents" / "x86_64-win" / "UVIWorkstation.vst3",
                win_vst3 / "UVIWorkstation.vst3" / "Contents" / "x86_64-win" / "UVIWorkstation.vst3",
                win_vst3 / "UVIWorkstation.vst3",
                home / ".vst3" / "yabridge" / "UVIWorkstation.vst3" / "Contents" / "x86_64-linux" / "UVIWorkstation.so",
            ]
        )
    elif fmt == "sd3":
        out.extend(
            [
                win_vst3 / "Toontrack" / "Superior Drummer 3.vst3" / "Contents" / "x86_64-win" / "Superior Drummer 3.vst3",
                win_vst3 / "Toontrack" / "Superior Drummer 3.vst3",
                home / ".vst3" / "yabridge" / "Toontrack" / "Superior Drummer 3.vst3",
            ]
        )
    elif fmt == "kontra":
        out.extend(
            [
                home / ".vst3" / "KONTRA.vst3" / "Contents" / "x86_64-linux" / "KONTRA.so",
                home / ".vst3" / "KONTRA.vst3",
            ]
        )
    return out


def resolve_vst3_binary(path_or_bundle: Path) -> tuple[Path, str] | None:
    """Resolve a .vst3 bundle directory or direct binary into (binary_path, 'win64'|'linux')."""
    p = path_or_bundle.expanduser()
    if not p.exists():
        return None
    if p.is_dir():
        win_dir = p / "Contents" / "x86_64-win"
        if win_dir.is_dir():
            for child in sorted(win_dir.iterdir()):
                if child.is_file() and child.suffix.lower() in (".vst3", ".dll"):
                    return child, "win64"
        lin_dir = p / "Contents" / "x86_64-linux"
        if lin_dir.is_dir():
            for child in sorted(lin_dir.iterdir()):
                if child.is_file() and child.suffix.lower() == ".so":
                    return child, "linux"
        return None
    # File: inspect magic bytes (PE "MZ" vs ELF "\x7fELF")
    try:
        magic = p.read_bytes()[:4]
    except OSError:
        return None
    if magic[:2] == b"MZ":
        return p, "win64"
    if magic == b"\x7fELF":
        return p, "linux"
    return None


def discover_plugin(fmt: str, explicit: str | Path | None = None) -> tuple[Path, str] | None:
    if explicit:
        return resolve_vst3_binary(Path(explicit))
    for cand in _candidate_plugins(fmt):
        res = resolve_vst3_binary(cand)
        if res is not None:
            return res
    return None


def ensure_host_binary(platform: str, build_dir: Path | None = None) -> Path:
    """Compile vst3-offline-host (linux) or vst3-offline-host.exe (win64) if missing or stale."""
    bdir = (build_dir or (DEFAULT_CACHE_DIR / "bin")).expanduser()
    bdir.mkdir(parents=True, exist_ok=True)
    if platform == "linux":
        out = bdir / "vst3-offline-host"
        compiler = shutil.which("g++") or shutil.which("clang++")
        if not compiler:
            raise RuntimeError("No C++ compiler (g++/clang++) found to build vst3-offline-host")
        cmd = [compiler, "-std=c++17", "-O2", str(NATIVE_HOST_SRC), "-ldl", "-pthread", "-o", str(out)]
    elif platform == "win64":
        out = bdir / "vst3-offline-host.exe"
        compiler = shutil.which("x86_64-w64-mingw32-g++")
        if not compiler:
            raise RuntimeError("x86_64-w64-mingw32-g++ not found; install mingw-w64 to host Win64 VST3s under Wine")
        cmd = [
            compiler,
            "-std=c++17",
            "-O2",
            "-static",
            str(NATIVE_HOST_SRC),
            "-lole32",
            "-lgdi32",
            "-luser32",
            "-o",
            str(out),
        ]
    else:
        raise ValueError(f"Unsupported platform {platform!r}")

    if not out.is_file() or out.stat().st_mtime < NATIVE_HOST_SRC.stat().st_mtime:
        subprocess.run(cmd, check=True)
    return out


def to_wine_path(unix_path: Path, wineprefix: Path | None = None) -> str:
    """Convert a Unix path to a Wine path (prefer C:\\ when inside drive_c, else Z:\\)."""
    resolved = unix_path.resolve()
    prefix = (wineprefix or Path(os.environ.get("WINEPREFIX", str(Path.home() / ".wine")))).expanduser().resolve()
    drive_c = prefix / "drive_c"
    try:
        rel = resolved.relative_to(drive_c)
        return "C:\\" + str(rel).replace("/", "\\")
    except ValueError:
        return "Z:" + str(resolved).replace("/", "\\")


# ---------------- Standardized Sample-Accurate Scenarios ----------------

def build_scenario_events(name: str, rate: int = RATE) -> tuple[list[dict[str, Any]], float]:
    """Return (events, duration_s) for standardized deterministic offline differential suites."""
    ev: list[dict[str, Any]] = []

    def s(sec: float) -> int:
        return int(round(sec * rate))

    def add_note(start_s: float, length_s: float, key: int, vel: int, ch: int = 0) -> None:
        ev.append({"sample": s(start_s), "kind": "note_on", "channel": ch, "a": key, "b": vel})
        ev.append({"sample": s(start_s + length_s), "kind": "note_off", "channel": ch, "a": key, "b": 0})

    if name == "s1_single_vel":
        t = 0.05
        for key in (48, 60, 72):
            for vel in (32, 64, 96, 127):
                add_note(t, 0.35, key, vel)
                t += 0.55
        return ev, t + 0.5
    if name == "s2_cc_sweep":
        add_note(0.05, 2.4, 60, 100)
        add_note(0.05, 2.4, 64, 95)
        add_note(0.05, 2.4, 67, 90)
        for i in range(17):
            v = min(127, i * 16) if i <= 8 else max(0, (16 - i) * 16)
            ev.append({"sample": s(0.1 + i * 0.12), "kind": "cc", "channel": 0, "a": 1, "b": v})
            ev.append({"sample": s(0.1 + i * 0.12), "kind": "cc", "channel": 0, "a": 11, "b": 127 - v // 2})
        ev.append({"sample": s(0.5), "kind": "cc", "channel": 0, "a": 64, "b": 127})
        ev.append({"sample": s(2.0), "kind": "cc", "channel": 0, "a": 64, "b": 0})
        ev.append({"sample": s(1.0), "kind": "pitch_bend", "channel": 0, "a": 0, "b": 12288})
        ev.append({"sample": s(1.5), "kind": "pitch_bend", "channel": 0, "a": 0, "b": 8192})
        return ev, 3.2
    if name == "s3_legato_ks":
        add_note(0.05, 0.65, 60, 96)
        add_note(0.60, 0.65, 62, 96)
        add_note(1.15, 0.65, 64, 96)
        add_note(1.70, 0.70, 67, 96)
        return ev, 3.0
    if name == "s4_poly_steal":
        for i in range(24):
            add_note(0.05 + i * 0.04, 1.5, 48 + (i % 24), 100)
        ev.append({"sample": s(1.2), "kind": "cc", "channel": 0, "a": 120, "b": 0})
        return ev, 2.0
    if name == "s5_fx_tail":
        add_note(0.05, 0.15, 60, 110)
        return ev, 3.2
    if name == "s6_rr8":
        for i in range(8):
            add_note(0.05 + i * 0.25, 0.12, 60, 100)
        return ev, 2.5
    if name == "smoke":
        add_note(0.05, 0.4, 60, 100)
        return ev, 1.0
    raise ValueError(f"Unknown scenario {name!r}")


SCENARIO_NAMES = ("smoke", "s1_single_vel", "s2_cc_sweep", "s3_legato_ks", "s4_poly_steal", "s5_fx_tail", "s6_rr8")


def write_events_file(path: Path, events: list[dict[str, Any]]) -> Path:
    lines = ["# sample-accurate deterministic offline VST3 schedule"]
    for e in sorted(events, key=lambda x: x["sample"]):
        kind = e["kind"]
        if kind in ("note_on", "note_off"):
            lines.append(f"{kind} {int(e['sample'])} {int(e.get('channel', 0))} {int(e['a'])} {e['b']}")
        elif kind in ("cc", "pitch_bend", "aftertouch"):
            lines.append(f"{kind} {int(e['sample'])} {int(e.get('channel', 0))} {int(e['a'])} {e['b']}")
        elif kind == "param":
            lines.append(f"param {int(e['sample'])} {int(e['a'])} {e['b']}")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines) + "\n")
    return path


def events_to_kontra_inspect_json(events: list[dict[str, Any]], duration_s: float, rate: int = RATE) -> dict[str, Any]:
    """Translate schedule into kontra-inspect's JSON scenario format."""
    out_events: list[dict[str, Any]] = []
    for e in sorted(events, key=lambda x: x["sample"]):
        kind = e["kind"]
        if kind == "note_on":
            out_events.append({"frame": int(e["sample"]), "type": "note_on", "key": int(e["a"]), "velocity": int(e["b"])})
        elif kind == "note_off":
            out_events.append({"frame": int(e["sample"]), "type": "note_off", "key": int(e["a"])})
        elif kind == "cc":
            out_events.append({"frame": int(e["sample"]), "type": "cc", "cc": int(e["a"]), "value": int(e["b"])})
    return {"rate": rate, "frames": int(round(duration_s * rate)), "events": out_events}


def run_vst3_host(
    plugin: Path,
    platform: str,
    *,
    probe_only: bool = False,
    state_path: Path | None = None,
    dump_state_path: Path | None = None,
    events_path: Path | None = None,
    out_wav: Path | None = None,
    out_midi: Path | None = None,
    out_json: Path | None = None,
    screenshot_bmp: Path | None = None,
    rate: int = RATE,
    block_size: int = 256,
    duration_s: float = 1.0,
    warmup_blocks: int = 0,
    load_wait_ms: int = 0,
    gui_wait_ms: int = 1500,
    gui_bootstrap_sec: int = 0,
    wineprefix: Path | None = None,
    use_xvfb: bool = True,
    timeout_s: int = 90,
    build_dir: Path | None = None,
) -> dict[str, Any]:
    """Execute vst3-offline-host (Linux or Win64 under Wine) and return parsed JSON + process info."""
    host_bin = ensure_host_binary(platform, build_dir=build_dir)
    is_win = platform == "win64"

    def _p(p: Path) -> str:
        return to_wine_path(p, wineprefix) if is_win else str(p.resolve())

    # Always write JSON to a temp file when running under Wine so Wine stderr/stdout noise never corrupts JSON
    tmp_json_ctx = None
    json_target = out_json
    if json_target is None:
        tmp_json_ctx = tempfile.NamedTemporaryFile(prefix="vst3-host-", suffix=".json", delete=False)
        json_target = Path(tmp_json_ctx.name)
        tmp_json_ctx.close()

    host_args = [
        "--plugin", _p(plugin),
        "--rate", str(rate),
        "--block-size", str(block_size),
        "--duration", str(duration_s),
        "--warmup-blocks", str(warmup_blocks),
        "--load-wait-ms", str(load_wait_ms),
        "--out-json", _p(json_target),
    ]
    if probe_only:
        host_args.append("--probe-only")
    if state_path:
        host_args.extend(["--state", _p(state_path)])
    if dump_state_path:
        host_args.extend(["--dump-state", _p(dump_state_path)])
    if events_path:
        host_args.extend(["--events", _p(events_path)])
    if out_wav:
        host_args.extend(["--out-wav", _p(out_wav)])
    if out_midi:
        host_args.extend(["--out-midi", _p(out_midi)])
    if screenshot_bmp:
        host_args.extend(["--screenshot", _p(screenshot_bmp), "--gui-wait-ms", str(gui_wait_ms)])
    if gui_bootstrap_sec > 0:
        host_args.extend(["--gui-bootstrap-sec", str(gui_bootstrap_sec)])

    env = os.environ.copy()
    if is_win:
        env["WINEDEBUG"] = env.get("WINEDEBUG", "-all")
        if screenshot_bmp and use_xvfb and "WINEDLLOVERRIDES" not in env:
            # Avoid DXVK EDID/Vulkan crashes under headless Xvfb during IPlugView HWND capture.
            env["WINEDLLOVERRIDES"] = "d3d11,dxgi,d3d9=b"
        if wineprefix:
            env["WINEPREFIX"] = str(wineprefix.expanduser().resolve())
        wine_bin = shutil.which("wine")
        if not wine_bin:
            raise RuntimeError("wine not found on PATH")
        cmd: list[str] = []
        if use_xvfb and gui_bootstrap_sec == 0 and shutil.which("xvfb-run"):
            cmd.extend(["xvfb-run", "-a"])
        cmd.extend([wine_bin, str(host_bin), *host_args])
    else:
        cmd = [str(host_bin), *host_args]

    try:
        try:
            proc = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=timeout_s)
        except subprocess.TimeoutExpired as exc:
            err_text = (exc.stderr or b"").decode("utf-8", errors="replace") if isinstance(exc.stderr, bytes) else (exc.stderr or "")
            return {
                "returncode": 124,
                "cmd": cmd,
                "platform": platform,
                "error": f"timed out after {timeout_s}s",
                "report": {},
                "stderr_tail": err_text.strip().splitlines()[-8:],
            }
        report: dict[str, Any] = {}
        if json_target.is_file() and json_target.stat().st_size > 0:
            try:
                report = json.loads(json_target.read_text())
            except json.JSONDecodeError:
                report = {}
        return {
            "returncode": proc.returncode,
            "cmd": cmd,
            "platform": platform,
            "report": report,
            "stderr_tail": proc.stderr.strip().splitlines()[-8:],
        }
    finally:
        if tmp_json_ctx is not None and json_target.exists():
            try:
                json_target.unlink()
            except OSError:
                pass


def cmd_probe(args: argparse.Namespace) -> int:
    targets = ["kontakt", "uvi", "sd3", "kontra"] if args.format == "all" else [args.format]
    results: dict[str, Any] = {}
    for fmt in targets:
        explicit = args.plugin if args.format != "all" else None
        found = discover_plugin(fmt, explicit=explicit)
        if found is None:
            results[fmt] = {"found": False}
            continue
        bin_path, plat = found
        wp = Path(args.wineprefix) if args.wineprefix else None
        res = run_vst3_host(
            bin_path,
            plat,
            probe_only=not args.render_smoke,
            duration_s=0.15,
            wineprefix=wp,
            use_xvfb=not args.no_xvfb,
            timeout_s=args.timeout,
        )
        results[fmt] = {
            "found": True,
            "binary": str(bin_path),
            "platform": plat,
            "returncode": res["returncode"],
            "report": res["report"],
            "stderr_tail": res["stderr_tail"],
        }
    print(json.dumps(results, indent=2))
    return 0


def cmd_render_ref(args: argparse.Namespace) -> int:
    found = discover_plugin(args.format, explicit=args.plugin)
    if found is None:
        print(f"ERROR: could not discover VST3 plugin for format={args.format!r} (pass --plugin PATH)", file=sys.stderr)
        return 2
    bin_path, plat = found
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    if args.events:
        events_path = Path(args.events)
        duration_s = args.duration
    else:
        evs, auto_dur = build_scenario_events(args.scenario)
        events_path = write_events_file(out_dir / f"{args.scenario}.events.txt", evs)
        duration_s = args.duration if args.duration > 0 else auto_dur

    out_wav = out_dir / "ref.wav"
    out_midi = out_dir / "ref.midi.json"
    out_json = out_dir / "ref.host.json"
    bmp_path = out_dir / "ref.bmp" if args.screenshot else None

    res = run_vst3_host(
        bin_path,
        plat,
        state_path=Path(args.state) if args.state else None,
        events_path=events_path,
        out_wav=out_wav,
        out_midi=out_midi,
        out_json=out_json,
        screenshot_bmp=bmp_path,
        duration_s=duration_s,
        block_size=args.block_size,
        warmup_blocks=args.warmup_blocks,
        load_wait_ms=args.load_wait_ms,
        wineprefix=Path(args.wineprefix) if args.wineprefix else None,
        use_xvfb=not args.no_xvfb,
        timeout_s=args.timeout,
    )
    if bmp_path and bmp_path.is_file() and args.screenshot:
        from PIL import Image
        Image.open(bmp_path).save(args.screenshot)
    print(json.dumps(res, indent=2))
    return res["returncode"]


def cmd_bootstrap(args: argparse.Namespace) -> int:
    found = discover_plugin(args.format, explicit=args.plugin)
    if found is None:
        print(f"ERROR: could not discover VST3 plugin for format={args.format!r}", file=sys.stderr)
        return 2
    bin_path, plat = found
    out_state = Path(args.out_state)
    out_state.parent.mkdir(parents=True, exist_ok=True)
    bmp_path = out_state.with_suffix(".bmp") if args.screenshot else None
    res = run_vst3_host(
        bin_path,
        plat,
        probe_only=True,
        dump_state_path=out_state,
        screenshot_bmp=bmp_path,
        gui_bootstrap_sec=args.seconds,
        wineprefix=Path(args.wineprefix) if args.wineprefix else None,
        use_xvfb=False,
        timeout_s=args.seconds + 60,
    )
    if bmp_path and bmp_path.is_file() and args.screenshot:
        from PIL import Image
        Image.open(bmp_path).save(args.screenshot)
    print(json.dumps(res, indent=2))
    return res["returncode"]


def cmd_diff(args: argparse.Namespace) -> int:
    ref_found = discover_plugin(args.format, explicit=args.ref_plugin)
    if ref_found is None:
        print(f"ERROR: reference VST3 for format={args.format!r} not found", file=sys.stderr)
        return 2
    ref_bin, ref_plat = ref_found
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    evs, auto_dur = build_scenario_events(args.scenario)
    duration_s = args.duration if args.duration > 0 else auto_dur
    events_path = write_events_file(out_dir / f"{args.scenario}.events.txt", evs)

    ref_wav = out_dir / "ref.wav"
    ref_midi = out_dir / "ref.midi.json"
    ref_res = run_vst3_host(
        ref_bin,
        ref_plat,
        state_path=Path(args.ref_state) if args.ref_state else None,
        events_path=events_path,
        out_wav=ref_wav,
        out_midi=ref_midi,
        out_json=out_dir / "ref.host.json",
        duration_s=duration_s,
        block_size=args.block_size,
        warmup_blocks=args.warmup_blocks,
        load_wait_ms=args.load_wait_ms,
        wineprefix=Path(args.wineprefix) if args.wineprefix else None,
        use_xvfb=not args.no_xvfb,
        timeout_s=args.timeout,
    )
    if ref_res["returncode"] != 0 or not ref_wav.is_file():
        print(json.dumps({"error": "reference render failed", "ref": ref_res}, indent=2), file=sys.stderr)
        return 1

    dut_wav = out_dir / "dut.wav"
    dut_midi = out_dir / "dut.midi.json"
    if args.dut_wav:
        dut_wav = Path(args.dut_wav)
    else:
        dut_found = discover_plugin("kontra", explicit=args.dut_plugin)
        if dut_found is None:
            print("ERROR: KONTRA.vst3 not found (pass --dut-plugin or --dut-wav)", file=sys.stderr)
            return 2
        dut_bin, dut_plat = dut_found
        dut_res = run_vst3_host(
            dut_bin,
            dut_plat,
            state_path=Path(args.dut_state) if args.dut_state else None,
            events_path=events_path,
            out_wav=dut_wav,
            out_midi=dut_midi,
            out_json=out_dir / "dut.host.json",
            duration_s=duration_s,
            block_size=args.block_size,
            warmup_blocks=args.warmup_blocks,
            load_wait_ms=args.load_wait_ms,
            timeout_s=args.timeout,
        )
        if dut_res["returncode"] != 0 or not dut_wav.is_file():
            print(json.dumps({"error": "KONTRA render failed", "dut": dut_res}, indent=2), file=sys.stderr)
            return 1

    ref_latency = int(ref_res["report"].get("latency_samples", 0))
    symbols = [s.strip() for s in args.symbols.split(",") if s.strip()]
    receipt = compare.compare_pair(
        ref_wav,
        dut_wav,
        mode=args.mode,
        latency_samples=-ref_latency,
        ref_midi=ref_midi if (args.check_midi and ref_midi.is_file() and dut_midi.is_file()) else None,
        dut_midi=dut_midi if (args.check_midi and ref_midi.is_file() and dut_midi.is_file()) else None,
        target_format=args.format,
        reference_binary=str(ref_bin),
        patch=args.patch or str(args.ref_state or "default"),
        symbols_exercised=symbols,
        scenario=args.scenario,
    )
    if args.receipt:
        receipts.write_l3_receipt(args.receipt, receipt)
    print(json.dumps(receipt, indent=2))
    return 0 if receipt["verdict"]["passed"] else 1


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_probe = sub.add_parser("probe", help="Discover and probe reference & KONTRA VST3 binaries")
    p_probe.add_argument("--format", choices=("kontakt", "uvi", "sd3", "kontra", "all"), default="all")
    p_probe.add_argument("--plugin", help="Explicit plugin binary or .vst3 bundle path")
    p_probe.add_argument("--wineprefix", help="Optional WINEPREFIX override")
    p_probe.add_argument("--render-smoke", action="store_true", help="Also run 150ms kOffline process() smoke")
    p_probe.add_argument("--no-xvfb", action="store_true")
    p_probe.add_argument("--timeout", type=int, default=60)
    p_probe.set_defaults(func=cmd_probe)

    p_ref = sub.add_parser("render-ref", help="Render offline WAV + MIDI-out from a reference VST3")
    p_ref.add_argument("--format", choices=("kontakt", "uvi", "sd3", "kontra"), required=True)
    p_ref.add_argument("--plugin", help="Explicit plugin binary or .vst3 bundle path")
    p_ref.add_argument("--state", help="State chunk or .vstpreset file to load before rendering")
    p_ref.add_argument("--events", help="Custom sample-accurate event schedule file")
    p_ref.add_argument("--scenario", choices=SCENARIO_NAMES, default="smoke")
    p_ref.add_argument("--duration", type=float, default=0.0, help="Override render duration in seconds")
    p_ref.add_argument("--block-size", type=int, default=256)
    p_ref.add_argument("--warmup-blocks", type=int, default=4)
    p_ref.add_argument("--load-wait-ms", type=int, default=200)
    p_ref.add_argument("--screenshot", help="Optional output PNG screenshot of plugin editor HWND")
    p_ref.add_argument("--wineprefix", help="Optional WINEPREFIX override")
    p_ref.add_argument("--no-xvfb", action="store_true")
    p_ref.add_argument("--timeout", type=int, default=120)
    p_ref.add_argument("--out-dir", required=True)
    p_ref.set_defaults(func=cmd_render_ref)

    p_boot = sub.add_parser("bootstrap", help="Open plugin GUI once to load a patch and save its state chunk")
    p_boot.add_argument("--format", choices=("kontakt", "uvi", "sd3"), required=True)
    p_boot.add_argument("--plugin", help="Explicit plugin path")
    p_boot.add_argument("--out-state", required=True, help="Output state chunk file")
    p_boot.add_argument("--screenshot", help="Optional output PNG screenshot captured before closing")
    p_boot.add_argument("--seconds", type=int, default=45, help="Interactive window duration in seconds")
    p_boot.add_argument("--wineprefix", help="Optional WINEPREFIX override")
    p_boot.set_defaults(func=cmd_bootstrap)

    p_diff = sub.add_parser("diff", help="Run Reference VST3 vs KONTRA offline and emit L3 receipt")
    p_diff.add_argument("--format", choices=("kontakt", "uvi", "sd3"), required=True)
    p_diff.add_argument("--ref-plugin", help="Explicit reference VST3 path")
    p_diff.add_argument("--ref-state", help="Reference VST3 state chunk or .vstpreset")
    p_diff.add_argument("--dut-plugin", help="Explicit KONTRA.vst3 path")
    p_diff.add_argument("--dut-state", help="KONTRA VST3 state chunk")
    p_diff.add_argument("--dut-wav", help="Pre-rendered KONTRA WAV (skip DUT VST3 render)")
    p_diff.add_argument("--patch", help="Patch identifier/path for receipt metadata")
    p_diff.add_argument("--symbols", default="", help="Comma-separated symbols exercised")
    p_diff.add_argument("--scenario", choices=SCENARIO_NAMES, default="smoke")
    p_diff.add_argument("--mode", choices=("linear", "nonlinear"), default="linear")
    p_diff.add_argument("--duration", type=float, default=0.0)
    p_diff.add_argument("--block-size", type=int, default=256)
    p_diff.add_argument("--warmup-blocks", type=int, default=4)
    p_diff.add_argument("--load-wait-ms", type=int, default=200)
    p_diff.add_argument("--check-midi", action="store_true")
    p_diff.add_argument("--wineprefix", help="Optional WINEPREFIX override")
    p_diff.add_argument("--no-xvfb", action="store_true")
    p_diff.add_argument("--timeout", type=int, default=120)
    p_diff.add_argument("--out-dir", required=True)
    p_diff.add_argument("--receipt", help="Output L3 differential receipt JSON path")
    p_diff.set_defaults(func=cmd_diff)

    args = ap.parse_args(argv)
    return int(args.func(args))


if __name__ == "__main__":
    sys.exit(main())
